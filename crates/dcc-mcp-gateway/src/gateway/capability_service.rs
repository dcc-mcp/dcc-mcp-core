//! Shared dynamic-capability service used by both the REST API
//! (#654) and the MCP wrapper tools (#655).
//!
//! Keeping REST and MCP on top of a single service guarantees parity
//! without duplication — the only difference between a
//! `POST /v1/call` and a hidden compatibility MCP invocation is the transport
//! adapter. That is the same invariant the tracking issue #657 calls
//! out as the "success criterion":
//!
//! > REST and MCP wrapper paths share the same routing/call
//! > implementation.
//!
//! The service is deliberately **async-free** for search/describe —
//! those operations never need to await because the capability index
//! is an in-process `parking_lot::RwLock`. The call path does await
//! on the backend HTTP forward but otherwise is a thin wrapper around
//! [`super::backend_client::forward_tools_call`].

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

use dcc_mcp_gateway_core::naming::SKILL_TOOL_SEP;
use dcc_mcp_gateway_core::policy::{GatewayPolicy, GatewayPolicyDenial, GatewayPolicyOperation};
use dcc_mcp_jsonrpc::McpTool;
use dcc_mcp_transport::discovery::{
    file_registry::FileRegistry,
    types::{ServiceEntry, instance_status_from_entry},
};

use crate::gateway::admin::trace::TraceContext;
use crate::gateway::http_registration::{
    HttpInstanceDeregisterRequest, HttpInstanceRegistry, entry_discovery_mcp_url, entry_mcp_url,
    entry_uses_sidecar_dispatch,
};

use super::admin::trace::AgentContext;
use super::backend_client::{
    BackendJsonRpcCallRequest, ForwardToolsCallRequest, call_backend_with_observability,
    forward_tools_call, try_describe_tool,
};
use super::capability::{
    CapabilityIndex, CapabilityRecord, IndexSnapshot, RANKER_VERSION, SearchHit, SearchMode,
    SearchQuery, backend_job_status_tool, is_backend_job_tool, parse_slug, search,
};
#[allow(unused_imports)]
pub(crate) use super::capability_refresh::is_public_ip;
pub(crate) use super::capability_refresh::{
    ensure_safe_backend_target, refresh_live_backend_locked, safe_discovery_target,
};
pub use super::capability_refresh::{
    refresh_all_live_backends, refresh_all_live_backends_now, refresh_for_describe,
    refresh_for_slug, refresh_live_backend_now, refresh_search_backends,
};
use super::request_meta::meta_with_agent_context;
use super::state::{GatewayState, RegistrySnapshotCache, ResolveInstanceError};
use dcc_mcp_gateway_core::capability_naming::instance_short;

const PROFILING_TARGET: &str = "dcc_mcp::profiling";

/// Metadata attached to one gateway search response for follow-up correlation.
#[derive(Debug, Clone)]
pub struct SearchResponseContext {
    pub search_id: String,
    pub ranker_version: &'static str,
    pub index_generation: String,
}

impl SearchResponseContext {
    #[must_use]
    pub fn new(search_id: String, index_generation: String) -> Self {
        Self {
            search_id,
            ranker_version: RANKER_VERSION,
            index_generation,
        }
    }
}

/// Shape of a structured error emitted by the call / describe paths.
///
/// Lives on the wire as JSON so REST and MCP callers see identical
/// error payloads — the `kind` discriminator lets agents dispatch on
/// failure class without parsing the free-form `message`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceError {
    /// Short kebab-case discriminator (`unknown-slug`,
    /// `instance-offline`, `ambiguous`, `backend-error`).
    pub kind: String,
    /// Human-readable message. Safe to display to end users.
    pub message: String,
    /// Candidate capabilities a caller may have meant: the disambiguation
    /// rows for `ambiguous` errors, and the skill-qualified / bare aliases
    /// of the requested tool for `unknown-slug` errors.
    /// Empty when no suggestion is available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CapabilityRecord>,
    /// Why a prior instance is no longer routable (`deregistered`,
    /// `heartbeat-timeout`, `never-registered`) — issue #996.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_status: Option<String>,
    /// Last known instance UUID when `kind = instance-offline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_instance_id: Option<String>,
    /// Whether retrying the same route can recover without a new instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    /// Machine-readable next step for agents and CLI callers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_next_action: Option<String>,
    /// Backend identity + readiness/dispatcher diagnostics (#1076).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Box<Value>>,
    /// Gateway policy denial details when `kind = "policy-denied"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<GatewayPolicyDenial>,
}

impl ServiceError {
    /// Convenience constructor used by the handlers.
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            candidates: Vec::new(),
            previous_status: None,
            previous_instance_id: None,
            retryable: None,
            recommended_next_action: None,
            backend: None,
            policy: None,
        }
    }

    /// Attach backend routing/diagnostics context (#1076).
    pub fn with_backend(mut self, backend: Value) -> Self {
        self.backend = Some(Box::new(backend));
        self
    }

    /// Attach gateway policy denial context.
    pub fn with_policy_denial(mut self, denial: GatewayPolicyDenial) -> Self {
        self.policy = Some(denial);
        self
    }

    /// Attach disambiguation candidates (for `kind = "ambiguous"`).
    pub fn with_candidates(mut self, candidates: Vec<CapabilityRecord>) -> Self {
        self.candidates = candidates;
        self
    }

    /// Attach instance lifecycle provenance (issue #996).
    pub fn with_instance_provenance(
        mut self,
        previous_status: impl Into<String>,
        previous_instance_id: Option<Uuid>,
    ) -> Self {
        self.previous_status = Some(previous_status.into());
        self.previous_instance_id = previous_instance_id.map(|id| id.to_string());
        self
    }

    /// Attach stable retry guidance to a lifecycle error.
    pub fn with_actionability(
        mut self,
        retryable: bool,
        recommended_next_action: impl Into<String>,
    ) -> Self {
        self.retryable = Some(retryable);
        self.recommended_next_action = Some(recommended_next_action.into());
        self
    }
}

/// Run a capability search against one coherent index snapshot.
/// Pure and synchronous.
pub fn search_service(index: &CapabilityIndex, query: &SearchQuery) -> Vec<SearchHit> {
    let snap = tracing::trace_span!(
        target: PROFILING_TARGET,
        "capability.discovery.snapshot"
    )
    .in_scope(|| index.snapshot());
    search_snapshot(&snap, query)
}

/// Search and materialise transport-neutral JSON rows. Unloaded
/// capability hits include a machine-executable `next_step` that both
/// MCP wrappers and REST clients can call directly.
pub fn search_service_rows(index: &CapabilityIndex, query: &SearchQuery) -> Vec<Value> {
    search_service(index, query)
        .into_iter()
        .map(search_hit_to_value)
        .collect()
}

/// Search and materialise rows after applying gateway policy surface filters.
///
/// Policy allowlists hide disallowed capabilities from search. Read-only mode
/// is intentionally not a search filter: agents may still discover actions,
/// but execution of non-read-only records is denied by `call_service`.
pub fn search_service_rows_for_policy(
    index: &CapabilityIndex,
    query: &SearchQuery,
    policy: &GatewayPolicy,
) -> Vec<Value> {
    search_service_hits_for_policy(index, query, policy)
        .into_iter()
        .map(search_hit_to_value)
        .collect()
}

pub fn search_hit_to_value(hit: SearchHit) -> Value {
    search_hit_to_value_with_context(hit, None)
}

pub fn search_service_hits_for_policy(
    index: &CapabilityIndex,
    query: &SearchQuery,
    policy: &GatewayPolicy,
) -> Vec<SearchHit> {
    let snapshot = tracing::trace_span!(
        target: PROFILING_TARGET,
        "capability.discovery.snapshot"
    )
    .in_scope(|| index.snapshot());
    search_snapshot_hits_for_policy(&snapshot, query, policy)
}

/// Search one generation-coherent snapshot after applying gateway policy.
///
/// REST and MCP share this helper so their cache generation and profiling
/// boundaries remain identical.
pub fn search_service_hits_for_policy_with_generation(
    index: &CapabilityIndex,
    query: &SearchQuery,
    policy: &GatewayPolicy,
) -> (Vec<SearchHit>, String) {
    let (snapshot, generation) = tracing::trace_span!(
        target: PROFILING_TARGET,
        "capability.discovery.snapshot"
    )
    .in_scope(|| index.snapshot_with_generation());
    let hits = search_snapshot_hits_for_policy(&snapshot, query, policy);
    (hits, generation)
}

/// Search one immutable index snapshot after applying gateway policy filters.
///
/// Callers that also publish an index generation should use
/// [`search_service_hits_for_policy_with_generation`] so cached hits and
/// response metadata describe the same coherent view.
pub fn search_snapshot_hits_for_policy(
    snapshot: &IndexSnapshot,
    query: &SearchQuery,
    policy: &GatewayPolicy,
) -> Vec<SearchHit> {
    search_snapshot(snapshot, query)
        .into_iter()
        .filter(|hit| {
            policy
                .enforce_record(GatewayPolicyOperation::Search, &hit.record)
                .is_ok()
        })
        .collect()
}

fn search_snapshot(snapshot: &IndexSnapshot, query: &SearchQuery) -> Vec<SearchHit> {
    tracing::trace_span!(
        target: PROFILING_TARGET,
        "capability.discovery.search",
        records = snapshot.records.len(),
    )
    .in_scope(|| search(snapshot, query))
}

pub fn search_service_rows_for_policy_with_context(
    index: &CapabilityIndex,
    query: &SearchQuery,
    policy: &GatewayPolicy,
    context: &SearchResponseContext,
) -> Vec<Value> {
    search_service_hits_for_policy(index, query, policy)
        .into_iter()
        .map(|hit| search_hit_to_value_with_context(hit, Some(context)))
        .collect()
}

pub fn search_hit_to_value_with_context(
    hit: SearchHit,
    context: Option<&SearchResponseContext>,
) -> Value {
    let mut value = serde_json::to_value(&hit).unwrap_or(Value::Null);

    // Always expose the callable flag.
    let callable = hit.record.is_callable();
    value["callable"] = json!(callable);

    if !hit.record.loaded {
        value["load_state"] = json!("unloaded");
        if let Some(skill_name) = &hit.record.skill_name {
            let mut arguments = json!({
                "skill_name": skill_name,
                "dcc": &hit.record.dcc_type,
                "dcc_type": &hit.record.dcc_type,
                "instance_id": hit.record.instance_id.to_string(),
                "target_tool_slug": &hit.record.tool_slug,
            });
            // If the tool belongs to a group that will need activation,
            // hint the tool_group so the agent can activate it after load.
            if let Some(ref tool_group) = hit.record.tool_group {
                arguments["tool_group"] = json!(tool_group);
            }
            attach_search_meta(&mut arguments, context);
            value["next_step"] = json!({
                "action": "load_skill",
                "arguments": arguments.clone(),
                "mcp": {
                    "tool": "load_skill",
                    "arguments": arguments.clone(),
                    "_meta": search_meta(context),
                },
                "rest": {
                    "method": "POST",
                    "path": "/v1/load_skill",
                    "body": arguments,
                },
            });
        }
    } else if hit.record.loaded {
        value["load_state"] = json!("loaded");
        if hit.record.discovery_only {
            value["discovery_only"] = json!(true);
            value["next_step"] = describe_next_step(&hit.record.tool_slug, context);
        } else if let Some(group_name) = hit.record.disabled_by_group() {
            // Tool is loaded but its progressive group is inactive.
            value["disabled_by_group"] = json!(group_name);
            // Reuse the public load_skill contract to activate the group so
            // the same next step works through both gateway MCP and REST.
            if let Some(skill_name) = &hit.record.skill_name {
                let mut arguments = json!({
                    "skill_name": skill_name,
                    "dcc": &hit.record.dcc_type,
                    "dcc_type": &hit.record.dcc_type,
                    "tool_group": group_name,
                    "group_action": "activate",
                    "instance_id": hit.record.instance_id.to_string(),
                    "target_tool_slug": &hit.record.tool_slug,
                });
                attach_search_meta(&mut arguments, context);
                value["next_step"] = json!({
                    "action": "load_skill",
                    "arguments": arguments.clone(),
                    "mcp": {
                        "tool": "load_skill",
                        "arguments": arguments.clone(),
                        "_meta": search_meta(context),
                    },
                    "rest": {
                        "method": "POST",
                        "path": "/v1/load_skill",
                        "body": arguments,
                    },
                });
            }
        } else if hit.record.has_schema || !capability_has_safety_hints(&hit.record) {
            value["next_step"] = describe_next_step(&hit.record.tool_slug, context);
        } else {
            value["next_step"] = call_next_step(&hit.record.tool_slug, context);
        }
    }
    value
}

pub(crate) fn capability_has_safety_hints(record: &CapabilityRecord) -> bool {
    record.annotations.as_ref().is_some_and(|annotations| {
        annotations.read_only_hint.is_some()
            && annotations.destructive_hint.is_some()
            && annotations.idempotent_hint.is_some()
            && annotations.open_world_hint.is_some()
    })
}

pub fn describe_next_step(slug: &str, context: Option<&SearchResponseContext>) -> Value {
    let mut arguments = json!({
        "tool_slug": slug,
    });
    attach_search_meta(&mut arguments, context);
    json!({
        "action": "describe",
        "arguments": arguments.clone(),
        "mcp": {
            "tool": "describe",
            "arguments": arguments.clone(),
            "_meta": search_meta(context),
        },
        "rest": {
            "method": "POST",
            "path": "/v1/describe",
            "body": arguments,
        },
    })
}

pub fn call_next_step(slug: &str, context: Option<&SearchResponseContext>) -> Value {
    let mut arguments = json!({
        "tool_slug": slug,
        "arguments": {},
    });
    attach_search_meta(&mut arguments, context);
    json!({
        "action": "call",
        "arguments": arguments.clone(),
        "mcp": {
            "tool": "call",
            "arguments": arguments.clone(),
            "_meta": search_meta(context),
        },
        "rest": {
            "method": "POST",
            "path": "/v1/call",
            "body": arguments,
        },
    })
}

fn attach_search_meta(arguments: &mut Value, context: Option<&SearchResponseContext>) {
    let Some(meta) = search_meta(context) else {
        return;
    };
    if let Some(obj) = arguments.as_object_mut() {
        obj.insert("meta".to_string(), meta);
    }
}

fn search_meta(context: Option<&SearchResponseContext>) -> Option<Value> {
    context.map(|ctx| {
        json!({
            "search_id": ctx.search_id,
            "ranker_version": ctx.ranker_version,
            "index_generation": ctx.index_generation,
        })
    })
}

/// Compute a stable, compact fingerprint for the current capability index.
///
/// The value is intentionally opaque. Clients can compare it for equality to
/// detect that a cached `tool_slug` came from an older search view.
pub fn index_generation(index: &CapabilityIndex) -> String {
    index.generation()
}

/// Resolve `slug` to its record. Returns a structured error when the
/// slug is malformed, unknown, or matches more than one row (the
/// ambiguous case can happen if callers pass a record that has since
/// been evicted but an older one with the same backend tool remains).
///
/// `policy` gates the advisory data attached to a miss. Resolution itself is
/// not a policy decision — the `Describe` / `Call` operations remain
/// enforced at their own call sites — but the `unknown-slug` and `ambiguous`
/// errors serialize candidate records into their response bodies, and those
/// bodies are readable without ever dispatching the capability. Candidates a
/// `Describe` would refuse must therefore not be named in one.
pub fn describe_service(
    index: &CapabilityIndex,
    slug: &str,
    policy: &GatewayPolicy,
) -> Result<CapabilityRecord, ServiceError> {
    let Some((dcc, instance_hint, tool)) = parse_slug(slug) else {
        return Err(ServiceError::new(
            "unknown-slug",
            format!("slug {slug:?} is not in the <dcc>.<instance-id-prefix>.<tool> form"),
        ));
    };
    let snap = index.snapshot_arc();
    let matched_uuids = snap.resolve_instances(dcc, instance_hint);

    if !matched_uuids.is_empty() {
        let mut matches: Vec<&CapabilityRecord> = Vec::new();
        for &uuid in &matched_uuids {
            matches.extend(
                snap.records_for_instance_callable(uuid, tool)
                    .filter(|r| r.dcc_type.eq_ignore_ascii_case(dcc)),
            );
        }
        if matched_uuids.len() > 1 && matches.len() > 1 {
            matches.sort_by(|a, b| a.tool_slug.cmp(&b.tool_slug));
        }
        if !matches.is_empty() {
            return match matches.as_slice() {
                [one] => Ok((*one).clone()),
                many => Err(ambiguous_error(many, slug, policy)),
            };
        }

        let tool_lower = tool.to_ascii_lowercase();
        let mut alias_matches: Vec<&CapabilityRecord> = Vec::new();
        for &uuid in &matched_uuids {
            alias_matches.extend(
                snap.records_for_instance(uuid)
                    .filter(|r| r.dcc_type.eq_ignore_ascii_case(dcc))
                    .filter(|r| is_skill_alias(&r.callable_id, &tool_lower)),
            );
        }
        if matched_uuids.len() > 1 && alias_matches.len() > 1 {
            alias_matches.sort_by(|a, b| a.tool_slug.cmp(&b.tool_slug));
        }
        match alias_matches.as_slice() {
            [] => {}
            [one] => {
                if one.is_callable() {
                    return Ok((*one).clone());
                }
            }
            many => return Err(ambiguous_error(many, slug, policy)),
        }

        let mut candidates: Vec<CapabilityRecord> = alias_matches
            .iter()
            .filter(|r| policy_allows_candidate(policy, r))
            .map(|r| (*r).clone())
            .collect();
        candidates.truncate(MAX_ALIAS_CANDIDATES);
        let recommended_next_action =
            recommended_action_for_unknown_slug(&candidates, dcc, instance_hint);
        return Err(ServiceError::new(
            "unknown-slug",
            format!(
                "no capability registered with slug {slug:?} on {dcc} instance {instance_hint}"
            ),
        )
        .with_candidates(candidates)
        .with_actionability(false, recommended_next_action));
    }

    if let Some(previous) = index.instance_tombstone(dcc, instance_hint) {
        return Err(tombstone_offline_error(slug, &previous));
    }
    Err(ServiceError::new(
        "instance-offline",
        format!("no capability registered with slug {slug:?}"),
    )
    .with_instance_provenance("never-registered", parse_instance_uuid(instance_hint))
    .with_actionability(false, "Run search and use a returned tool slug."))
}

fn tombstone_offline_error(
    slug: &str,
    previous: &dcc_mcp_gateway_core::capability::InstanceTombstone,
) -> ServiceError {
    ServiceError::new(
        "instance-offline",
        format!(
            "instance {} ({}) referenced by slug {slug:?} is now {}",
            previous.instance_id, previous.dcc_type, previous.previous_status,
        ),
    )
    .with_instance_provenance(previous.previous_status.clone(), Some(previous.instance_id))
    .with_actionability(
        false,
        "Refresh instances and search for a replacement; do not replay a non-idempotent call.",
    )
}

fn unroutable_instance_error(
    gs: &GatewayState,
    record: &CapabilityRecord,
    known_entry: Option<&ServiceEntry>,
) -> ServiceError {
    if let Some(entry) = known_entry {
        let status = instance_status_from_entry(entry, entry.is_stale(gs.stale_timeout));
        return ServiceError::new(
            "instance-offline",
            format!(
                "instance {} ({}) is {}; {}",
                record.instance_id, record.dcc_type, status.status, status.recommended_next_action,
            ),
        )
        .with_instance_provenance(status.status.to_string(), Some(record.instance_id))
        .with_actionability(status.retryable, status.recommended_next_action);
    }

    let previous_status = gs
        .capability_index
        .instance_tombstone(&record.dcc_type, &record.instance_id.to_string())
        .map(|row| row.previous_status)
        .unwrap_or_else(|| "exited".to_string());
    ServiceError::new(
        "instance-offline",
        format!(
            "instance {} ({}) has exited or deregistered",
            record.instance_id, record.dcc_type,
        ),
    )
    .with_instance_provenance(previous_status, Some(record.instance_id))
    .with_actionability(
        false,
        "Refresh instances and search for a replacement; do not replay a non-idempotent call.",
    )
}

/// Resolve `slug` against the capability index, reclassifying a zero-tool live
/// instance from `instance-offline` (`never-registered` or shadowed by an exited
/// tombstone sharing the same prefix) to `unknown-slug` (`R1-Low-1`).
async fn resolve_record_for_slug(
    gs: &GatewayState,
    slug: &str,
) -> Result<CapabilityRecord, ServiceError> {
    match describe_service(&gs.capability_index, slug, &gs.policy) {
        Ok(record) => Ok(record),
        Err(err) if err.kind == "instance-offline" => {
            if let Some((dcc, instance_hint, _)) = parse_slug(slug)
                && matches!(
                    gs.resolve_instance_async(Some(instance_hint), Some(dcc))
                        .await,
                    Ok(_) | Err(ResolveInstanceError::MultipleMatches { .. })
                )
            {
                return Err(ServiceError::new(
                    "unknown-slug",
                    format!(
                        "no capability registered with slug {slug:?} on live {dcc} instance {instance_hint}"
                    ),
                )
                .with_actionability(
                    false,
                    "Run search and use a returned tool slug for this instance.",
                ));
            }
            Err(err)
        }
        Err(err) => Err(err),
    }
}

/// Resolve `slug` and return the exact backend tool definition for that
/// capability. This is the schema-bearing describe path shared by REST and MCP.
///
/// Uses `POST /v1/describe` on the backend to fetch the **full** `input_schema`
/// (including `properties`), rather than the schema-free `/v1/search` response.
/// This fixes issue #992 where schemas were stripped.
pub async fn describe_tool_full(
    gs: &GatewayState,
    slug: &str,
) -> Result<(CapabilityRecord, McpTool), ServiceError> {
    let record = resolve_record_for_slug(gs, slug).await?;
    enforce_record_policy(&gs.policy, GatewayPolicyOperation::Describe, &record)?;
    if record.origin.is_some() {
        return describe_upstream_record(gs, &record).await;
    }
    let Some(entry) = gs.resolve_live_instance_async(record.instance_id).await else {
        let known = gs.resolve_known_instance_async(record.instance_id).await;
        return Err(unroutable_instance_error(gs, &record, known.as_ref()));
    };
    ensure_safe_backend_target(&entry)?;
    if is_backend_job_tool(&record.backend_tool) {
        return Ok((record, backend_job_status_tool()));
    }
    let url = entry_discovery_mcp_url(&entry);
    if url.is_empty() {
        return Err(ServiceError::new(
            "no-discovery-endpoint",
            format!(
                "instance {} ({}) does not expose a discovery endpoint",
                record.instance_id, record.dcc_type,
            ),
        )
        .with_instance_provenance("no-discovery", Some(record.instance_id)));
    }

    // Use /v1/describe to get the full input_schema (issue #992).
    // The backend's resolve_slug accepts bare action names as well as
    // full <dcc>.<skill>.<action> slugs, so we can pass callable_id directly.
    let tool = try_describe_tool(
        &gs.http_client,
        &gs.resilience,
        &url,
        &record.callable_id,
        gs.backend_timeout,
    )
    .await
    .map_err(|e| {
        ServiceError::new(
            "schema-unavailable",
            format!("backend /v1/describe failed: {e}"),
        )
    })?;
    Ok((record, tool))
}

/// Describe a capability federated from an external MCP upstream.
///
/// The schema comes from the upstream's own `tools/list` entry, so vendor-only
/// fields (`outputSchema`, `_meta` with MCP Apps hints, annotations) survive
/// unchanged instead of being re-derived locally.
async fn describe_upstream_record(
    gs: &GatewayState,
    record: &CapabilityRecord,
) -> Result<(CapabilityRecord, McpTool), ServiceError> {
    let origin = record
        .origin
        .as_ref()
        .expect("caller checked origin is present");
    let entry = gs
        .upstreams
        .owner_of_gateway_tool(&record.backend_tool)
        .ok_or_else(|| {
            ServiceError::new(
                "upstream-not-found",
                format!(
                    "upstream {:?} owning {} is no longer configured",
                    origin.upstream, record.backend_tool
                ),
            )
            .with_actionability(
                false,
                "Run search again; the upstream was removed or renamed.",
            )
        })?;
    let snapshot = gs
        .upstreams
        .snapshot(&entry, origin.linked_instance_id)
        .await
        .map_err(upstream_service_error)?;
    let tool = super::upstream::describe_upstream_tool(&snapshot, &record.backend_tool)
        .ok_or_else(|| {
            ServiceError::new(
                "upstream-unknown-tool",
                format!(
                    "upstream {:?} no longer advertises {}",
                    entry.name, record.backend_tool
                ),
            )
            .with_actionability(true, "Refresh the upstream and search again.")
        })?;
    Ok((record.clone(), tool))
}

/// Translate an upstream registry error into the shared service envelope.
fn upstream_service_error(err: super::upstream::UpstreamError) -> ServiceError {
    let kind = err.kind();
    let actionability = match kind {
        "upstream-auth-expired" => (
            true,
            "Reopen the application's MCP preferences page, copy the client configuration JSON \
             again, and re-import it with the same upstream name.",
        ),
        "upstream-unavailable" => (
            true,
            "Enable the host application's MCP bridge (or start the application) and retry; \
             other gateway capabilities are unaffected.",
        ),
        _ => (
            true,
            "Run the upstream test endpoint to diagnose the connection.",
        ),
    };
    ServiceError::new(kind, err.message()).with_actionability(actionability.0, actionability.1)
}

/// Call a capability federated from an external MCP upstream.
///
/// Upstream tool errors (including user-consent failures) are returned as the
/// service result with `isError: true`, preserving the original payload so
/// agents can act on the vendor's own error text.
async fn call_upstream_record(
    gs: &GatewayState,
    record: &CapabilityRecord,
    arguments: Value,
    meta: Option<Value>,
) -> Result<Value, ServiceError> {
    let origin = record
        .origin
        .as_ref()
        .expect("caller checked origin is present");
    let entry = gs
        .upstreams
        .owner_of_gateway_tool(&record.backend_tool)
        .ok_or_else(|| {
            ServiceError::new(
                "upstream-not-found",
                format!("upstream {:?} is no longer configured", origin.upstream),
            )
            .with_actionability(false, "Run search again.")
        })?;
    let linked_entry = match origin.linked_instance_id {
        Some(instance_id) => gs.resolve_known_instance_async(instance_id).await,
        None => None,
    };
    match gs
        .upstreams
        .call_tool(
            &entry,
            origin.linked_instance_id,
            &record.backend_tool,
            arguments,
            meta,
        )
        .await
    {
        Ok(mut result) => {
            // Same attribution contract as adapter calls so `_meta.dcc`
            // always identifies the owning DCC/instance, even when the
            // vendor result already carries its own `_meta`.
            if let Some(linked_entry) = linked_entry.as_ref() {
                inject_call_instance_meta(&mut result, linked_entry);
            }
            inject_upstream_origin_meta(&mut result, origin);
            Ok(result)
        }
        Err(super::upstream::UpstreamError::Probe(
            super::upstream::UpstreamCallError::ToolError { result },
        )) => {
            let mut result = result;
            if let Some(linked_entry) = linked_entry.as_ref() {
                inject_call_instance_meta(&mut result, linked_entry);
            }
            inject_upstream_origin_meta(&mut result, origin);
            Ok(result)
        }
        Err(err) => Err(upstream_service_error(err)),
    }
}

/// Attribution block for upstream calls that have no live linked instance.
fn inject_upstream_origin_meta(
    result: &mut Value,
    origin: &dcc_mcp_gateway_core::capability::CapabilityOrigin,
) {
    let Some(obj) = result.as_object_mut() else {
        return;
    };
    let meta = obj.entry("_meta".to_string()).or_insert_with(|| json!({}));
    if !meta.is_object() {
        *meta = json!({});
    }
    let meta_obj = meta.as_object_mut().expect("_meta just normalised");
    meta_obj.insert(
        "upstream".to_string(),
        json!({
            "name": origin.upstream,
            "native": origin.native,
            "linked_instance_id": origin.linked_instance_id.map(|id| id.to_string()),
        }),
    );
}

/// Call a backend action by slug. Returns the raw backend
/// `tools/call` envelope on success so REST and MCP wrappers can
/// forward it verbatim.
pub(crate) fn tool_result_reports_failure(result: &Value) -> bool {
    tool_result_reports_failure_inner(result, 0)
}

fn tool_result_reports_failure_inner(result: &Value, depth: u8) -> bool {
    if depth > 4 {
        return false;
    }
    if result.get("isError").and_then(Value::as_bool) == Some(true)
        || result.get("success").and_then(Value::as_bool) == Some(false)
        || result.get("ok").and_then(Value::as_bool) == Some(false)
    {
        return true;
    }
    if [
        "result",
        "output",
        "structuredContent",
        "structured_content",
        "results",
    ]
    .iter()
    .filter_map(|key| result.get(*key))
    .any(|nested| tool_result_reports_failure_inner(nested, depth + 1))
    {
        return true;
    }
    match result {
        Value::Array(items) => items
            .iter()
            .any(|item| tool_result_reports_failure_inner(item, depth + 1)),
        Value::Object(_) => result
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .filter_map(|text| serde_json::from_str::<Value>(text).ok())
            .any(|payload| tool_result_reports_failure_inner(&payload, depth + 1)),
        _ => false,
    }
}

pub async fn call_service(
    gs: &GatewayState,
    slug: &str,
    arguments: Value,
    meta: Option<Value>,
    trace_context: Option<&TraceContext>,
    agent_context: Option<&AgentContext>,
) -> Result<Value, ServiceError> {
    let record = resolve_record_for_slug(gs, slug).await?;
    enforce_record_policy(&gs.policy, GatewayPolicyOperation::Call, &record)?;
    if record.origin.is_some() {
        return call_upstream_record(gs, &record, arguments, meta).await;
    }
    // Discovery-only tools (e.g. dcc_capability_manifest) must not be
    // dispatched via sidecar tools/call — they are served by the discovery
    // MCP endpoint. Return a clear error so callers get actionable guidance
    // instead of a cryptic backend failure (PIP-2420).
    if record.discovery_only {
        return Err(ServiceError::new(
            "discovery-only-tool",
            format!(
                "tool '{}' is a discovery-only meta-tool and cannot be called directly; \
                 use describe_tool to inspect its schema or query the discovery MCP endpoint",
                record.callable_id,
            ),
        )
        .with_instance_provenance("discovery_only", Some(record.instance_id)));
    }
    // Resolve the backend endpoint using the live registry — the
    // capability record's `instance_id` is authoritative even if the
    // backend's port changed since indexing, because we always
    // look it up fresh here.
    let Some(entry) = gs.resolve_live_instance_async(record.instance_id).await else {
        let known = gs.resolve_known_instance_async(record.instance_id).await;
        return Err(unroutable_instance_error(gs, &record, known.as_ref()));
    };
    ensure_safe_backend_target(&entry)?;
    super::lease_guard::check_call_owner(&entry, meta.as_ref()).map_err(|error| {
        ServiceError::new(
            error.kind(),
            format!("{error} for instance {}", entry.instance_id),
        )
    })?;
    let use_discovery_dispatch = ui_control_uses_discovery_dispatch(&entry, &record);
    let url = if use_discovery_dispatch {
        entry_discovery_mcp_url(&entry)
    } else {
        entry_mcp_url(&entry)
    };
    let request_id = trace_context
        .map(|context| context.request_id.clone())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let call_result = if is_backend_job_tool(&record.backend_tool)
        || (entry_uses_sidecar_dispatch(&entry) && !use_discovery_dispatch)
    {
        // _meta is intentionally NOT forwarded into sidecar params.
        // The sidecar tools/call contract expects only {name, arguments};
        // injecting _meta at the params level leaks gateway-internal
        // metadata into adapter tool kwargs (PIP-2420).
        let params = json!({
            "name": &record.callable_id,
            "arguments": arguments,
        });
        call_backend_with_observability(
            &gs.http_client,
            &gs.resilience,
            &url,
            BackendJsonRpcCallRequest {
                method: "tools/call",
                params: Some(params),
                request_id: Some(request_id.clone()),
                require_ready: !is_backend_job_tool(&record.backend_tool),
                trace_context,
                traffic_capture: Some(&gs.traffic_capture),
                timeout: gs.backend_timeout,
            },
        )
        .await
    } else {
        forward_tools_call(
            &gs.http_client,
            &gs.resilience,
            &url,
            ForwardToolsCallRequest {
                tool_name: &record.callable_id,
                arguments: Some(arguments),
                meta: meta_with_agent_context(meta, agent_context),
                request_id: Some(request_id),
                trace_context,
                traffic_capture: Some(&gs.traffic_capture),
                timeout: gs.backend_timeout,
            },
        )
        .await
    };

    match call_result {
        Ok(mut result) => {
            inject_call_instance_meta(&mut result, &entry);
            Ok(result)
        }
        Err(e) => {
            let backend_body = super::instance_diagnostics::parse_rest_error_json(&e);
            let kind = backend_failure_kind(&e, backend_body.as_ref());
            gs.instance_diagnostics.record_call_error(
                entry.instance_id,
                kind,
                e.chars().take(512).collect::<String>(),
            );
            let diag = gs.instance_diagnostics.get(&entry.instance_id);
            let backend_attachment = super::instance_diagnostics::backend_error_attachment(
                &entry,
                &gs.gateway_mcp_url(),
                diag.as_ref(),
                backend_body.as_ref(),
            );
            if kind == "host-died" {
                record_host_died(gs, &entry, &record, &e);
                evict_host_died_instance(
                    &gs.capability_index,
                    &gs.registry,
                    &gs.registry_cache,
                    &gs.http_instance_registry,
                    &entry,
                )
                .await;
            }
            Err(ServiceError::new(
                kind,
                format!("backend call failed during {}: {e}", record.callable_id),
            )
            .with_backend(backend_attachment))
        }
    }
}

fn ui_control_uses_discovery_dispatch(entry: &ServiceEntry, record: &CapabilityRecord) -> bool {
    entry_uses_sidecar_dispatch(entry)
        && record.callable_id.starts_with("ui_control__")
        && !entry_discovery_mcp_url(entry).is_empty()
}

/// Shared helper for both MCP and REST search paths.
///
/// `mode=hybrid` is reserved but has no production semantic backend, so it
/// downgrades to `mode=fuzzy` and builds an honest diagnostic
/// `semantic` object for the response. Returns the (possibly downgraded)
/// query and the `semantic` JSON field the caller should merge into its
/// response payload.
pub fn apply_search_mode_downgrade(
    mut query: SearchQuery,
    _semantic_search_enabled: bool,
) -> (SearchQuery, Value) {
    let hybrid_downgraded = query.mode == SearchMode::Hybrid;
    if hybrid_downgraded {
        query.mode = SearchMode::Fuzzy;
    }
    let semantic = json!({
        "active": false,
        "note": if hybrid_downgraded {
            "mode=hybrid has no production semantic backend; fell back to mode=fuzzy"
        } else {
            "Python semantic indexes are optional application utilities, not a gateway ranking backend"
        }
    });
    (query, semantic)
}

/// Helper — materialise a `SearchQuery` from the REST / MCP JSON
/// payload shape (`{query, dcc_type, instance_id, tags, scene_hint,
/// limit}`).
pub fn parse_search_payload(payload: &Value) -> SearchQuery {
    let raw_instance_id = payload
        .get("instance_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let mut sanitized = payload.clone();
    if let Some(obj) = sanitized.as_object_mut() {
        obj.remove("instance_id");
    }
    let mut query: SearchQuery = serde_json::from_value(sanitized).unwrap_or_default();
    if let Some(raw) = raw_instance_id
        && let Ok(uuid) = Uuid::parse_str(&raw)
    {
        query.instance_id = Some(uuid);
    }
    query
}

/// Parse a search request before any backend discovery work and resolve the
/// REST/MCP short instance-id form against the live registry.
pub async fn parse_and_resolve_search_payload(
    gs: &GatewayState,
    payload: &Value,
) -> Result<SearchQuery, ResolveInstanceError> {
    let mut query = parse_search_payload(payload);
    if query.instance_id.is_none()
        && let Some(raw_instance_id) = payload
            .get("instance_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    {
        let entry = gs
            .resolve_instance_async(Some(raw_instance_id), query.dcc_type.as_deref())
            .await?;
        query.instance_id = Some(entry.instance_id);
    }
    Ok(query)
}

/// Convert a [`ServiceError`] into the gateway's existing
/// `to_text_result` envelope shape so MCP wrappers return the same
/// error format as every other gateway meta-tool.
pub fn service_error_to_json(err: &ServiceError) -> Value {
    let mut error = json!({
        "kind": err.kind,
        "message": err.message,
        "candidates": err.candidates,
        "previous_status": err.previous_status,
        "previous_instance_id": err.previous_instance_id,
        "retryable": err.retryable,
        "recommended_next_action": err.recommended_next_action,
    });
    if let Some(backend) = &err.backend {
        error["backend"] = (**backend).clone();
    }
    if let Some(policy) = &err.policy {
        error["policy"] = serde_json::to_value(policy).unwrap_or(Value::Null);
    }
    json!({ "error": error })
}

pub(crate) fn policy_denied_error(denial: GatewayPolicyDenial) -> ServiceError {
    crate::gateway::metrics::record_gateway_governance_event("policy", denial.reason.as_str());
    ServiceError::new("policy-denied", denial.message.clone()).with_policy_denial(denial)
}

fn enforce_record_policy(
    policy: &GatewayPolicy,
    operation: GatewayPolicyOperation,
    record: &CapabilityRecord,
) -> Result<(), ServiceError> {
    policy
        .enforce_record(operation, record)
        .map_err(policy_denied_error)
}

/// `true` when `record` may be named in an error body.
///
/// Error payloads are readable without ever dispatching the capability, so a
/// candidate that the policy would refuse to describe must not appear in one.
/// This reuses the `Describe` verdict rather than widening to `Search`, which
/// keeps the advisory surface at least as strict as the describe path.
fn policy_allows_candidate(policy: &GatewayPolicy, record: &CapabilityRecord) -> bool {
    enforce_record_policy(policy, GatewayPolicyOperation::Describe, record).is_ok()
}

fn inject_call_instance_meta(result: &mut Value, entry: &ServiceEntry) {
    let Some(obj) = result.as_object_mut() else {
        return;
    };

    let meta = obj.entry("_meta".to_string()).or_insert_with(|| json!({}));
    if !meta.is_object() {
        *meta = json!({});
    }
    let meta_obj = meta.as_object_mut().expect("_meta just normalised");
    let dcc = meta_obj
        .entry("dcc".to_string())
        .or_insert_with(|| json!({}));
    if !dcc.is_object() {
        *dcc = json!({});
    }
    let dcc_obj = dcc.as_object_mut().expect("_meta.dcc just normalised");
    dcc_obj.insert("dcc_type".to_string(), json!(entry.dcc_type));
    dcc_obj.insert(
        "instance_id".to_string(),
        json!(entry.instance_id.to_string()),
    );
    dcc_obj.insert(
        "instance_short".to_string(),
        json!(instance_short(&entry.instance_id)),
    );
    dcc_obj.insert("display_id".to_string(), json!(entry.display_id()));
}

fn backend_failure_kind(message: &str, backend_body: Option<&Value>) -> &'static str {
    if let Some(kind) = backend_body
        .and_then(|b| b.get("kind"))
        .and_then(Value::as_str)
    {
        match kind {
            "host-busy" => return "host-busy",
            "host-died" => return "host-died",
            "thread-affinity-violation" => return "thread-affinity-violation",
            _ => {}
        }
    }
    if is_host_busy_backend_error(message) {
        "host-busy"
    } else if is_host_died_backend_error(message) {
        "host-died"
    } else {
        "backend-error"
    }
}

fn is_host_busy_backend_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("host-busy")
        || lower.contains("queue-overloaded")
        || lower.contains("queue overloaded")
}

fn is_host_died_backend_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("host-died") || lower.contains("host_died")
}

fn record_host_died(
    gs: &GatewayState,
    entry: &ServiceEntry,
    record: &CapabilityRecord,
    backend_error: &str,
) {
    let mut reason = format!(
        "call={} display_id={} error={}",
        record.callable_id,
        entry.display_id(),
        backend_error
    );
    const MAX_REASON_CHARS: usize = 512;
    if reason.chars().count() > MAX_REASON_CHARS {
        reason = reason.chars().take(MAX_REASON_CHARS).collect();
        reason.push_str("...");
    }

    crate::gateway::event_log::record_event(
        &gs.event_log,
        #[cfg(feature = "prometheus")]
        &gs.gateway_metrics,
        crate::gateway::event_log::EventKind::HostDied,
        entry.dcc_type.clone(),
        instance_short(&entry.instance_id),
        Some(reason),
    );

    crate::gateway::event_log::notify_updated(&gs.events_tx);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HostDiedEviction {
    capability_records_removed: bool,
    file_registry_row_removed: bool,
    http_registry_row_removed: bool,
}

async fn evict_host_died_instance(
    index: &Arc<CapabilityIndex>,
    registry: &Arc<FileRegistry>,
    registry_cache: &Arc<RegistrySnapshotCache>,
    http_registry: &Arc<parking_lot::RwLock<HttpInstanceRegistry>>,
    entry: &ServiceEntry,
) -> HostDiedEviction {
    let capability_records_removed =
        super::capability::remove_instance_with_status(index, entry.instance_id, "host-died");
    let file_registry_row_removed = {
        match registry.deregister_async(entry.key()).await {
            Ok(removed) => removed.is_some(),
            Err(err) => {
                tracing::warn!(
                    instance_id = %entry.instance_id,
                    dcc = %entry.dcc_type,
                    error = %err,
                    "gateway failed to deregister host-died instance"
                );
                false
            }
        }
    };
    let http_registry_row_removed = http_registry
        .write()
        .deregister(HttpInstanceDeregisterRequest {
            instance_id: entry.instance_id.to_string(),
        })
        .map(|removed| removed.is_some())
        .unwrap_or(false);
    registry_cache.invalidate();
    tracing::info!(
        instance_id = %entry.instance_id,
        dcc = %entry.dcc_type,
        capability_records_removed,
        file_registry_row_removed,
        http_registry_row_removed,
        "gateway evicted host-died instance"
    );
    HostDiedEviction {
        capability_records_removed,
        file_registry_row_removed,
        http_registry_row_removed,
    }
}

fn parse_instance_uuid(instance_hint: &str) -> Option<Uuid> {
    Uuid::parse_str(instance_hint).ok()
}

const MAX_ALIAS_CANDIDATES: usize = 5;
const MIN_ALIAS_TAIL_LEN: usize = 3;

fn ambiguous_error(
    matches: &[&CapabilityRecord],
    slug: &str,
    policy: &GatewayPolicy,
) -> ServiceError {
    let total = matches.len();
    let mut candidates: Vec<CapabilityRecord> = matches
        .iter()
        .filter(|r| policy_allows_candidate(policy, r))
        .map(|r| (*r).clone())
        .collect();
    candidates.truncate(MAX_ALIAS_CANDIDATES);
    ServiceError::new(
        "ambiguous",
        format!("slug {slug:?} matches {total} capability records — pick an instance by UUID"),
    )
    .with_candidates(candidates)
}

fn is_skill_alias(callable: &str, wanted: &str) -> bool {
    let callable = callable.to_ascii_lowercase();
    if callable == wanted {
        return false;
    }
    if wanted.len() < MIN_ALIAS_TAIL_LEN || callable.len() < MIN_ALIAS_TAIL_LEN {
        return false;
    }
    let qualified = format!("{SKILL_TOOL_SEP}{wanted}");
    if callable.ends_with(&qualified) {
        return callable.len() > qualified.len();
    }
    let qualified = format!("{SKILL_TOOL_SEP}{callable}");
    wanted.ends_with(&qualified) && wanted.len() > qualified.len()
}

fn recommended_action_for_unknown_slug(
    candidates: &[CapabilityRecord],
    dcc: &str,
    instance_hint: &str,
) -> String {
    match candidates.first() {
        Some(record) if record.skill_name.is_some() => format!(
            "{:?} is indexed but its owning skill is not active on this instance. Call load_skill for skill {:?} on {dcc} instance {instance_hint}, then retry {:?}.",
            record.tool_slug,
            record.skill_name.as_deref().unwrap_or_default(),
            record.tool_slug,
        ),
        Some(record) => format!(
            "{:?} is indexed but not currently dispatchable on this instance. Load the owning skill on {dcc} instance {instance_hint}, then retry {:?}.",
            record.tool_slug, record.tool_slug,
        ),
        None => format!(
            "No alias for this slug is indexed on {dcc} instance {instance_hint}. Load the owning skill on that instance, then re-run search filtered to this instance_id.",
        ),
    }
}

#[cfg(test)]
#[path = "capability_service_tests.rs"]
mod unit_tests;
