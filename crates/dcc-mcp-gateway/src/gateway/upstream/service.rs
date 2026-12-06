//! Describe/call for capabilities federated from an external MCP upstream.
//!
//! `capability_service` resolves a slug to a record and hands records with an
//! `origin` here. Routing always uses `origin.upstream` — never a prefix parsed
//! from the tool name — so an upstream's own tool names can contain `__`.
//!
//! The call path resolves the snapshot that will be dispatched *first*, then
//! applies gateway policy and the linked instance's lease to that exact tool
//! definition, then dispatches on the same snapshot. A refresh between the
//! policy decision and dispatch therefore cannot smuggle in a tool whose
//! safety hints changed.

use dcc_mcp_gateway_core::capability::CapabilityOrigin;
use dcc_mcp_gateway_core::policy::GatewayPolicyOperation;
use dcc_mcp_jsonrpc::McpTool;
use serde_json::{Value, json};

use super::config::same_endpoint;
use super::registry::META_BRIDGE_URL;
use super::{
    NativeLink, UpstreamCallError, UpstreamError, UpstreamHandle, describe_upstream_tool,
    resolve_native_link,
};
use crate::gateway::capability::CapabilityRecord;
use crate::gateway::capability_service::{
    ServiceError, enforce_record_policy, inject_call_instance_meta,
};
use crate::gateway::state::GatewayState;

fn origin_of(record: &CapabilityRecord) -> Result<&CapabilityOrigin, ServiceError> {
    record.origin.as_ref().ok_or_else(|| {
        ServiceError::new(
            "upstream-not-found",
            format!(
                "{} is not a federated upstream capability",
                record.tool_slug
            ),
        )
    })
}

/// Describe a capability federated from an external MCP upstream.
///
/// The schema comes from the upstream's own `tools/list` entry, so vendor-only
/// fields (`outputSchema`, `_meta` with MCP Apps hints, annotations) survive
/// unchanged instead of being re-derived locally.
pub(crate) async fn describe_upstream_record(
    gs: &GatewayState,
    record: &CapabilityRecord,
) -> Result<(CapabilityRecord, McpTool), ServiceError> {
    let origin = origin_of(record)?;
    let entry = gs
        .upstreams
        .routable_entry(&origin.upstream)
        .map_err(upstream_service_error)?;
    let snapshot = gs
        .upstreams
        .snapshot(&entry, origin.linked_instance_id)
        .await
        .map_err(upstream_service_error)?;
    let tool = describe_upstream_tool(&snapshot, &record.backend_tool).ok_or_else(|| {
        upstream_service_error(UpstreamError::UnknownTool {
            tool: record.backend_tool.clone(),
        })
    })?;
    let current = UpstreamHandle::current_record(
        &entry,
        &snapshot,
        origin.linked_instance_id,
        &record.backend_tool,
    )
    .unwrap_or_else(|| record.clone());
    Ok((current, tool))
}

/// Call a capability federated from an external MCP upstream.
///
/// Upstream tool errors (including user-consent failures) are returned as the
/// service result with `isError: true`, preserving the original payload so
/// agents can act on the vendor's own error text. Nothing is retried.
pub(crate) async fn call_upstream_record(
    gs: &GatewayState,
    record: &CapabilityRecord,
    arguments: Value,
    meta: Option<Value>,
) -> Result<Value, ServiceError> {
    let origin = origin_of(record)?;
    let entry = gs
        .upstreams
        .routable_entry(&origin.upstream)
        .map_err(upstream_service_error)?;
    let snapshot = gs
        .upstreams
        .snapshot(&entry, origin.linked_instance_id)
        .await
        .map_err(upstream_service_error)?;

    // Re-apply policy to the definition that is about to be dispatched.
    let current = UpstreamHandle::current_record(
        &entry,
        &snapshot,
        origin.linked_instance_id,
        &record.backend_tool,
    )
    .ok_or_else(|| {
        upstream_service_error(UpstreamError::UnknownTool {
            tool: record.backend_tool.clone(),
        })
    })?;
    enforce_record_policy(&gs.policy, GatewayPolicyOperation::Call, &current)?;

    // A native tool acting on a linked DCC instance honours that instance's
    // lease exactly like the adapter route does. Re-validate the current
    // endpoint association before dispatch so ambiguous or stale links cannot
    // attribute calls or bypass leases.
    let linked_entry = if entry.native {
        let instances = gs.all_instances_async().await;
        match resolve_native_link(&entry, &instances) {
            NativeLink::Ambiguous => {
                return Err(ServiceError::new(
                    "upstream-ambiguous-link",
                    format!(
                        "native upstream {:?} matches multiple serving {} instances; \
                         refusing dispatch to avoid ambiguous attribution or lease bypass",
                        entry.name, entry.dcc_type
                    ),
                )
                .with_actionability(
                    true,
                    "Ensure only one DCC instance advertises this native bridge endpoint, \
                     then refresh the upstream and retry.",
                ));
            }
            NativeLink::Linked(current_id) => {
                if let Some(expected_id) = origin.linked_instance_id
                    && expected_id != current_id
                {
                    return Err(ServiceError::new(
                        "upstream-link-changed",
                        format!(
                            "native upstream {:?} is now linked to instance {} instead of {}",
                            entry.name, current_id, expected_id
                        ),
                    )
                    .with_actionability(
                        true,
                        "Run search again to refresh the linked instance association.",
                    ));
                }
                instances
                    .into_iter()
                    .find(|instance| instance.instance_id == current_id)
            }
            NativeLink::Unlinked => match origin.linked_instance_id {
                Some(expected_id) => {
                    let existing = instances
                        .into_iter()
                        .find(|instance| instance.instance_id == expected_id);
                    if let Some(linked) = existing.as_ref() {
                        let dcc_matches = linked.dcc_type.eq_ignore_ascii_case(&entry.dcc_type);
                        let url_matches = linked
                            .metadata
                            .get(META_BRIDGE_URL)
                            .is_none_or(|url| same_endpoint(url, &entry.url));
                        if !dcc_matches || !url_matches {
                            return Err(ServiceError::new(
                                "upstream-link-changed",
                                format!(
                                    "linked instance {} no longer matches native upstream {:?}",
                                    expected_id, entry.name
                                ),
                            )
                            .with_actionability(
                                true,
                                "Run search again to refresh the linked instance association.",
                            ));
                        }
                    }
                    existing
                }
                None => None,
            },
        }
    } else {
        None
    };
    if let Some(linked) = linked_entry.as_ref() {
        crate::gateway::lease_guard::check_call_owner(linked, meta.as_ref()).map_err(|error| {
            ServiceError::new(
                error.kind(),
                format!("{error} for instance {}", linked.instance_id),
            )
        })?;
    }

    let mut result = match gs
        .upstreams
        .call_on_snapshot(&entry, &snapshot, &record.backend_tool, arguments, meta)
        .await
    {
        Ok(result) => result,
        Err(UpstreamError::Probe(UpstreamCallError::ToolError { result })) => result,
        Err(err) => return Err(upstream_service_error(err)),
    };
    // Same attribution contract as adapter calls so `_meta.dcc` identifies the
    // owning DCC/instance even when the vendor result carries its own `_meta`.
    if let Some(linked) = linked_entry.as_ref() {
        inject_call_instance_meta(&mut result, linked);
    }
    inject_upstream_origin_meta(&mut result, origin);
    Ok(result)
}

/// Translate an upstream registry error into the shared service envelope.
pub(crate) fn upstream_service_error(err: UpstreamError) -> ServiceError {
    let kind = err.kind();
    let (retryable, next) = match kind {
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
        "upstream-disabled" | "upstream-not-found" => (
            false,
            "Run search again; the upstream was disabled, removed, or reconfigured.",
        ),
        "upstream-unknown-tool" => (true, "Refresh the upstream and search again."),
        _ => (
            true,
            "Run the upstream test endpoint to diagnose the connection.",
        ),
    };
    ServiceError::new(kind, err.message()).with_actionability(retryable, next)
}

fn inject_upstream_origin_meta(result: &mut Value, origin: &CapabilityOrigin) {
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
