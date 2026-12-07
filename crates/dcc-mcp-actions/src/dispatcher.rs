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

use dashmap::DashMap;
use serde_json::{Map, Value, json};

use dcc_mcp_models::ThreadAffinity;

use crate::events::{EventBus, EventVeto};
use crate::registry::{ToolMeta, ToolRegistry};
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
    /// If a handler already exists, it is replaced. A name-only registration
    /// is a full replacement: any DCC-scoped bindings installed earlier by a
    /// skill load are cleared so dispatch reaches this handler instead of a
    /// stale script function. Scoped registrations use
    /// [`Self::register_handler_for_dcc`] and are unaffected.
    pub fn register_handler<F>(&self, action_name: &str, f: F)
    where
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        self.remove_all_scoped_handlers_for(action_name);
        self.handlers.insert(action_name.to_string(), Arc::new(f));
    }

    /// Remove every DCC-scoped handler binding for `action_name`, including
    /// the empty (untyped) and `any` scopes. Used by name-only registration
    /// and runtime-wide cleanup so a stale scoped handler cannot keep
    /// executing after the binding is replaced or cleared.
    pub fn remove_all_scoped_handlers_for(&self, action_name: &str) -> usize {
        let before = self.scoped_handlers.len();
        self.scoped_handlers
            .retain(|(_, name), _| name.as_str() != action_name);
        before - self.scoped_handlers.len()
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
        self.scoped_handlers
            .remove(&(dcc.to_string(), action_name.to_string()))
            .is_some()
    }

    /// Return `true` if a handler is registered for `(dcc, action_name)`.
    #[must_use]
    pub fn has_handler_for_dcc(&self, dcc: &str, action_name: &str) -> bool {
        self.scoped_handlers
            .contains_key(&(dcc.to_string(), action_name.to_string()))
    }

    /// Return `true` when any DCC has a scoped handler for `action_name`.
    /// Used to avoid borrowing a different host's global same-name handler
    /// for a scoped call whose exact handler is missing.
    fn has_scoped_handlers_for(&self, action_name: &str) -> bool {
        self.scoped_handlers
            .iter()
            .any(|entry| entry.key().1 == action_name)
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

        // 2. Look up the handler belonging to the resolved entry. A scoped
        //    request may resolve to an `any`/untyped action when the host has no
        //    dedicated variant; in that case the handler must come from the
        //    same registration, not the last globally registered same-name tool.
        let handler = meta_opt
            .as_deref()
            .and_then(|meta| {
                self.scoped_handlers
                    .get(&(meta.dcc.clone(), action_name.to_string()))
                    .map(|r| Arc::clone(r.value()))
            })
            .or_else(|| {
                // Scoped calls must not silently borrow a different host's
                // global same-name handler. Legacy actions register their
                // handler only in the global map (no scoped handlers exist),
                // so the fallback stays available for those. Once any host
                // registers a scoped handler, a scoped call whose exact
                // handler is missing fails instead.
                let scoped_request = dcc_scope.is_some();
                if scoped_request && self.has_scoped_handlers_for(action_name) {
                    None
                } else {
                    self.handlers
                        .get(action_name)
                        .map(|r| Arc::clone(r.value()))
                }
            });
        let Some(handler) = handler else {
            let err = DispatchError::HandlerNotFound(action_name.to_string());
            if emit_events {
                self.emit_tool_failed(action_name, None, &err, started);
            }
            return Err(err);
        };
        if let Some(meta) = meta_opt.as_deref() {
            if !meta.enabled {
                let err = DispatchError::ActionDisabled {
                    action: action_name.to_string(),
                    group: meta.group.clone(),
                };
                if emit_events {
                    self.emit_tool_failed(action_name, meta_opt.as_deref(), &err, started);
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
                        self.emit_tool_failed(action_name, meta_opt.as_deref(), &err, started);
                    }
                    return Err(err);
                }
            }
        }

        // 3. Validation via pluggable strategy (#493).
        //    Runs on the original params WITHOUT _meta — safe for tools
        //    that declare `additionalProperties: false`.
        let outcome = match select_strategy(meta_opt.as_deref(), self.skip_empty_schema_validation)
            .validate(&params)
        {
            Ok(outcome) => outcome,
            Err(msg) => {
                let err = DispatchError::ValidationFailed(msg);
                if emit_events {
                    self.emit_tool_failed(action_name, meta_opt.as_deref(), &err, started);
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
mod tests {
    use super::*;
    use crate::registry::ToolMeta;
    use serde_json::json;

    fn make_dispatcher_with_action(schema: Value) -> (ToolDispatcher, ToolRegistry) {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "test_action".into(),
            dcc: "maya".into(),
            input_schema: schema,
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg.clone());
        (dispatcher, reg)
    }

    // ── happy path ────────────────────────────────────────────────────────────

    #[test]
    fn test_dispatch_echo() {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "echo".into(),
            dcc: "python".into(),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("echo", Ok);

        let result = dispatcher
            .dispatch("echo", json!({"msg": "hello"}), None)
            .unwrap();
        assert_eq!(result.action, "echo");
        assert_eq!(result.output, json!({"msg": "hello"}));
    }

    #[test]
    fn test_dispatch_enforces_thread_affinity_when_opted_in() {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "main_only".into(),
            dcc: "maya".into(),
            thread_affinity: ThreadAffinity::Main,
            enforce_thread_affinity: true,
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("main_only", |_| Ok(json!({"ok": true})));

        let err = dispatcher
            .dispatch("main_only", json!({}), None)
            .unwrap_err();
        assert!(matches!(err, DispatchError::ThreadAffinityViolation { .. }));
        assert!(err.to_string().contains("THREAD_AFFINITY_VIOLATION"));

        let result = with_thread_affinity(ThreadAffinity::Main, || {
            dispatcher.dispatch("main_only", json!({}), None)
        })
        .unwrap();
        assert_eq!(result.output, json!({"ok": true}));
    }

    #[test]
    fn test_dispatch_with_valid_schema() {
        let (dispatcher, _reg) = make_dispatcher_with_action(json!({
            "type": "object",
            "required": ["radius"],
            "properties": { "radius": { "type": "number", "minimum": 0.0 } }
        }));
        dispatcher.register_handler("test_action", |params| {
            let r = params["radius"].as_f64().unwrap_or(1.0);
            Ok(json!({ "created": true, "radius": r }))
        });

        let result = dispatcher
            .dispatch("test_action", json!({"radius": 5.0}), None)
            .unwrap();
        assert_eq!(result.output["radius"], json!(5.0));
        assert!(!result.validation_skipped);
    }

    #[cfg(not(feature = "python-bindings"))]
    #[test]
    fn test_dispatch_emits_tool_lifecycle_events() {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "echo".into(),
            dcc: "maya".into(),
            skill_name: Some("maya-core".into()),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("echo", Ok);

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&events);
        let _id = dispatcher
            .event_bus()
            .subscribe_event("tool.*".to_string(), move |event| {
                captured
                    .lock()
                    .unwrap()
                    .push((event.name.clone(), event.attributes.clone()));
            });

        let result = dispatcher
            .dispatch("echo", json!({"msg": "hello"}), None)
            .unwrap();
        assert_eq!(result.output, json!({"msg": "hello"}));

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, "tool.dispatched");
        assert_eq!(events[0].1["tool_slug"], "echo");
        assert_eq!(events[0].1["skill_name"], "maya-core");
        assert_eq!(events[0].1["dcc_type"], "maya");
        assert_eq!(events[1].0, "tool.completed");
        assert_eq!(events[1].1["result_success"], true);
    }

    #[cfg(not(feature = "python-bindings"))]
    #[test]
    fn test_dispatch_before_hook_veto_blocks_handler() {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "delete_scene".into(),
            dcc: "maya".into(),
            skill_name: Some("maya-danger".into()),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg);
        let handler_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handler_called_clone = Arc::clone(&handler_called);
        dispatcher.register_handler("delete_scene", move |_| {
            handler_called_clone.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({"deleted": true}))
        });

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&events);
        let _id = dispatcher
            .event_bus()
            .subscribe_event("tool.*".to_string(), move |event| {
                captured
                    .lock()
                    .unwrap()
                    .push((event.name.clone(), event.attributes.clone()));
            });
        let _before = dispatcher
            .event_bus()
            .before("tool.dispatched".to_string(), |event| {
                assert_eq!(event.attributes["tool_slug"], "delete_scene");
                Some(crate::events::EventVeto::with_code(
                    "policy_denied",
                    "destructive tools are disabled",
                ))
            })
            .unwrap();

        let err = dispatcher
            .dispatch("delete_scene", json!({}), None)
            .unwrap_err();

        assert!(matches!(
            err,
            DispatchError::Vetoed {
                ref action,
                ref code,
                ..
            } if action == "delete_scene" && code == "policy_denied"
        ));
        assert!(!handler_called.load(std::sync::atomic::Ordering::Relaxed));
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "tool.failed");
        assert_eq!(events[0].1["error_kind"], "event_vetoed");
        assert_eq!(events[0].1["veto_code"], "policy_denied");
    }

    #[cfg(not(feature = "python-bindings"))]
    #[test]
    fn test_dispatch_completed_event_respects_success_false_payload() {
        let reg = ToolRegistry::new();
        reg.register_action(ToolMeta {
            name: "soft_fail".into(),
            dcc: "maya".into(),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("soft_fail", |_| {
            Ok(json!({
                "success": false,
                "message": "tool reported a domain failure"
            }))
        });

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&events);
        let _id = dispatcher
            .event_bus()
            .subscribe_event("tool.*".to_string(), move |event| {
                captured
                    .lock()
                    .unwrap()
                    .push((event.name.clone(), event.attributes.clone()));
            });

        let result = dispatcher.dispatch("soft_fail", json!({}), None).unwrap();
        assert_eq!(result.output["success"], false);

        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["tool.dispatched", "tool.completed"]
        );
        assert_eq!(events[1].1["result_success"], false);
    }

    #[cfg(not(feature = "python-bindings"))]
    #[test]
    fn test_dispatch_validation_failure_emits_tool_failed() {
        let (dispatcher, _reg) = make_dispatcher_with_action(json!({
            "type": "object",
            "required": ["radius"]
        }));
        dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&events);
        let _id = dispatcher
            .event_bus()
            .subscribe_event("tool.*".to_string(), move |event| {
                captured
                    .lock()
                    .unwrap()
                    .push((event.name.clone(), event.attributes.clone()));
            });

        let err = dispatcher
            .dispatch("test_action", json!({}), None)
            .unwrap_err();
        assert!(matches!(err, DispatchError::ValidationFailed(_)));

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "tool.failed");
        assert_eq!(events[0].1["tool_slug"], "test_action");
        assert_eq!(events[0].1["error_kind"], "validation_failed");
        assert_eq!(events[0].1["result_success"], false);
    }

    #[test]
    fn test_dispatch_empty_schema_skips_validation() {
        let (dispatcher, _reg) = make_dispatcher_with_action(json!({}));
        dispatcher.register_handler("test_action", |_params| Ok(json!("ok")));

        let result = dispatcher
            .dispatch("test_action", json!({"anything": "goes"}), None)
            .unwrap();
        assert!(result.validation_skipped);
    }

    #[test]
    fn test_dispatch_no_metadata_skips_validation() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("orphan", |_| Ok(json!("no meta needed")));

        let result = dispatcher.dispatch("orphan", json!(null), None).unwrap();
        assert!(result.validation_skipped);
    }

    // ── error paths ───────────────────────────────────────────────────────────

    #[test]
    fn test_dispatch_handler_not_found() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);

        let err = dispatcher.dispatch("missing", json!({}), None).unwrap_err();
        assert!(matches!(err, DispatchError::HandlerNotFound(_)));
        assert!(err.to_string().contains("missing"));
    }

    #[test]
    fn test_dispatch_validation_fails_missing_required() {
        let (dispatcher, _reg) = make_dispatcher_with_action(json!({
            "type": "object",
            "required": ["radius"]
        }));
        dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

        let err = dispatcher
            .dispatch("test_action", json!({}), None)
            .unwrap_err();
        assert!(matches!(err, DispatchError::ValidationFailed(_)));
        assert!(err.to_string().contains("radius"));
    }

    #[test]
    fn test_dispatch_validation_fails_type_mismatch() {
        let (dispatcher, _reg) = make_dispatcher_with_action(json!({
            "type": "object",
            "properties": { "x": { "type": "number" } }
        }));
        dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

        let err = dispatcher
            .dispatch("test_action", json!({"x": "not_a_number"}), None)
            .unwrap_err();
        assert!(matches!(err, DispatchError::ValidationFailed(_)));
    }

    #[test]
    fn test_dispatch_handler_error() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("failing", |_| Err("something went wrong".into()));

        let err = dispatcher.dispatch("failing", json!({}), None).unwrap_err();
        assert!(matches!(err, DispatchError::HandlerError(_)));
        assert!(err.to_string().contains("something went wrong"));
    }

    // ── handler management ────────────────────────────────────────────────────

    #[test]
    fn test_has_handler() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        assert!(!dispatcher.has_handler("my_action"));
        dispatcher.register_handler("my_action", |_| Ok(json!(null)));
        assert!(dispatcher.has_handler("my_action"));
    }

    #[test]
    fn test_handler_count() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        assert_eq!(dispatcher.handler_count(), 0);
        dispatcher.register_handler("a", |_| Ok(json!(null)));
        dispatcher.register_handler("b", |_| Ok(json!(null)));
        assert_eq!(dispatcher.handler_count(), 2);
    }

    #[test]
    fn test_handler_names_sorted() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("zz", |_| Ok(json!(null)));
        dispatcher.register_handler("aa", |_| Ok(json!(null)));
        dispatcher.register_handler("mm", |_| Ok(json!(null)));

        let names = dispatcher.handler_names();
        assert_eq!(names, vec!["aa", "mm", "zz"]);
    }

    #[test]
    fn test_remove_handler() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("to_remove", |_| Ok(json!(null)));
        assert!(dispatcher.has_handler("to_remove"));
        assert!(dispatcher.remove_handler("to_remove"));
        assert!(!dispatcher.has_handler("to_remove"));
        assert!(!dispatcher.remove_handler("to_remove")); // second time returns false
    }

    #[test]
    fn test_replace_handler() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handler("action", |_| Ok(json!("v1")));
        dispatcher.register_handler("action", |_| Ok(json!("v2")));

        let result = dispatcher.dispatch("action", json!({}), None).unwrap();
        assert_eq!(result.output, json!("v2"));
    }

    #[test]
    fn test_register_handlers_batch() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        dispatcher.register_handlers([
            ("a", (|_: Value| Ok(json!(1))) as fn(Value) -> _),
            ("b", |_| Ok(json!(2))),
            ("c", |_| Ok(json!(3))),
        ]);
        assert_eq!(dispatcher.handler_count(), 3);
        assert!(dispatcher.has_handler("a"));
        assert!(dispatcher.has_handler("c"));
    }

    // ── clone / debug ─────────────────────────────────────────────────────────

    #[test]
    fn test_dispatcher_clone_shares_handlers() {
        let reg = ToolRegistry::new();
        let d1 = ToolDispatcher::new(reg);
        d1.register_handler("shared", |_| Ok(json!("ok")));
        let d2 = d1.clone();
        // Both share the same Arc<DashMap<...>> handler map
        assert!(d2.has_handler("shared"));
    }

    #[test]
    fn test_dispatcher_debug() {
        let reg = ToolRegistry::new();
        let dispatcher = ToolDispatcher::new(reg);
        let s = format!("{dispatcher:?}");
        assert!(s.contains("ToolDispatcher"));
    }

    // ── dispatch_error display ────────────────────────────────────────────────

    #[test]
    fn test_dispatch_error_display_handler_not_found() {
        let err = DispatchError::HandlerNotFound("my_fn".into());
        assert!(err.to_string().contains("my_fn"));
    }

    #[test]
    fn test_dispatch_error_display_validation() {
        let err = DispatchError::ValidationFailed("field missing".into());
        assert!(err.to_string().contains("validation failed"));
    }

    #[test]
    fn test_dispatch_error_display_metadata_not_found() {
        let err = DispatchError::MetadataNotFound("x".into());
        assert!(err.to_string().contains("x"));
    }

    #[test]
    fn test_dispatch_error_is_error() {
        let err: Box<dyn std::error::Error> = Box::new(DispatchError::HandlerNotFound("x".into()));
        assert!(!err.to_string().is_empty());
    }

    // ── _meta injection tests (PIP-520) ──────────────────────────────

    #[test]
    fn meta_is_injected_after_validation() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "test_tool".into(),
            dcc: "maya".into(),
            input_schema: json!({
                "type": "object",
                "properties": {"name": {"type": "string"}},
            }),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry.clone());
        dispatcher.register_handler("test_tool", |params| {
            let meta = params.get("_meta");
            assert!(
                meta.is_some(),
                "_meta should be injected when meta is provided"
            );
            assert_eq!(meta.unwrap()["allowed_key"], "value1");
            Ok(json!({"status": "ok"}))
        });
        let meta = json!({"allowed_key": "value1"});
        let result = dispatcher
            .dispatch("test_tool", json!({"name": "test"}), Some(meta))
            .unwrap();
        assert_eq!(result.output["status"], "ok");
    }

    #[test]
    fn no_meta_no_injection_backward_compatible() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "test_tool".into(),
            dcc: "maya".into(),
            input_schema: json!({"type": "object", "properties": {"name": {"type": "string"}}}),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry.clone());
        dispatcher.register_handler("test_tool", |params| {
            assert!(
                params.get("_meta").is_none(),
                "_meta should NOT be present when meta is None"
            );
            Ok(json!({"status": "ok"}))
        });
        let result = dispatcher
            .dispatch("test_tool", json!({"name": "test"}), None)
            .unwrap();
        assert_eq!(result.output["status"], "ok");
    }

    #[test]
    fn additional_properties_false_still_works_with_meta() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "strict_tool".into(),
            dcc: "maya".into(),
            input_schema: json!({
                "type": "object",
                "properties": {"radius": {"type": "number"}},
                "required": ["radius"],
                "additionalProperties": false,
            }),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry.clone());
        dispatcher.register_handler("strict_tool", |params| {
            // Handler receives _meta injected AFTER validation
            assert!(params.get("_meta").is_some());
            // The declared property still works
            assert_eq!(params["radius"], 2.0);
            Ok(json!({"created": true}))
        });
        let meta = json!({"agent_context": {"session_id": "123"}});
        // This should pass validation (no _meta during validation), then handler gets _meta
        let result = dispatcher
            .dispatch("strict_tool", json!({"radius": 2.0}), Some(meta))
            .unwrap();
        assert_eq!(result.output["created"], true);
    }

    #[test]
    fn meta_is_not_injected_when_params_is_not_object() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "array_tool".into(),
            dcc: "maya".into(),
            input_schema: json!({"type": "array", "items": {"type": "number"}}),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry.clone());
        dispatcher.register_handler("array_tool", |params| {
            // params is an array, not an object, so _meta is not injected
            assert!(params.as_array().is_some());
            Ok(json!({"handled": true}))
        });
        let meta = json!({"agent_context": {"session_id": "123"}});
        let result = dispatcher
            .dispatch("array_tool", json!([1, 2, 3]), Some(meta))
            .unwrap();
        assert_eq!(result.output["handled"], true);
    }

    #[test]
    fn dcc_scope_selects_the_scoped_handler_and_schema() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "maya".into(),
            description: "Maya variant".into(),
            input_schema: json!({"type": "object", "properties": {"from_maya": {"type": "boolean"}}}),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "blender".into(),
            description: "Blender variant".into(),
            input_schema: json!({"type": "object", "properties": {"from_blender": {"type": "boolean"}}}),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry);
        dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "global"})));
        dispatcher
            .register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));

        // A scoped call runs the scoped handler and validates its schema.
        let result = dispatcher
            .dispatch(
                "shared_op",
                json!({"from_maya": true}),
                Some(json!({"dcc": {"scope": "maya"}})),
            )
            .unwrap();
        assert_eq!(result.output["handler"], "maya");

        // The scoped registration also fills the global fallback, so an
        // unscoped call keeps working and resolves the most recent handler.
        let result = dispatcher.dispatch("shared_op", json!({}), None).unwrap();
        assert_eq!(result.output["handler"], "maya");
    }

    #[test]
    fn scoped_any_action_uses_matching_handler_not_global_last_registration() {
        let registry = ToolRegistry::new();
        // Maya has no dedicated entry: the scoped lookup resolves `any`.
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "any".into(),
            description: "Universal variant".into(),
            input_schema: json!({"type": "object", "properties": {"universal": {"type": "boolean"}}}),
            ..Default::default()
        });
        // Blender registered last and owns the global handler under this name.
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "blender".into(),
            description: "Blender variant".into(),
            input_schema: json!({"type": "object", "properties": {"blender_only": {"type": "boolean"}}}),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry);
        dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "global"})));
        dispatcher.register_handler_for_dcc("any", "shared_op", |_| Ok(json!({"handler": "any"})));

        // Resolving to `any` must run the `any` handler and validate its
        // schema, not the last globally registered Blender handler.
        let result = dispatcher
            .dispatch(
                "shared_op",
                json!({"universal": true}),
                Some(json!({"dcc": {"scope": "maya"}})),
            )
            .unwrap();
        assert_eq!(result.output["handler"], "any");
    }

    /// A resolved entry without a matching scoped handler must fail rather
    /// than silently run another host's global same-name handler. This covers
    /// the runtime SDK path, which registers metadata for a DCC but installs
    /// the handler only into the global map.
    #[test]
    fn scoped_call_without_matching_handler_does_not_use_another_host_handler() {
        let registry = ToolRegistry::new();
        // Blender owns the global handler and a scoped handler for its host.
        // Maya resolves its own metadata but has no handler at its key.
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "maya".into(),
            description: "Maya variant".into(),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "blender".into(),
            description: "Blender variant".into(),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry);
        dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "blender"})));
        dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
            Ok(json!({"handler": "blender"}))
        });

        let err = dispatcher
            .dispatch(
                "shared_op",
                json!({}),
                Some(json!({"dcc": {"scope": "maya"}})),
            )
            .unwrap_err();
        assert!(
            matches!(err, DispatchError::HandlerNotFound(_)),
            "expected HandlerNotFound, got {err:?}"
        );
    }

    /// After a scoped entry is unloaded, a call still carrying that scope must
    /// not silently validate against and run the surviving global same-name
    /// entry from a different host. A scoped metadata lookup does not fall back
    /// to the global name map, so the call fails instead.
    #[test]
    fn scoped_call_after_unload_does_not_fall_back_to_global_from_another_host() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "maya".into(),
            description: "Maya variant".into(),
            ..Default::default()
        });
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "blender".into(),
            description: "Blender variant".into(),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry.clone());
        dispatcher
            .register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));
        dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
            Ok(json!({"handler": "blender"}))
        });

        // Unload the Maya skill; the global slot now holds Blender's entry.
        assert!(registry.unregister("shared_op", Some("maya")));

        // A Maya-scoped call must not run Blender's surviving global tool.
        let err = dispatcher
            .dispatch(
                "shared_op",
                json!({}),
                Some(json!({"dcc": {"scope": "maya"}})),
            )
            .unwrap_err();
        assert!(
            matches!(err, DispatchError::HandlerNotFound(_)),
            "expected HandlerNotFound, got {err:?}"
        );

        // An unscoped call keeps working against the surviving Blender entry.
        let result = dispatcher.dispatch("shared_op", json!({}), None).unwrap();
        assert_eq!(result.output["handler"], "blender");
    }

    /// A name-only registration must fully replace an earlier same-name
    /// handler, including scoped bindings installed by a skill load. Otherwise
    /// a Python adapter's `register_handler` appears to succeed while dispatch
    /// keeps running the stale scoped script function.
    #[test]
    fn name_only_register_handler_replaces_stale_scoped_binding() {
        let registry = ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "shared_op".into(),
            dcc: "maya".into(),
            description: "Maya variant".into(),
            ..Default::default()
        });
        let dispatcher = ToolDispatcher::new(registry);
        dispatcher.register_handler_for_dcc("maya", "shared_op", |_| {
            Ok(json!({"handler": "stale-script"}))
        });

        // The Python adapter re-registers the same name with a name-only
        // handler. This must win for both scoped and unscoped calls.
        dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "python"})));
        assert!(!dispatcher.has_handler_for_dcc("maya", "shared_op"));

        let scoped = dispatcher
            .dispatch(
                "shared_op",
                json!({}),
                Some(json!({"dcc": {"scope": "maya"}})),
            )
            .unwrap();
        assert_eq!(scoped.output["handler"], "python");

        let unscoped = dispatcher.dispatch("shared_op", json!({}), None).unwrap();
        assert_eq!(unscoped.output["handler"], "python");
    }

    /// Removing all scoped handlers for a name must include the empty
    /// (untyped) and `any` scopes, so a runtime-wide clear cannot leave a
    /// stale binding that a later name-only registration would resurrect.
    #[test]
    fn remove_all_scoped_handlers_includes_untyped_and_any_scopes() {
        let dispatcher = ToolDispatcher::new(ToolRegistry::new());
        dispatcher.register_handler_for_dcc("", "shared_op", |_| Ok(json!({"handler": "untyped"})));
        dispatcher.register_handler_for_dcc("any", "shared_op", |_| Ok(json!({"handler": "any"})));
        dispatcher
            .register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));

        assert_eq!(dispatcher.remove_all_scoped_handlers_for("shared_op"), 3);
        assert!(!dispatcher.has_handler_for_dcc("", "shared_op"));
        assert!(!dispatcher.has_handler_for_dcc("any", "shared_op"));
        assert!(!dispatcher.has_handler_for_dcc("maya", "shared_op"));
    }
}
