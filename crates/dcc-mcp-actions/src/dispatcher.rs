//! Action dispatcher — routes incoming requests to registered handlers.
//!
//! The dispatcher bridges the [`ToolRegistry`] (metadata) with actual
//! callable handlers, providing:
//!
//! - **Registration**: associate handler functions with action names
//! - **Parameter validation**: automatically validate input against the
//!   registered JSON Schema before calling the handler
//! - **Result standardisation**: handler return values are wrapped in
//!   [`dcc_mcp_models::ActionResult`]
//! - **Version management**: handlers can declare the action version they
//!   implement; the dispatcher routes to the best match
//!
//! ## Usage
//!
//! ```no_run
//! use dcc_mcp_actions::dispatcher::{ToolDispatcher, HandlerFn};
//! use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
//! use serde_json::{json, Value};
//!
//! let registry = ToolRegistry::new();
//! let dispatcher = ToolDispatcher::new(registry.clone());
//!
//! // 1. Register metadata
//! registry.register_action(ToolMeta {
//!     name: "create_sphere".into(),
//!     dcc:  "maya".into(),
//!     input_schema: json!({
//!         "type": "object",
//!         "required": ["radius"],
//!         "properties": { "radius": { "type": "number", "minimum": 0.0 } }
//!     }),
//!     ..Default::default()
//! });
//!
//! // 2. Register a handler
//! dispatcher.register_handler("create_sphere", |params| {
//!     let r = params["radius"].as_f64().unwrap_or(1.0);
//!     Ok(json!({ "created": true, "radius": r }))
//! });
//!
//! // 3. Dispatch
//! let result = dispatcher.dispatch("create_sphere", json!({"radius": 2.0}), None);
//! assert!(result.is_ok());
//! ```

use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

use dashmap::{DashMap, Entry};
use serde_json::{Map, Value, json};

use dcc_mcp_models::ThreadAffinity;

use crate::events::{EventBus, EventVeto};
use crate::registry::{ANY_DCC, DEFAULT_DCC_SCOPE, ToolMeta, ToolRegistry};
use crate::validation_strategy::select_strategy;

// ── Handler type aliases ──────────────────────────────────────────────────────

/// A synchronous action handler function.
///
/// Receives the validated input `params` and returns either a JSON `Value`
/// (success payload) or a descriptive error string.
pub type HandlerFn = Arc<dyn Fn(Value) -> Result<Value, String> + Send + Sync>;

thread_local! {
    static CURRENT_THREAD_AFFINITY: Cell<ThreadAffinity> = const { Cell::new(ThreadAffinity::Any) };
}

/// Return the affinity declared for the current execution context.
#[must_use]
pub fn current_thread_affinity() -> ThreadAffinity {
    CURRENT_THREAD_AFFINITY.with(Cell::get)
}

/// Run `f` while marking the current execution context with `affinity`.
pub fn with_thread_affinity<R>(affinity: ThreadAffinity, f: impl FnOnce() -> R) -> R {
    CURRENT_THREAD_AFFINITY.with(|cell| {
        let previous = cell.replace(affinity);
        let result = f();
        cell.set(previous);
        result
    })
}

// ── DispatchError ─────────────────────────────────────────────────────────────

/// Errors that can occur during dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchError {
    /// No handler has been registered for this action name.
    HandlerNotFound(String),
    /// The action is registered in the registry but no metadata was found.
    MetadataNotFound(String),
    /// Input validation failed.
    ValidationFailed(String),
    /// The handler itself returned an error.
    HandlerError(String),
    /// The action exists but is currently disabled (inactive tool group).
    ActionDisabled { action: String, group: String },
    /// The action opted into runtime affinity enforcement and the observed
    /// execution context does not match its declaration.
    ThreadAffinityViolation {
        action: String,
        declared: ThreadAffinity,
        actual: ThreadAffinity,
    },
    /// A registered before hook vetoed the action before handler execution.
    Vetoed {
        action: String,
        code: String,
        reason: String,
    },
}

impl std::fmt::Display for DispatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HandlerNotFound(name) => write!(f, "no handler registered for action '{name}'"),
            Self::MetadataNotFound(name) => {
                write!(f, "no metadata found for action '{name}'")
            }
            Self::ValidationFailed(msg) => write!(f, "validation failed: {msg}"),
            Self::HandlerError(msg) => write!(f, "handler error: {msg}"),
            Self::ActionDisabled { action, group } => write!(
                f,
                "action '{action}' is disabled (group '{group}' is inactive — call activate_tool_group first)"
            ),
            Self::ThreadAffinityViolation {
                action,
                declared,
                actual,
            } => write!(
                f,
                "THREAD_AFFINITY_VIOLATION: action '{action}' declared thread_affinity={declared} but ran on {actual}"
            ),
            Self::Vetoed {
                action,
                code,
                reason,
            } => write!(
                f,
                "EVENT_VETOED: action '{action}' was vetoed ({code}): {reason}"
            ),
        }
    }
}

impl std::error::Error for DispatchError {}

// ── DispatchResult ────────────────────────────────────────────────────────────

/// The outcome of a dispatch call.
#[derive(Debug, Clone)]
pub struct DispatchResult {
    /// The action name that was called.
    pub action: String,
    /// Serialisable output produced by the handler.
    pub output: Value,
    /// Whether validation was skipped (e.g. empty schema).
    pub validation_skipped: bool,
}

// ── ToolDispatcher ──────────────────────────────────────────────────────────

/// Routes action calls to registered handlers with automatic validation.
///
/// Thread-safe: handlers are wrapped in `Arc` and stored in a lock-free
/// sharded `DashMap`.
///
/// # Example
///
/// ```no_run
/// use dcc_mcp_actions::dispatcher::ToolDispatcher;
/// use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
/// use serde_json::json;
///
/// let registry = ToolRegistry::new();
/// let dispatcher = ToolDispatcher::new(registry.clone());
///
/// registry.register_action(ToolMeta {
///     name: "echo".into(),
///     dcc: "python".into(),
///     ..Default::default()
/// });
/// dispatcher.register_handler("echo", |params| Ok(params));
///
/// let result = dispatcher.dispatch("echo", json!({"msg": "hello"}), None).unwrap();
/// assert_eq!(result.output, json!({"msg": "hello"}));
/// ```
#[derive(Clone)]
pub struct ToolDispatcher {
    registry: ToolRegistry,
    handlers: Arc<DashMap<String, HandlerFn>>,
    /// Handlers registered for one DCC host, keyed by `(dcc, action_name)`.
    /// A scoped lookup wins over the global map so same-name tools from
    /// different hosts dispatch to the variant selected during discovery.
    scoped_handlers: Arc<DashMap<(String, String), HandlerFn>>,
    event_bus: EventBus,
    /// Whether to skip validation when the schema is `{}` or `null`.
    pub skip_empty_schema_validation: bool,
}

impl std::fmt::Debug for ToolDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolDispatcher")
            .field("handler_count", &self.handler_count())
            .finish()
    }
}

impl ToolDispatcher {
    /// Create a new dispatcher backed by the given registry.
    #[must_use]
    pub fn new(registry: ToolRegistry) -> Self {
        Self {
            registry,
            handlers: Arc::new(DashMap::new()),
            scoped_handlers: Arc::new(DashMap::new()),
            event_bus: EventBus::new(),
            skip_empty_schema_validation: true,
        }
    }

    /// Create a dispatcher that emits lifecycle events on the supplied bus.
    #[must_use]
    pub fn with_event_bus(mut self, event_bus: EventBus) -> Self {
        self.event_bus = event_bus;
        self
    }

    /// Return the dispatcher event bus.
    #[must_use]
    pub fn event_bus(&self) -> EventBus {
        self.event_bus.clone()
    }

    /// Register a handler function for the given action name.
    ///
    /// If a handler already exists, it is replaced. This touches only the
    /// name-only global binding; DCC-scoped bindings owned by other hosts are
    /// left intact so their calls keep dispatching to their own handlers.
    /// Callers that own a DCC scope should use
    /// [`Self::register_handler_for_dcc`] to replace their own binding.
    pub fn register_handler<F>(&self, action_name: &str, f: F)
    where
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        self.handlers.insert(action_name.to_string(), Arc::new(f));
    }

    /// Remove every DCC-scoped handler binding for `action_name`, including
    /// the empty (untyped) and `any` scopes. Used by runtime-wide cleanup so a
    /// stale scoped handler cannot keep executing after the runtime drops.
    /// Counts entries actually removed; the key set is snapshotted before
    /// removal so concurrent inserts cannot make the count overflow.
    pub fn remove_all_scoped_handlers_for(&self, action_name: &str) -> usize {
        let keys: Vec<(String, String)> = self
            .scoped_handlers
            .iter()
            .filter(|entry| entry.key().1 == action_name)
            .map(|entry| entry.key().clone())
            .collect();
        keys.into_iter()
            .filter(|key| self.scoped_handlers.remove(key).is_some())
            .count()
    }

    /// Register a handler for one DCC host, used when several hosts expose the
    /// same action name. Calls carrying a matching `_meta.dcc.scope` resolve
    /// this handler instead of the global one, keeping execution consistent
    /// with scoping during discovery and validation.
    ///
    /// The global handler is registered as a fallback so unscoped calls and
    /// hosts without a scoped handler keep working unchanged. Dispatch only
    /// uses that fallback for genuinely unscoped entries, never for a
    /// DCC-scoped entry whose own handler is missing.
    pub fn register_handler_for_dcc<F>(&self, dcc: &str, action_name: &str, f: F)
    where
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        let handler: HandlerFn = Arc::new(f);
        self.scoped_handlers.insert(
            (dcc.to_string(), action_name.to_string()),
            Arc::clone(&handler),
        );
        self.handlers.insert(action_name.to_string(), handler);
    }

    /// Remove a DCC-scoped handler. Returns `true` if one existed.
    pub fn remove_handler_for_dcc(&self, dcc: &str, action_name: &str) -> bool {
        match self
            .scoped_handlers
            .remove(&(dcc.to_string(), action_name.to_string()))
        {
            Some((_, removed)) => {
                self.reconcile_name_only_after_removal(action_name, &removed);
                true
            }
            None => false,
        }
    }

    /// Remove DCC-scoped handlers for `action_name` that have no backing
    /// registration in the registry for their scope. An adapter's host
    /// replacement is registered under a concrete DCC that the Skill itself
    /// never owned, so skill unload cannot discover it via owned scopes.
    /// Clearing only orphaned bindings preserves other hosts' valid scoped
    /// registrations. Returns the number of handlers removed.
    pub fn remove_orphaned_scoped_handlers_for(&self, action_name: &str) -> usize {
        let keys: Vec<(String, String)> = self
            .scoped_handlers
            .iter()
            .filter(|entry| {
                entry.key().1 == action_name
                    && self
                        .registry
                        .get_action_arc(action_name, Some(entry.key().0.as_str()))
                        .is_none()
            })
            .map(|entry| entry.key().clone())
            .collect();
        let mut removed_count = 0;
        for key in keys {
            if let Some((_, removed)) = self.scoped_handlers.remove(&key) {
                self.reconcile_name_only_after_removal(action_name, &removed);
                removed_count += 1;
            }
        }
        removed_count
    }

    /// Keep the name-only fallback consistent when a scoped handler is
    /// retired. `register_handler_for_dcc` copies each scoped binding into
    /// the name-only map as an unscoped fallback, so removing the scoped
    /// entry alone can leave a stale callback there. When the name-only map
    /// still points at the retired handler, refresh it from the scoped
    /// binding of the registry's current unscoped winner, or drop it when
    /// that winner has no callback. The fallback must stay paired with the
    /// winning host's metadata: borrowing a different host's same-name
    /// callback would pair one host's registration with another host's
    /// function. A genuine name-only override installed through
    /// [`Self::register_handler`] has a different handle and is left
    /// untouched.
    ///
    /// The whole check-and-update runs under a single DashMap entry lock so
    /// concurrent removals cannot re-publish a callback that a later removal
    /// already retired, nor overwrite a concurrent explicit override.
    fn reconcile_name_only_after_removal(&self, action_name: &str, removed: &HandlerFn) {
        let Entry::Occupied(mut slot) = self.handlers.entry(action_name.to_string()) else {
            return;
        };
        if !Arc::ptr_eq(slot.get(), removed) {
            return;
        }
        let winner_dcc = self
            .registry
            .get_action_arc(action_name, None)
            .map(|meta| meta.dcc.clone());
        let replacement = winner_dcc
            .as_deref()
            .and_then(|dcc| self.handler_for_scope(dcc, action_name));
        match replacement {
            // Only publish the winner's own callback. Never fall back to a
            // different host's surviving scoped binding: that would execute
            // a handler that does not match the selected registration.
            Some(arc) => {
                slot.insert(arc);
            }
            None => {
                slot.remove();
            }
        }
    }

    /// Return `true` if a handler is registered for `(dcc, action_name)`.
    #[must_use]
    pub fn has_handler_for_dcc(&self, dcc: &str, action_name: &str) -> bool {
        self.scoped_handlers
            .contains_key(&(dcc.to_string(), action_name.to_string()))
    }

    /// Return the scoped handler registered for `(dcc, action_name)`, if any.
    #[must_use]
    fn handler_for_scope(&self, dcc: &str, action_name: &str) -> Option<HandlerFn> {
        self.scoped_handlers
            .get(&(dcc.to_string(), action_name.to_string()))
            .map(|entry| Arc::clone(entry.value()))
    }

    /// Return `true` when any DCC has a scoped handler for `action_name`.
    /// Used to avoid borrowing a different host's global same-name handler
    /// for a scoped call whose exact handler is missing.
    fn has_scoped_handlers_for(&self, action_name: &str) -> bool {
        self.scoped_handlers
            .iter()
            .any(|entry| entry.key().1 == action_name)
    }

    /// If `handler` is a name-only fallback copied from a scoped registration,
    /// return the DCC scope it was copied from. An explicit name-only override
    /// installed through [`Self::register_handler`] has no matching scoped
    /// binding and returns `None`.
    ///
    /// `register_handler_for_dcc` copies each scoped binding into the flat
    /// name-only map, so that copy can outlive a registry change that promotes
    /// a different host to the unscoped winner. Dispatch uses this to detect a
    /// stale copy and re-resolve it against the selected metadata instead of
    /// running the wrong host's callback.
    fn name_only_fallback_owner(&self, action_name: &str, handler: &HandlerFn) -> Option<String> {
        self.scoped_handlers
            .iter()
            .find(|entry| entry.key().1 == action_name && Arc::ptr_eq(entry.value(), handler))
            .map(|entry| entry.key().0.clone())
    }

    /// Register multiple handlers at once from an iterator.
    pub fn register_handlers<I, F>(&self, iter: I)
    where
        I: IntoIterator<Item = (&'static str, F)>,
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        for (name, f) in iter {
            self.handlers.insert(name.to_string(), Arc::new(f));
        }
    }

    /// Remove the handler for `action_name`. Returns `true` if one existed.
    pub fn remove_handler(&self, action_name: &str) -> bool {
        self.handlers.remove(action_name).is_some()
    }

    /// Return `true` if a handler is registered for `action_name`.
    #[must_use]
    pub fn has_handler(&self, action_name: &str) -> bool {
        self.handlers.contains_key(action_name)
    }

    /// Number of registered handlers.
    #[must_use]
    pub fn handler_count(&self) -> usize {
        self.handlers.len()
    }

    /// List all registered handler names.
    #[must_use]
    pub fn handler_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.handlers.iter().map(|r| r.key().clone()).collect();
        names.sort();
        names
    }

    /// Dispatch an action call.
    ///
    /// 1. Look up the handler for `action_name`.
    /// 2. Look up metadata from the registry (for schema validation).
    /// 3. Validate `params` against `input_schema` (unless schema is empty and
    ///    `skip_empty_schema_validation` is `true`).
    /// 4. Inject `meta` as `params["_meta"]` **after** validation — safe for
    ///    tools that declare `additionalProperties: false`.
    /// 5. Call the handler and return the result.
    ///
    /// ## Request-level context (`meta`)
    ///
    /// When `meta` is `Some`, the following keys are injected into
    /// `params["_meta"]` before the handler runs:
    /// - `agent_context` — server-derived caller identity (actor, agent,
    ///   session, model, source IP)
    /// - `credential_profile` — environment tier selector (`"prod"`,
    ///   `"staging"`, `"dev"`)
    /// - `permission_hint` — `"read-only"` or `"read-write"`
    /// - `project_scope` — project identifier for data isolation
    /// - `search_id` — telemetry correlation id
    ///
    /// Tool handlers access this via `params["_meta"]` (Rust) or
    /// `params.get("_meta", {})` (Python).  See the agent reference
    /// (`docs/guide/agents-reference.md#request-level-context-passthrough-_meta----pip-520`)
    /// for usage patterns.
    ///
    /// # Errors
    ///
    /// Returns a [`DispatchError`] if:
    /// - No handler is registered for the action.
    /// - Validation fails.
    /// - The handler returns an error.
    pub fn dispatch(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
    ) -> Result<DispatchResult, DispatchError> {
        self.dispatch_inner(action_name, params, meta, true)
    }

    #[cfg_attr(not(feature = "python-bindings"), allow(dead_code))]
    pub(crate) fn dispatch_for_validation(
        &self,
        action_name: &str,
        params: Value,
    ) -> Result<DispatchResult, DispatchError> {
        self.dispatch_inner(action_name, params, None, false)
    }

    fn dispatch_inner(
        &self,
        action_name: &str,
        mut params: Value,
        meta: Option<Value>,
        emit_events: bool,
    ) -> Result<DispatchResult, DispatchError> {
        let started = Instant::now();
        // The DCC scope selected during discovery travels in `_meta.dcc.scope`.
        // Same-name tools must validate and dispatch against the same scoped
        // entry that search returned, not the global last-registered one.
        let dcc_scope = meta
            .as_ref()
            .and_then(|m| m.pointer("/dcc/scope"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(str::to_string);

        // 1. Resolve metadata first. The resolved entry decides both the
        //    validation schema and which registration the call belongs to.
        //    A scoped lookup already covers exact host, `any`, and untyped
        //    entries. It must NOT fall back to the global name map: after a
        //    skill is unloaded that slot can hold a different host's surviving
        //    same-name tool, which discovery no longer advertises for this
        //    scope. Only genuinely unscoped calls use the global lookup.
        let meta_opt: Option<Arc<ToolMeta>> = if let Some(ref scope) = dcc_scope {
            self.registry.get_action_arc(action_name, Some(scope))
        } else {
            self.registry.get_action_arc(action_name, None)
        };

        // 2. Look up the handler belonging to the resolved entry. The handler
        //    must be paired with the registration that discovery selected, so
        //    a same-name tool owned by another host never supplies this call's
        //    function.
        //
        //    If the resolved entry is universal (empty, `any` or the default
        //    `python` scope) and the caller carries a concrete host scope, a
        //    handler registered under that host wins: an adapter replacing a
        //    universal action installs its function under its own DCC scope,
        //    and the stale universal binding must not keep executing (nor
        //    should dispatch fail with HandlerNotFound when another host owns
        //    a same-name scoped handler). A Skill with no declared DCC gets
        //    the default `python` scope, so it must follow the same rule.
        //    Otherwise the resolved entry's own DCC key is used. Legacy
        //    actions that registered only in the global map still fall back
        //    to it, but a scoped call never borrows a different host's global
        //    same-name handler once any scoped binding exists.
        // For an unscoped call, a name-only handler installed by the host (for
        // example `McpHttpServer.register_handler` from Python) is authoritative:
        // it was registered after skill auto-registration and must not be
        // shadowed by the script handler installed under the action's DCC.
        // Scoped calls keep the scoped handler so same-name tools stay paired
        // with the registration discovery selected.
        let global_handler = || {
            self.handlers
                .get(action_name)
                .map(|r| Arc::clone(r.value()))
        };
        // A name-only entry copied by `register_handler_for_dcc` is only a
        // fallback for the registration that owned it. After metadata changes
        // (a skill unload promoting another host), that copy can point at a
        // different host than the unscoped registry winner. Re-resolve it
        // against the winner's own scoped handler so list, describe and call
        // stay paired. A genuine name-only override has no matching scoped
        // binding and is preserved as authoritative.
        let scoped_handler = || {
            meta_opt
                .as_deref()
                .and_then(|meta| {
                    dcc_scope
                        .as_deref()
                        .filter(|scope| {
                            (meta.dcc.is_empty()
                                || meta.dcc == ANY_DCC
                                || meta.dcc == DEFAULT_DCC_SCOPE)
                                && *scope != meta.dcc
                        })
                        .and_then(|scope| self.handler_for_scope(scope, action_name))
                        .or_else(|| self.handler_for_scope(meta.dcc.as_str(), action_name))
                })
                .or_else(|| {
                    if self.has_scoped_handlers_for(action_name) {
                        None
                    } else {
                        global_handler()
                    }
                })
        };
        let handler = if dcc_scope.is_some() {
            // A scoped call keeps its scoped handler; same-name tools stay
            // paired with the registration discovery selected.
            scoped_handler()
        } else {
            // Unscoped: a genuine name-only override is authoritative, but
            // a copy left by `register_handler_for_dcc` must follow the
            // current metadata winner's own callback (or fail if it has none).
            let winner = meta_opt
                .as_deref()
                .map(|meta| meta.dcc.as_str())
                .unwrap_or("");
            match global_handler() {
                Some(fallback) => {
                    let owner = self.name_only_fallback_owner(action_name, &fallback);
                    let is_copied_fallback = owner.is_some();
                    let follows_winner = winner.is_empty()
                        || winner == ANY_DCC
                        || winner == DEFAULT_DCC_SCOPE
                        || owner.as_deref() == Some(winner);
                    if !is_copied_fallback || follows_winner {
                        Some(fallback)
                    } else {
                        // A stale copy from another host must never run under
                        // the winner's metadata. Only the winner's own scoped
                        // callback is admissible; if it has none, fail closed.
                        self.handler_for_scope(winner, action_name)
                    }
                }
                None => {
                    // No name-only handler (for example an explicit override
                    // was removed). A surviving scoped binding for the
                    // metadata winner remains the authoritative callback.
                    self.handler_for_scope(winner, action_name)
                }
            }
        };
        let Some(handler) = handler else {
            let err = DispatchError::HandlerNotFound(action_name.to_string());
            if emit_events {
                self.emit_tool_failed(action_name, None, &err, started);
            }
            return Err(err);
        };
        // Gate with the metadata of the selected registration. When a scoped
        // lookup missed but a global-only handler was selected, use that
        // global registration's metadata for the enabled, affinity and input
        // validation checks; otherwise a disabled action would run (or an
        // invalid payload would pass) merely because its metadata lives
        // outside the requested scope. The scoped lookup still decides the
        // handler, so an out-of-scope entry never supplies a function.
        let gate_meta = if meta_opt.is_some() {
            meta_opt.clone()
        } else {
            self.registry.get_action_arc(action_name, None)
        };
        if let Some(meta) = gate_meta.as_deref() {
            if !meta.enabled {
                let err = DispatchError::ActionDisabled {
                    action: action_name.to_string(),
                    group: meta.group.clone(),
                };
                if emit_events {
                    self.emit_tool_failed(action_name, gate_meta.as_deref(), &err, started);
                }
                return Err(err);
            }
            if meta.enforce_thread_affinity {
                let actual = current_thread_affinity();
                if actual != meta.thread_affinity {
                    let err = DispatchError::ThreadAffinityViolation {
                        action: action_name.to_string(),
                        declared: meta.thread_affinity,
                        actual,
                    };
                    if emit_events {
                        self.emit_tool_failed(action_name, gate_meta.as_deref(), &err, started);
                    }
                    return Err(err);
                }
            }
        }

        // 3. Validation via pluggable strategy (#493).
        //    Runs on the original params WITHOUT _meta — safe for tools
        //    that declare `additionalProperties: false`.
        let outcome = match select_strategy(gate_meta.as_deref(), self.skip_empty_schema_validation)
            .validate(&params)
        {
            Ok(outcome) => outcome,
            Err(msg) => {
                let err = DispatchError::ValidationFailed(msg);
                if emit_events {
                    self.emit_tool_failed(action_name, gate_meta.as_deref(), &err, started);
                }
                return Err(err);
            }
        };

        // 3b. Inject _meta into params AFTER validation so the handler
        //     can consume request-level context (e.g. agent_context,
        //     credential_profile, permission_hint, project_scope).
        if let Value::Object(ref mut map) = params
            && let Some(m) = meta
        {
            map.insert("_meta".to_string(), m);
        }

        // 4. Call handler (short-circuit event payload construction when no subscribers match).
        if emit_events {
            let need_before = self.event_bus.has_before_subscribers("tool.dispatched");
            let need_after = self.event_bus.has_subscribers("tool.dispatched");
            if (need_before || need_after)
                && let Err(veto) = self.emit_vetoable_tool_event(
                    "tool.dispatched",
                    action_name,
                    meta_opt.as_deref(),
                    started,
                    json!({
                        "validation_skipped": outcome.skipped,
                    }),
                    need_before,
                    need_after,
                )
            {
                let err = DispatchError::Vetoed {
                    action: action_name.to_string(),
                    code: veto.code,
                    reason: veto.reason,
                };
                self.emit_tool_failed(action_name, meta_opt.as_deref(), &err, started);
                return Err(err);
            }
        }

        let output = match handler(params) {
            Ok(output) => output,
            Err(msg) => {
                let err = DispatchError::HandlerError(msg);
                if emit_events {
                    self.emit_tool_failed(action_name, meta_opt.as_deref(), &err, started);
                }
                return Err(err);
            }
        };

        if emit_events && self.event_bus.has_subscribers("tool.completed") {
            let result_success = tool_result_success(&output);
            self.emit_tool_event(
                "tool.completed",
                action_name,
                meta_opt.as_deref(),
                started,
                json!({
                    "validation_skipped": outcome.skipped,
                    "result_success": result_success,
                }),
            );
        }

        Ok(DispatchResult {
            action: action_name.to_string(),
            output,
            validation_skipped: outcome.skipped,
        })
    }

    fn emit_tool_failed(
        &self,
        action_name: &str,
        meta: Option<&ToolMeta>,
        err: &DispatchError,
        started: Instant,
    ) {
        if !self.event_bus.has_subscribers("tool.failed") {
            return;
        }
        let mut attributes = Map::new();
        attributes.insert("result_success".to_string(), json!(false));
        attributes.insert("error_kind".to_string(), json!(dispatch_error_kind(err)));
        attributes.insert("error_message".to_string(), json!(err.to_string()));
        if let DispatchError::Vetoed { code, reason, .. } = err {
            attributes.insert("veto_code".to_string(), json!(code));
            attributes.insert("veto_reason".to_string(), json!(reason));
        }
        self.emit_tool_event(
            "tool.failed",
            action_name,
            meta,
            started,
            Value::Object(attributes),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_vetoable_tool_event(
        &self,
        event_name: &str,
        action_name: &str,
        meta: Option<&ToolMeta>,
        started: Instant,
        attributes: Value,
        need_before: bool,
        need_after: bool,
    ) -> Result<(), EventVeto> {
        let (source, attributes) = tool_event_payload(action_name, meta, started, attributes);
        if need_before {
            let event = self.event_bus.before_event(
                event_name,
                source,
                Value::Object(Map::new()),
                attributes,
            )?;
            // A before hook may have registered the first ordinary subscriber
            // while running. Always publish the approved envelope here and let
            // the bus check current subscribers, so that subscriber does not
            // miss the event. `publish_event` is a no-op when nobody listens.
            self.event_bus.publish_event(&event);
        } else if need_after {
            let _ = self
                .event_bus
                .emit(event_name, source, Value::Object(Map::new()), attributes);
        }
        Ok(())
    }

    fn emit_tool_event(
        &self,
        event_name: &str,
        action_name: &str,
        meta: Option<&ToolMeta>,
        started: Instant,
        attributes: Value,
    ) {
        if !self.event_bus.has_subscribers(event_name) {
            return;
        }

        let (source, attributes) = tool_event_payload(action_name, meta, started, attributes);

        let _ = self
            .event_bus
            .emit(event_name, source, Value::Object(Map::new()), attributes);
    }

    /// Access the underlying registry.
    #[must_use]
    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }
}

pub(crate) fn dispatch_error_kind(err: &DispatchError) -> &'static str {
    match err {
        DispatchError::HandlerNotFound(_) => "handler_not_found",
        DispatchError::MetadataNotFound(_) => "metadata_not_found",
        DispatchError::ValidationFailed(_) => "validation_failed",
        DispatchError::HandlerError(_) => "handler_error",
        DispatchError::ActionDisabled { .. } => "action_disabled",
        DispatchError::ThreadAffinityViolation { .. } => "thread_affinity_violation",
        DispatchError::Vetoed { .. } => "event_vetoed",
    }
}

fn tool_result_success(output: &Value) -> bool {
    output
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub(crate) fn tool_event_payload(
    action_name: &str,
    meta: Option<&ToolMeta>,
    started: Instant,
    attributes: Value,
) -> (Value, Value) {
    let mut source = Map::new();
    let mut attrs = attributes.as_object().cloned().unwrap_or_default();
    attrs.insert("tool_slug".to_string(), json!(action_name));
    attrs.insert("tool_name".to_string(), json!(action_name));
    attrs.insert(
        "duration_ms".to_string(),
        json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
    );

    if let Some(meta) = meta {
        if !meta.dcc.is_empty() {
            source.insert("dcc_type".to_string(), json!(meta.dcc));
            attrs.insert("dcc_type".to_string(), json!(meta.dcc));
        }
        if let Some(skill_name) = &meta.skill_name {
            attrs.insert("skill_name".to_string(), json!(skill_name));
        }
        if !meta.group.is_empty() {
            attrs.insert("group".to_string(), json!(meta.group));
        }
        attrs.insert(
            "annotations".to_string(),
            serde_json::to_value(&meta.annotations).unwrap_or(Value::Null),
        );
    }

    (Value::Object(source), Value::Object(attrs))
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Returns `true` if the schema carries no real constraints — i.e. it is the
/// default placeholder `{"type":"object","properties":{}}` or any schema that
/// has no `required` fields and only an empty `properties` map.
pub(crate) fn is_default_schema(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return false;
    };
    // Must not have a "required" key with a non-empty array
    if let Some(req) = obj.get("required")
        && req.as_array().map(|a| !a.is_empty()).unwrap_or(false)
    {
        return false;
    }
    // Properties must be absent or an empty object
    if let Some(props) = obj.get("properties")
        && props.as_object().map(|p| !p.is_empty()).unwrap_or(false)
    {
        return false;
    }
    // No additional constraint keywords
    let constraint_keys = [
        "anyOf", "oneOf", "allOf", "not", "if", "then", "else", "enum", "const",
    ];
    for key in &constraint_keys {
        if obj.contains_key(*key) {
            return false;
        }
    }
    true
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "dispatcher_tests.rs"]
mod extra_tests;

#[cfg(test)]
#[path = "dispatcher_inline_tests.rs"]
mod inline_tests;
