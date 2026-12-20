//! Resources-list aggregation + fingerprint for the facade gateway (#732).
//!
//! Mirrors the shape of [`super::list`] / [`super::fingerprint`] for tools, so
//! the gateway fan-outs `resources/list` to every live backend, prefixes each
//! backend URI with the 8-char instance id, and merges the result with the
//! existing `dcc://<type>/<id>` admin pointers.
//!
//! Fail-soft: a backend that is unreachable on `resources/list` contributes
//! zero entries and emits a `warn!`; the fan-out does not surface an error
//! to the caller. Mirrors the [`fetch_tools`] / [`super::list`] behaviour.

use std::time::Duration;

use futures::future::join_all;
use serde_json::{Value, json};

use dcc_mcp_gateway_core::resource_uri::encode_resource_uri;
use dcc_mcp_transport::discovery::types::{GATEWAY_SENTINEL_DCC_TYPE, ServiceEntry};

use super::super::backend_client::{fetch_resource_templates, fetch_resources};
use super::super::capability_service::safe_discovery_target;
use super::super::handlers::resources::GATEWAY_EVENTS_URI;
use super::super::http_registration::entry_discovery_mcp_url;
use super::super::native_resources::{
    pointers_for_list as gateway_native_pointers, templates_for_list as gateway_native_templates,
};
use super::super::state::GatewayState;
use super::helpers::{is_fingerprint_eligible_instance, live_backends};
use dcc_mcp_jsonrpc::{decode_cursor, encode_cursor};

const RESOURCE_TEMPLATES_PAGE_SIZE: usize = 64;

fn backend_mcp_url(entry: &ServiceEntry) -> String {
    entry_discovery_mcp_url(entry)
}

/// Full eligibility filter used by the fingerprint path, which starts
/// from the raw `FileRegistry::list_all()` and must therefore replicate
/// every filter `live_instances` applies — minus the `allow_unknown_tools`
/// toggle, which the fingerprint keeps permissive to avoid emitting a
/// spurious `resources/list_changed` when the toggle flips.
fn is_registry_row_eligible_for_resources(entry: &ServiceEntry) -> bool {
    is_fingerprint_eligible_instance(entry)
        && safe_discovery_target(entry)
        && !entry_discovery_mcp_url(entry).is_empty()
}

async fn fetch_resources_for_entries(
    entries: &[ServiceEntry],
    client: &reqwest::Client,
    resilience: &crate::gateway::resilience::GatewayResilienceState,
    backend_timeout: Duration,
) -> Vec<(uuid::Uuid, String, Vec<Value>)> {
    let futs = entries.iter().map(|entry| async move {
        if !safe_discovery_target(entry) || entry_discovery_mcp_url(entry).is_empty() {
            tracing::warn!(instance = %entry.instance_id, "skipping resources fetch for unsafe backend target");
            return (entry.instance_id, entry.dcc_type.clone(), Vec::new());
        }
        let url = backend_mcp_url(entry);
        let resources = fetch_resources(client, resilience, &url, backend_timeout).await;
        (entry.instance_id, entry.dcc_type.clone(), resources)
    });
    join_all(futs).await
}

/// Fetch every live backend's `resources/list` and return `(instance_id, dcc_type, resources)`
/// triples. Backends that fail the fetch contribute an empty vector (see
/// [`fetch_resources`] — fail-soft by design).
pub(crate) async fn fetch_backend_resources(
    gs: &GatewayState,
) -> Vec<(uuid::Uuid, String, Vec<Value>)> {
    // `live_instances` already filters out sentinel rows, own row, stale
    // rows, and non-live status rows, and
    // respects the `allow_unknown_tools` toggle — no further filter is
    // needed here.
    let instances = live_backends(gs).await;
    fetch_resources_for_entries(
        &instances,
        &gs.http_client,
        &gs.resilience,
        gs.backend_timeout,
    )
    .await
}

/// Build the unified `resources/list` result.
///
/// Layout:
/// 1. Admin `dcc://<type>/<id>` pointers for every live DCC instance — the
///    existing administrative affordance. These are retained so operators
///    can still read per-instance metadata.
/// 2. Backend-contributed resources from every live instance, each URI
///    rewritten to `<scheme>://<id8>/<rest>` so multiple backends can
///    expose the same scheme without collision.
///
/// Fail-soft: one unreachable backend contributes zero resources; the
/// healthy backends' resources are still returned, and `tools/list`-style
/// partial aggregation semantics hold.
pub async fn aggregate_resources_list(gs: &GatewayState) -> Value {
    // Tier 1: admin instance pointers — same payload the handler used
    // before #732, kept as an operator affordance.
    let admin_pointers: Vec<Value> = {
        gs.live_instances_async()
            .await
            .into_iter()
            .filter(|entry| entry.dcc_type != GATEWAY_SENTINEL_DCC_TYPE)
            .map(|entry| {
                let name = match entry.scene.as_deref() {
                    Some(scene) if !scene.is_empty() => {
                        format!(
                            "{} — {} ({}:{})",
                            entry.dcc_type, scene, entry.host, entry.port
                        )
                    }
                    _ => format!("{} @ {}:{}", entry.dcc_type, entry.host, entry.port),
                };
                json!({
                    "uri": format!("dcc://{}/{}", entry.dcc_type, entry.instance_id),
                    "name": name,
                    "description": format!(
                        "Live {} DCC instance. Version: {}.",
                        entry.dcc_type,
                        entry.version.as_deref().unwrap_or("unknown")
                    ),
                    "mimeType": "application/json"
                })
            })
            .collect()
    };

    // Tier 0: gateway-internal event log (issue #766).
    // Always visible so operators and agents can request the operational log.
    let events_pointer = json!({
        "uri":         GATEWAY_EVENTS_URI,
        "name":        "Gateway operational events",
        "description": "Append-only JSONL stream of gateway election, lifecycle, health, and feedback events (ring buffer, last 1000 entries).",
        "mimeType":    "application/x-ndjson"
    });

    // Tier 0b: gateway-native resource families (issue #813 phases 1+2).
    //
    // Single root pointer per family; per-entry URIs (instance ids, catalog
    // names, etc.) are *not* enumerated here so `resources/list` stays
    // token-stable as the underlying tables grow.
    let native_pointers = gateway_native_pointers();

    // Tier 2: every backend's resources, with URIs rewritten to the
    // gateway-prefixed form so clients can disambiguate.
    let mut merged: Vec<Value> = std::iter::once(events_pointer)
        .chain(native_pointers)
        .chain(admin_pointers)
        .collect();
    for (iid, dcc_type, backend_resources) in fetch_backend_resources(gs).await {
        for mut resource in backend_resources {
            let backend_uri = resource
                .get("uri")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let Some(backend_uri) = backend_uri else {
                // Backend emitted a resource without a URI — skip rather than
                // surface a malformed entry upstream.
                continue;
            };
            let Some(prefixed) = encode_resource_uri(&iid, &backend_uri) else {
                // URI had no `://`; cannot safely prefix. Drop it.
                tracing::warn!(
                    instance_id = %iid,
                    dcc_type = %dcc_type,
                    uri = %backend_uri,
                    "Gateway: backend resource URI has no scheme — skipping",
                );
                continue;
            };
            if let Some(obj) = resource.as_object_mut() {
                obj.insert("uri".to_string(), Value::String(prefixed));
                // Annotate with origin so agents can display context — same
                // idea as tools' `_instance_id` / `_dcc_type` injection.
                obj.insert("_instance_id".to_string(), Value::String(iid.to_string()));
                obj.insert("_dcc_type".to_string(), Value::String(dcc_type.clone()));
            }
            merged.push(resource);
        }
    }

    json!({"resources": merged})
}

async fn fetch_resource_templates_for_entries(
    entries: &[ServiceEntry],
    client: &reqwest::Client,
    resilience: &crate::gateway::resilience::GatewayResilienceState,
    backend_timeout: Duration,
) -> Vec<(uuid::Uuid, String, Vec<Value>)> {
    let futs = entries.iter().map(|entry| async move {
        if !safe_discovery_target(entry) || entry_discovery_mcp_url(entry).is_empty() {
            tracing::warn!(instance = %entry.instance_id, "skipping resource templates fetch for unsafe backend target");
            return (entry.instance_id, entry.dcc_type.clone(), Vec::new());
        }
        let url = backend_mcp_url(entry);
        let templates = fetch_resource_templates(client, resilience, &url, backend_timeout).await;
        (entry.instance_id, entry.dcc_type.clone(), templates)
    });
    join_all(futs).await
}

/// Build the unified, deterministically sorted and paginated
/// `resources/templates/list` result across gateway-native templates and all
/// live backends.
///
/// Backend `uriTemplate` values are rewritten through [`encode_resource_uri`]
/// so multiple backends can expose the same template scheme without collision
/// and expanded URIs route back through `resources/read`.
///
/// Fail-soft: backends that return `-32601` or fail to respond contribute zero
/// templates without failing the aggregated response.
pub async fn aggregate_resource_templates_list(
    gs: &GatewayState,
    cursor: Option<&str>,
) -> Result<Value, &'static str> {
    let offset = match cursor {
        None => 0,
        Some(raw) => {
            if raw.len() > 40 || !raw.is_ascii() {
                return Err("cursor is not valid");
            }
            decode_cursor(raw).ok_or("cursor is not valid")?
        }
    };

    let mut merged: Vec<Value> = gateway_native_templates();
    let instances = live_backends(gs).await;
    let backend_results = fetch_resource_templates_for_entries(
        &instances,
        &gs.http_client,
        &gs.resilience,
        gs.backend_timeout,
    )
    .await;

    for (iid, dcc_type, templates) in backend_results {
        for mut template in templates {
            if let Err(error) =
                serde_json::from_value::<rmcp::model::ResourceTemplate>(template.clone())
            {
                tracing::warn!(
                    instance_id = %iid,
                    dcc_type = %dcc_type,
                    %error,
                    "Gateway: skipping malformed backend resource template (rmcp schema)",
                );
                continue;
            }
            if let Err(error) =
                serde_json::from_value::<dcc_mcp_jsonrpc::McpResourceTemplate>(template.clone())
            {
                tracing::warn!(
                    instance_id = %iid,
                    dcc_type = %dcc_type,
                    %error,
                    "Gateway: skipping malformed backend resource template (jsonrpc schema)",
                );
                continue;
            }
            let backend_uri_template = template
                .get("uriTemplate")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let Some(backend_uri_template) = backend_uri_template else {
                continue;
            };
            let Some(prefixed) = encode_resource_uri(&iid, &backend_uri_template) else {
                tracing::warn!(
                    instance_id = %iid,
                    dcc_type = %dcc_type,
                    uri_template = %backend_uri_template,
                    "Gateway: backend resource uriTemplate has no scheme — skipping",
                );
                continue;
            };
            if let Some(obj) = template.as_object_mut() {
                obj.insert("uriTemplate".to_string(), Value::String(prefixed));
                obj.insert("_instance_id".to_string(), Value::String(iid.to_string()));
                obj.insert("_dcc_type".to_string(), Value::String(dcc_type.clone()));
            }
            merged.push(template);
        }
    }

    merged.sort_by(|a, b| {
        a.get("uriTemplate")
            .and_then(Value::as_str)
            .unwrap_or("")
            .cmp(b.get("uriTemplate").and_then(Value::as_str).unwrap_or(""))
    });
    merged.dedup_by(|a, b| {
        a.get("uriTemplate").and_then(Value::as_str) == b.get("uriTemplate").and_then(Value::as_str)
    });

    if offset > merged.len() {
        return Err("cursor is past the end of the listing");
    }
    let end = offset
        .saturating_add(RESOURCE_TEMPLATES_PAGE_SIZE)
        .min(merged.len());
    let next_cursor = (end < merged.len()).then(|| encode_cursor(end));
    let page = merged[offset..end].to_vec();

    let mut result = json!({"resourceTemplates": page});
    if let Some(next_cursor) = next_cursor {
        result["nextCursor"] = Value::String(next_cursor);
    }
    Ok(result)
}

/// Compute a fingerprint of the aggregated resource set across every live
/// backend.
///
/// Mirrors [`super::compute_tools_fingerprint_with_own`]: a stable, sorted
/// concatenation of `{instance_id}:{backend_uri}` tuples. The watcher in
/// [`super::super::tasks`] polls this value on a fixed cadence and emits a
/// single `notifications/resources/list_changed` whenever it changes.
///
/// Deliberately excludes resource `name` / `description` / `mimeType` — we
/// only want set-level add/remove detection, not metadata edits (the spec
/// does not give clients a way to re-fetch individual resources on mutation
/// so emitting a list_changed for a pure description edit would be
/// wasteful churn).
pub(crate) async fn compute_resources_fingerprint_with_own(
    registry: &std::sync::Arc<dcc_mcp_transport::discovery::file_registry::FileRegistry>,
    stale_timeout: Duration,
    http_client: &reqwest::Client,
    resilience: &crate::gateway::resilience::GatewayResilienceState,
    backend_timeout: Duration,
    own_host: Option<&str>,
    own_port: u16,
) -> String {
    let instances: Vec<ServiceEntry> = {
        registry
            .list_all_async()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|e| {
                !e.is_stale(stale_timeout)
                    && is_registry_row_eligible_for_resources(e)
                    && match own_host {
                        Some(h) => !super::super::is_own_instance(e, h, own_port),
                        None => true,
                    }
            })
            .collect()
    };

    let results =
        fetch_resources_for_entries(&instances, http_client, resilience, backend_timeout).await;

    let mut parts: Vec<String> = results
        .into_iter()
        .flat_map(|(iid, _, resources)| {
            resources
                .into_iter()
                .filter_map(|r| {
                    r.get("uri")
                        .and_then(Value::as_str)
                        .map(|u| format!("{iid}:{u}"))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    parts.sort_unstable();
    parts.join("|")
}

#[cfg(test)]
mod eligibility_tests {
    use super::*;
    use dcc_mcp_transport::discovery::types::{
        GATEWAY_SENTINEL_DCC_TYPE, ServiceEntry, ServiceStatus,
    };

    fn entry(dcc_type: &str, status: ServiceStatus) -> ServiceEntry {
        let mut e = ServiceEntry::new(dcc_type, "127.0.0.1", 18812);
        e.status = status;
        e
    }

    #[test]
    fn eligible_when_healthy_dcc_row() {
        assert!(is_registry_row_eligible_for_resources(&entry(
            "maya",
            ServiceStatus::Available,
        )));
    }

    #[test]
    fn rejects_sentinel_dcc_type() {
        assert!(!is_registry_row_eligible_for_resources(&entry(
            GATEWAY_SENTINEL_DCC_TYPE,
            ServiceStatus::Available,
        )));
    }

    #[test]
    fn rejects_unknown_dcc_type_case_insensitive() {
        // The fingerprint path excludes `unknown` regardless of the
        // runtime `allow_unknown_tools` toggle so churning the toggle
        // does not trigger a spurious `resources/list_changed`.
        for label in ["unknown", "Unknown", "UNKNOWN"] {
            assert!(
                !is_registry_row_eligible_for_resources(&entry(label, ServiceStatus::Available)),
                "row with dcc_type={label:?} must be excluded from fingerprint",
            );
        }
    }

    #[test]
    fn rejects_non_live_statuses() {
        for status in [
            ServiceStatus::ShuttingDown,
            ServiceStatus::Unreachable,
            ServiceStatus::Booting,
            ServiceStatus::Stale,
        ] {
            assert!(
                !is_registry_row_eligible_for_resources(&entry("maya", status)),
                "row with status={status:?} must be excluded",
            );
        }
    }

    #[test]
    fn backend_mcp_url_uses_entry_host_and_port() {
        let mut e = ServiceEntry::new("maya", "192.168.1.10", 12345);
        e.status = ServiceStatus::Available;
        assert_eq!(backend_mcp_url(&e), "http://192.168.1.10:12345/mcp");
    }

    #[test]
    fn dispatch_only_sidecar_is_excluded_from_discovery_aggregation() {
        let mut e = entry("3dsmax", ServiceStatus::Available);
        e.metadata
            .insert("dcc_mcp_role".to_string(), "per-dcc-sidecar".to_string());
        assert!(entry_discovery_mcp_url(&e).is_empty());
        assert!(!is_registry_row_eligible_for_resources(&e));
    }
}
