//! Core service layer for the per-DCC REST skill API (#658).
//!
//! Every handler in [`super::router`] delegates here, so this module is
//! the single place that knows how to turn a REST request into a
//! validated dispatch against a [`ToolDispatcher`].

use std::sync::Arc;

use arc_swap::ArcSwap;
use parking_lot::RwLock;
use serde_json::Value;

use dcc_mcp_actions::dispatcher::ToolDispatcher;
use dcc_mcp_gateway_search::{
    LAYER_DOMAIN, LAYER_EXAMPLE, LAYER_INFRASTRUCTURE, LAYER_THIN_HARNESS, RankPolicy,
    SearchQuery as RankingQuery, SearchRecord, apply_rank_policy, rank_all,
};
use dcc_mcp_models::NextTools;
use dcc_mcp_skills::SkillCatalog;

use super::errors::{ServiceError, ServiceErrorKind};
use crate::search_index::action_metadata;

use super::catalog_source::safety_annotations;
pub use super::catalog_source::{
    CatalogAction, CatalogSnapshot, CatalogSource, SkillCatalogSource,
};
pub use super::invoker::{
    DispatcherInvoker, InvocationCancellation, ToolInvoker, dispatch_error_to_service_error,
};
#[cfg(test)]
pub use super::types::SkillGroupState;
pub use super::types::{
    CallDispatchOutcome, CallOutcome, CallRequest, ContextSnapshot, DescribeRequest,
    DescribeResponse, EmptyJobController, EmptyPromptProvider, EmptyResourceProvider, EventStream,
    JobController, JobEvent, LoadSkillRequest, PendingCall, ProgressiveNextStep,
    PromptArgumentSpec, PromptContent, PromptGetResponse, PromptListEntry, PromptMessage,
    PromptProvider, ResourceContent, ResourceEvent, ResourceEventStream, ResourceListEntry,
    ResourceProvider, ResourceReadResponse, SearchRequest, SearchResponse, SkillLifecycleResponse,
    SkillListEntry, ToolSlug, UnloadSkillRequest,
};

/// Attach the DCC scope of the resolved catalog entry as `_meta.dcc.scope`
/// when a REST call does not carry one explicitly.
///
/// The dispatcher selects both the validation schema and the handler from the
/// scoped registration. A fully-qualified slug already selects a concrete
/// catalog entry, so that entry's DCC is authoritative: falling back to the
/// configured host DCC could run a same-name tool owned by another host while
/// the response still cites the requested slug. The host DCC is only a
/// fallback for universal (`any`/untyped) entries, which also makes an
/// adapter's host-scoped handler replacement visible to REST like MCP.
fn with_dispatch_scope(
    meta: Option<Value>,
    resolved_dcc: Option<&str>,
    host_dcc_type: Option<&str>,
) -> Option<Value> {
    // The registry looks up DCC buckets by exact key. A caller's explicit
    // scope that matches the resolved concrete entry case-insensitively must
    // be forwarded as that entry's DCC, otherwise a mixed-case spelling (e.g.
    // "Maya" for "maya") misses the concrete registration and falls through
    // to a generic same-name tool. This canonicalization is required even
    // when no host DCC is configured: the scope was explicit and already
    // accepted by `reject_conflicting_explicit_scope`.
    let canonical_resolved = resolved_dcc
        .map(str::trim)
        .filter(|dcc| !dcc.is_empty() && !dcc.eq_ignore_ascii_case("any"));

    // With no metadata there is nothing to canonicalize, and injecting a
    // scope requires a configured host. Preserve the legacy unscoped result.
    if meta.is_none()
        && host_dcc_type
            .map(str::trim)
            .filter(|dcc| !dcc.is_empty())
            .is_none()
    {
        return None;
    }
    let mut value = meta.unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let explicit_scope = value
        .pointer("/dcc/scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_string);
    if let Some(explicit) = explicit_scope {
        if let Some(canonical) =
            canonical_resolved.filter(|dcc| dcc.eq_ignore_ascii_case(&explicit))
            && canonical != explicit
            && let Some(Value::Object(dcc)) = value.get_mut("dcc")
        {
            dcc.insert("scope".to_string(), Value::String(canonical.to_string()));
        }
        return Some(value);
    }

    // No explicit scope: inject the resolved concrete DCC (or the configured
    // host) so an adapter's host-scoped handler replacement is visible to
    // REST like MCP. Without a configured host, keep the legacy unscoped
    // behavior for calls that did not carry a scope.
    let Some(configured_host) = host_dcc_type.map(str::trim).filter(|dcc| !dcc.is_empty()) else {
        return Some(value);
    };
    let host_dcc = canonical_resolved.unwrap_or(configured_host);
    if let Value::Object(map) = &mut value {
        // A caller may send a non-object `dcc` (e.g. a legacy string). It
        // cannot carry a scope, so replace it rather than silently skipping
        // injection and leaving the call unscoped.
        let dcc = map
            .entry("dcc")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !dcc.is_object() {
            *dcc = Value::Object(serde_json::Map::new());
        }
        if let Value::Object(dcc) = dcc {
            dcc.insert("scope".to_string(), Value::String(host_dcc.to_string()));
        }
    }
    Some(value)
}

/// Reject an explicit `_meta.dcc.scope` that conflicts with the DCC of a
/// concrete catalog entry. A fully-qualified slug selects a specific entry,
/// so honouring a different explicit scope would dispatch the same-name tool
/// of another host while the response still cites the requested slug.
/// Universal (`any`/untyped) entries have no concrete DCC and accept any
/// explicit scope.
fn reject_conflicting_explicit_scope(
    meta: Option<&Value>,
    action_dcc: &str,
) -> Result<(), ServiceError> {
    let concrete_dcc = action_dcc.trim();
    if concrete_dcc.is_empty() || concrete_dcc.eq_ignore_ascii_case("any") {
        return Ok(());
    }
    if let Some(scope) = meta
        .and_then(|value| value.pointer("/dcc/scope"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        && !scope.eq_ignore_ascii_case(concrete_dcc)
    {
        return Err(ServiceError::new(
            ServiceErrorKind::BadRequest,
            format!("explicit dcc scope '{scope}' conflicts with tool owned by '{concrete_dcc}'"),
        )
        .with_hint(format!(
            "use a '{concrete_dcc}' scope or omit `_meta.dcc.scope`"
        )));
    }
    Ok(())
}

fn should_dispatch_async(meta: Option<&Value>, action: &CatalogAction) -> bool {
    let request_opt_in = meta.is_some_and(|value| {
        value
            .pointer("/dcc/async")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    // Preserve the REST-only legacy alias. A present canonical value wins,
    // including null; an alias must not turn that into an implicit opt-in.
    let progress_token = meta.and_then(|value| {
        value
            .get("progressToken")
            .or_else(|| value.get("progress_token"))
    });
    action
        .execution
        .should_dispatch_async(request_opt_in, progress_token)
}

#[derive(Clone, Copy)]
struct ActionRecordRef<'a> {
    idx: usize,
    action: &'a CatalogAction,
}

impl SearchRecord for ActionRecordRef<'_> {
    fn tool_slug(&self) -> &str {
        &self.action.action_name
    }
    fn backend_tool(&self) -> &str {
        &self.action.action_name
    }
    fn summary(&self) -> &str {
        &self.action.description
    }
    fn skill_name(&self) -> Option<&str> {
        Some(&self.action.skill_name)
    }
    fn tags(&self) -> &[String] {
        &self.action.tags
    }
    fn search_tokens(&self) -> &[String] {
        &self.action.search_tokens
    }
    fn search_aliases(&self) -> &[String] {
        &self.action.search_aliases
    }
    fn dcc_type(&self) -> &str {
        &self.action.dcc
    }
    fn instance_id(&self) -> uuid::Uuid {
        uuid::Uuid::nil()
    }
    fn loaded(&self) -> bool {
        self.action.loaded
    }
    fn rank_layer(&self) -> Option<&str> {
        self.action.layer.as_deref()
    }
    fn rank_path_source(&self) -> Option<&str> {
        Some(&self.action.path_source)
    }
    fn rank_scope(&self) -> u8 {
        match self.action.scope.as_str() {
            "admin" => 4,
            "system" => 3,
            "team" => 2,
            "user" => 1,
            _ => 0,
        }
    }
}

struct ServiceSnapshotEntry {
    initialized: bool,
    version: u64,
    snapshot: Arc<CatalogSnapshot>,
}

/// Orchestrates `search` / `describe` / `call` on top of a
/// [`SkillCatalogSource`] and a [`ToolInvoker`]. Cheap to clone —
/// every field is an `Arc`.
#[derive(Clone)]
pub struct SkillRestService {
    catalog: Arc<dyn SkillCatalogSource>,
    invoker: Arc<dyn ToolInvoker>,
    resources: Arc<dyn ResourceProvider>,
    prompts: Arc<dyn PromptProvider>,
    jobs: Arc<dyn JobController>,
    context: Arc<RwLock<ContextSnapshot>>,
    context_provider: Option<Arc<dyn Fn() -> ContextSnapshot + Send + Sync>>,
    /// Configured host DCC, applied as `_meta.dcc.scope` on calls that omit it.
    /// Keeps REST dispatch on the same scoped registration the MCP route
    /// selects (see `ServerState::host_dcc_type`).
    host_dcc_type: Option<String>,
    snapshot_cache: Arc<ArcSwap<ServiceSnapshotEntry>>,
    rebuild_lock: Arc<parking_lot::Mutex<()>>,
}

impl SkillRestService {
    /// Build a service from the default concrete impls.
    pub fn from_catalog_and_dispatcher(
        catalog: Arc<SkillCatalog>,
        dispatcher: Arc<ToolDispatcher>,
    ) -> Self {
        let catalog_source = Arc::new(CatalogSource::new(catalog));
        let invoker = Arc::new(DispatcherInvoker::new(dispatcher));
        Self::new(catalog_source, invoker)
    }

    /// Construct with the catalog + invoker only. Resources and prompts
    /// default to empty providers — wire real implementations in via
    /// [`Self::with_resources`] and [`Self::with_prompts`] when the
    /// embedder has them ready.
    pub fn new(catalog: Arc<dyn SkillCatalogSource>, invoker: Arc<dyn ToolInvoker>) -> Self {
        let initial_entry = ServiceSnapshotEntry {
            initialized: false,
            version: 0,
            snapshot: Arc::new(CatalogSnapshot::default()),
        };
        Self {
            catalog,
            invoker,
            resources: Arc::new(EmptyResourceProvider),
            prompts: Arc::new(EmptyPromptProvider),
            jobs: Arc::new(EmptyJobController),
            context: Arc::new(RwLock::new(ContextSnapshot::default())),
            context_provider: None,
            host_dcc_type: None,
            snapshot_cache: Arc::new(ArcSwap::from_pointee(initial_entry)),
            rebuild_lock: Arc::new(parking_lot::Mutex::new(())),
        }
    }

    fn snapshot(&self) -> Arc<CatalogSnapshot> {
        if let Some(snap) = self.catalog.snapshot() {
            return snap;
        }
        if let Some(version) = self.catalog.catalog_version() {
            let cached = self.snapshot_cache.load();
            if cached.initialized && cached.version == version {
                return Arc::clone(&cached.snapshot);
            }
            let _guard = self.rebuild_lock.lock();
            let version_before = self.catalog.catalog_version().unwrap_or(version);
            let cached = self.snapshot_cache.load();
            if cached.initialized && cached.version == version_before {
                return Arc::clone(&cached.snapshot);
            }
            let rebuilt = Arc::new(CatalogSnapshot::from_actions(self.catalog.list_actions()));
            self.snapshot_cache.store(Arc::new(ServiceSnapshotEntry {
                initialized: true,
                version: version_before,
                snapshot: Arc::clone(&rebuilt),
            }));
            return rebuilt;
        }
        Arc::new(CatalogSnapshot::from_actions(self.catalog.list_actions()))
    }

    fn snapshot_for_call(&self) -> Arc<CatalogSnapshot> {
        if let Some(snap) = self.catalog.snapshot_for_call() {
            return snap;
        }
        self.snapshot()
    }

    /// Wire in a real [`ResourceProvider`]. Returns `Self` so the
    /// builder pattern composes.
    #[must_use]
    pub fn with_resources(mut self, resources: Arc<dyn ResourceProvider>) -> Self {
        self.resources = resources;
        self
    }

    /// Wire in a real [`PromptProvider`].
    #[must_use]
    pub fn with_prompts(mut self, prompts: Arc<dyn PromptProvider>) -> Self {
        self.prompts = prompts;
        self
    }

    /// Wire in a real [`JobController`] (#818 phase 1b).
    #[must_use]
    pub fn with_jobs(mut self, jobs: Arc<dyn JobController>) -> Self {
        self.jobs = jobs;
        self
    }

    /// Set the configured host DCC applied to REST calls that carry no scope.
    ///
    /// Mirrors the MCP route's `host_dcc_type` so a host-scoped adapter handler
    /// replacement is also selected through `POST /v1/call`. Callers may still
    /// override the scope per request via `_meta.dcc.scope`.
    #[must_use]
    pub fn with_host_dcc_type(mut self, dcc_type: impl Into<String>) -> Self {
        self.host_dcc_type = Some(dcc_type.into());
        self
    }

    /// Read live DCC context from the embedder when `/v1/context` is requested.
    #[must_use]
    pub fn with_context_provider(
        mut self,
        provider: Arc<dyn Fn() -> ContextSnapshot + Send + Sync>,
    ) -> Self {
        self.context_provider = Some(provider);
        self
    }

    /// Read-only access to the resource provider for handlers.
    pub fn resources(&self) -> &dyn ResourceProvider {
        self.resources.as_ref()
    }

    /// Read-only access to the prompt provider for handlers.
    pub fn prompts(&self) -> &dyn PromptProvider {
        self.prompts.as_ref()
    }

    /// Read-only access to the job controller for handlers.
    pub fn jobs(&self) -> &dyn JobController {
        self.jobs.as_ref()
    }

    /// Update the DCC context snapshot surfaced through `/v1/context`.
    pub fn update_context<F: FnOnce(&mut ContextSnapshot)>(&self, f: F) {
        f(&mut self.context.write());
    }

    /// Current context snapshot — never an error; missing fields are
    /// simply `None`.
    #[must_use]
    pub fn context_snapshot(&self) -> ContextSnapshot {
        let mut snap = self
            .context_provider
            .as_ref()
            .map_or_else(|| self.context.read().clone(), |provider| provider());
        let catalog_snap = self.snapshot_for_call();
        snap.action_count = catalog_snap.action_count;
        snap.loaded_skill_count = catalog_snap.loaded_skill_count;
        snap
    }

    /// Search + filter the action catalog.
    pub fn search(&self, req: &SearchRequest) -> SearchResponse {
        let snap = self.snapshot();
        let scope_filter = req
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let dcc_filter = req
            .dcc_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let dcc_types: Vec<String> = req
            .dcc_types
            .iter()
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        let tags_filter: Vec<String> = req
            .tags
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let tags_any: Vec<String> = req
            .tags_any
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();

        let candidates: Vec<ActionRecordRef<'_>> = snap
            .actions
            .iter()
            .enumerate()
            .filter(|(_, action)| !req.loaded_only || action.loaded)
            .filter(|(_, action)| {
                scope_filter.is_none_or(|scope| action.scope.eq_ignore_ascii_case(scope))
            })
            .filter(|(_, action)| {
                (dcc_filter.is_none() && dcc_types.is_empty())
                    || dcc_filter
                        .as_deref()
                        .is_some_and(|f| action.precomputed.dcc_lower == f)
                    || dcc_types.contains(&action.precomputed.dcc_lower)
            })
            .filter(|(_, action)| {
                tags_filter
                    .iter()
                    .all(|t| action.precomputed.tags_lower.iter().any(|at| at == t))
            })
            .filter(|(_, action)| {
                tags_any.is_empty()
                    || tags_any
                        .iter()
                        .any(|t| action.precomputed.tags_lower.iter().any(|at| at == t))
            })
            .map(|(idx, action)| ActionRecordRef { idx, action })
            .collect();

        let limit = req.limit.unwrap_or(usize::MAX);
        let query_trimmed = req.query.as_deref().map(str::trim).unwrap_or("");

        if query_trimmed.is_empty() {
            let explicit_layer = tags_filter.iter().chain(tags_any.iter()).any(|tag| {
                matches!(
                    tag.as_str(),
                    LAYER_DOMAIN | LAYER_THIN_HARNESS | LAYER_INFRASTRUCTURE | LAYER_EXAMPLE
                )
            });
            let mut scored: Vec<(u32, u8, usize)> = candidates
                .iter()
                .filter_map(|rec| {
                    let score = apply_rank_policy(
                        0,
                        rec.rank_layer(),
                        rec.rank_path_source(),
                        RankPolicy {
                            exact_name: false,
                            explicit_layer,
                        },
                    )?;
                    Some((score, rec.rank_scope(), rec.idx))
                })
                .collect();
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| {
                    snap.actions[a.2]
                        .action_name
                        .cmp(&snap.actions[b.2].action_name)
                })
            });
            let hits: Vec<SkillListEntry> = scored
                .into_iter()
                .take(limit)
                .map(|(_, _, idx)| snap.entries[idx].clone())
                .collect();
            return SearchResponse {
                total: hits.len(),
                hits,
            };
        }

        let ranked = rank_all(
            &candidates,
            &RankingQuery {
                query: query_trimmed.to_string(),
                tags: req.tags.clone(),
                loaded_only: None,
                ..RankingQuery::default()
            },
        );
        let hits: Vec<SkillListEntry> = ranked
            .into_iter()
            .take(limit)
            .map(|hit| snap.entries[hit.record.idx].clone())
            .collect();

        SearchResponse {
            total: hits.len(),
            hits,
        }
    }

    /// Load a discovered skill through REST without requiring an MCP
    /// `tools/call` wrapper.
    pub fn load_skill(
        &self,
        req: &LoadSkillRequest,
    ) -> Result<SkillLifecycleResponse, ServiceError> {
        let skill_name = req.skill_name.trim();
        if skill_name.is_empty() {
            return Err(ServiceError::new(
                ServiceErrorKind::BadRequest,
                "skill_name must be a non-empty string",
            ));
        }
        let actions = self.catalog.load_skill(skill_name)?;
        Ok(SkillLifecycleResponse {
            skill_name: skill_name.to_string(),
            actions,
            removed: None,
        })
    }

    /// Unload a skill through REST without requiring an MCP wrapper.
    pub fn unload_skill(
        &self,
        req: &UnloadSkillRequest,
    ) -> Result<SkillLifecycleResponse, ServiceError> {
        let skill_name = req.skill_name.trim();
        if skill_name.is_empty() {
            return Err(ServiceError::new(
                ServiceErrorKind::BadRequest,
                "skill_name must be a non-empty string",
            ));
        }
        let removed = self.catalog.unload_skill(skill_name)?;
        Ok(SkillLifecycleResponse {
            skill_name: skill_name.to_string(),
            actions: Vec::new(),
            removed: Some(removed),
        })
    }

    /// Resolve a slug to the full action record, including schema.
    pub fn describe(&self, req: &DescribeRequest) -> Result<DescribeResponse, ServiceError> {
        let snap = self.snapshot();
        let idx = snap.resolve_slug_index(&req.tool_slug)?;
        let action = &snap.actions[idx];
        let entry = snap.entries[idx].clone();
        let annotations = safety_annotations(&action.annotations);
        let mut metadata = action_metadata(action);
        // Surface next-tools hints at describe-time so agents can pre-plan
        // both the success path and failure recovery before calling the
        // tool (issue #1408). Mirrors the post-call `_meta["dcc.next_tools"]`
        // convention, but exposes both branches at once.
        if let Some(next_tools) = next_tools_meta_value(&action.next_tools)
            && let Some(obj) = metadata.as_object_mut()
        {
            obj.insert("dcc.next_tools".to_string(), next_tools);
        }
        let mut annotations = annotations.unwrap_or_else(|| serde_json::json!({}));
        annotations["tags"] = serde_json::json!(action.tags);
        annotations["scope"] = serde_json::json!(action.scope);
        annotations["loaded"] = serde_json::json!(action.loaded);
        annotations["dcc"] = serde_json::json!(action.dcc);
        let metadata =
            Some(metadata).filter(|value| !value.as_object().is_none_or(|m| m.is_empty()));
        Ok(DescribeResponse {
            entry,
            description: action.description.clone(),
            input_schema: if req.include_schema {
                Some(action.input_schema.clone())
            } else {
                None
            },
            annotations,
            metadata,
        })
    }

    /// Invoke a tool by slug.
    pub async fn call(&self, req: &CallRequest) -> Result<CallOutcome, ServiceError> {
        let (action_name, action_dcc) = {
            let snap = self.snapshot_for_call();
            let action = Self::resolve_callable_action(&snap, &req.tool_slug)?;
            (action.action_name.clone(), action.dcc.clone())
        };
        reject_conflicting_explicit_scope(req.meta.as_ref(), &action_dcc)?;
        self.invoke_resolved(req, &action_name, &action_dcc).await
    }

    /// Dispatch a REST call according to its declared execution contract.
    ///
    /// Existing embedders that do not implement [`ToolInvoker::invoke_async`]
    /// retain synchronous behavior. Runtimes with a job-aware invoker return
    /// a pending envelope immediately for explicitly asynchronous or
    /// explicitly opted-in tools, matching MCP dispatch semantics. Timeout
    /// hints alone never change a synchronous tool's execution contract.
    pub async fn dispatch_call(
        &self,
        req: &CallRequest,
    ) -> Result<CallDispatchOutcome, ServiceError> {
        let (action_name, action_dcc, dispatch_async) = {
            let snap = self.snapshot_for_call();
            let action = Self::resolve_callable_action(&snap, &req.tool_slug)?;
            (
                action.action_name.clone(),
                action.dcc.clone(),
                should_dispatch_async(req.meta.as_ref(), action),
            )
        };
        reject_conflicting_explicit_scope(req.meta.as_ref(), &action_dcc)?;
        let dispatch_meta = with_dispatch_scope(
            req.meta.clone(),
            Some(&action_dcc),
            self.host_dcc_type.as_deref(),
        );
        if dispatch_async
            && let Some(pending) = self.invoker.invoke_async(
                &req.tool_slug,
                &action_name,
                req.params.clone(),
                dispatch_meta,
            )?
        {
            return Ok(CallDispatchOutcome::Pending(CallOutcome {
                slug: req.tool_slug.clone(),
                output: serde_json::to_value(pending).unwrap_or_else(|_| serde_json::json!({})),
                validation_skipped: false,
            }));
        }
        self.invoke_resolved(req, &action_name, &action_dcc)
            .await
            .map(CallDispatchOutcome::Completed)
    }

    async fn invoke_resolved(
        &self,
        req: &CallRequest,
        action_name: &str,
        action_dcc: &str,
    ) -> Result<CallOutcome, ServiceError> {
        // Dispatcher registers under the action name, not the slug. Scope the
        // call to the catalog entry the slug selected so the dispatcher picks
        // the same host's handler instead of a same-name tool owned by the
        // configured host (which would still be reported as the called slug).
        let dispatch_meta = with_dispatch_scope(
            req.meta.clone(),
            Some(action_dcc),
            self.host_dcc_type.as_deref(),
        );
        let mut outcome = self
            .invoker
            .invoke(action_name, req.params.clone(), dispatch_meta)
            .await?;
        // Normalise the outcome to report the slug the caller used.
        outcome.slug = req.tool_slug.clone();
        Ok(outcome)
    }

    fn resolve_callable_action<'a>(
        snap: &'a CatalogSnapshot,
        slug: &ToolSlug,
    ) -> Result<&'a CatalogAction, ServiceError> {
        let idx = snap.resolve_slug_index(slug)?;
        let action = &snap.actions[idx];
        if !action.loaded {
            return Err(ServiceError::new(
                ServiceErrorKind::SkillNotLoaded,
                format!(
                    "skill '{skill}' owning action '{action}' is not loaded",
                    skill = action.skill_name,
                    action = action.action_name,
                ),
            )
            .with_hint("call load_skill first"));
        }
        Ok(action)
    }

    /// Invoke a backend action by bare `backend_tool` name with a DCC-bucket guard.
    ///
    /// Intended for `POST /v1/dcc/{dcc_type}/call` on a single-tenant HTTP server so
    /// non-MCP clients can skip composing the dotted `tool_slug` token.
    pub async fn call_backend_tool_for_dcc(
        &self,
        dcc_type: &str,
        backend_tool: &str,
        params: Value,
    ) -> Result<CallOutcome, ServiceError> {
        let (action_name, expected_slug) = {
            let snap = self.snapshot_for_call();
            let slug = ToolSlug(backend_tool.to_string());
            let idx = snap.resolve_slug_index(&slug)?;
            let action = &snap.actions[idx];
            if !action.dcc.eq_ignore_ascii_case(dcc_type) {
                return Err(ServiceError::new(
                    ServiceErrorKind::BadRequest,
                    format!(
                        "backend tool '{}' is registered under dcc '{}', not '{}'",
                        backend_tool, action.dcc, dcc_type
                    ),
                ));
            }
            if !action.loaded {
                return Err(ServiceError::new(
                    ServiceErrorKind::SkillNotLoaded,
                    format!(
                        "skill '{}' owning action '{}' is not loaded",
                        action.skill_name, action.action_name,
                    ),
                )
                .with_hint("call load_skill first"));
            }
            (action.action_name.clone(), snap.entries[idx].slug.clone())
        };
        // The path DCC is the authoritative scope for this route (the catalog
        // entry was already checked against it). Prefer it over the configured
        // host so a host-scoped replacement is selected.
        let dispatch_meta = with_dispatch_scope(None, None, Some(dcc_type));
        let mut outcome = self
            .invoker
            .invoke(&action_name, params, dispatch_meta)
            .await?;
        outcome.slug = expected_slug;
        Ok(outcome)
    }

    /// Flat list view, always sorted deterministically.
    pub fn list_skills(&self, loaded_only: bool) -> Vec<SkillListEntry> {
        let snap = self.snapshot();
        snap.entries
            .iter()
            .filter(|e| !loaded_only || e.loaded)
            .cloned()
            .collect()
    }
}

/// Build the `dcc.next_tools` describe-time hint value (issue #1408).
fn next_tools_meta_value(next_tools: &NextTools) -> Option<Value> {
    if next_tools.on_success.is_empty() && next_tools.on_failure.is_empty() {
        return None;
    }
    let mut map = serde_json::Map::new();
    if !next_tools.on_success.is_empty() {
        map.insert(
            "on_success".to_string(),
            serde_json::json!(next_tools.on_success),
        );
    }
    if !next_tools.on_failure.is_empty() {
        map.insert(
            "on_failure".to_string(),
            serde_json::json!(next_tools.on_failure),
        );
    }
    Some(Value::Object(map))
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "catalog_cache_tests.rs"]
mod cache_tests;
