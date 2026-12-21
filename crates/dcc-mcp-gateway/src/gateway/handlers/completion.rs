//! MCP `completion/complete` handler for the gateway facade.
//!
//! Resolves completions for gateway-native resource templates locally
//! (`gateway://instances/{instance_id}`, `gateway://diagnostics/process{?dcc_type}`,
//! `gateway://catalog/{name}`, `dcc://{dcc_type}/{instance_prefix}`), and
//! forwards namespaced `ref/prompt` / backend `ref/resource` requests to the
//! owning live backend without failing on unrelated unreachable backends.

use dcc_mcp_gateway_core::capability_naming::decode_tool_name;
use dcc_mcp_gateway_core::resource_uri::decode_resource_uri;
use dcc_mcp_jsonrpc::{
    CompleteParams, CompletionRef, CompletionValues, error_codes::INVALID_PARAMS,
};
use dcc_mcp_transport::discovery::types::ServiceEntry;

use super::*;
use crate::gateway::backend_client::error::BackendCallError;
use crate::gateway::capability_service::safe_discovery_target;
use crate::gateway::http_registration::entry_discovery_mcp_url;
use crate::gateway::native_resources;

pub(super) async fn handle_completion_complete(
    gs: &GatewayState,
    id: Value,
    req: &super::mcp_impl::JsonRpcRequest,
) -> Value {
    let params_val = req.params.clone().unwrap_or(Value::Null);
    let params = match parse_complete_params(params_val) {
        Ok(params) => params,
        Err(message) => return invalid_params_response(id, message),
    };

    match resolve_completion(gs, params).await {
        Ok(values) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "completion": values
            }
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message
            }
        }),
    }
}

fn invalid_params_response(id: Value, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": INVALID_PARAMS,
            "message": message.into()
        }
    })
}

fn parse_complete_params(raw: Value) -> Result<CompleteParams, String> {
    dcc_mcp_jsonrpc::validate_complete_params(Some(&raw)).map_err(str::to_string)?;
    serde_json::from_value(raw).map_err(|e| format!("invalid completion/complete params: {e}"))
}

enum NativeTemplateKind<'a> {
    Root,
    Query,
    /// A concrete path segment that must resolve to a real resource identity.
    PathConcrete(&'a str),
    /// A declared URI-template placeholder, carried for argument-name binding.
    PathTemplate(&'static str),
}

impl NativeTemplateKind<'_> {
    fn allows_query(&self) -> bool {
        matches!(self, Self::Root | Self::Query)
    }

    fn allows_path(&self) -> bool {
        matches!(
            self,
            Self::Root | Self::PathConcrete(_) | Self::PathTemplate(_)
        )
    }

    /// Reject an argument name that does not match the URI's declared
    /// placeholder (e.g. `instance_prefix` against `{instance_id}`).
    fn rejects_unbound_arg(&self, arg_name: &str) -> bool {
        matches!(self, Self::PathTemplate(placeholder) if *placeholder != format!("{{{arg_name}}}"))
    }
}

fn classify_native_uri<'a>(
    uri: &'a str,
    base: &str,
    query_template_suffix: &str,
    allowed_path_placeholders: &[&'static str],
) -> Option<NativeTemplateKind<'a>> {
    let rest = uri.strip_prefix(base)?;
    if rest.is_empty() {
        return Some(NativeTemplateKind::Root);
    }
    if rest.starts_with('?') || rest == query_template_suffix {
        return Some(NativeTemplateKind::Query);
    }
    if let Some(seg) = rest.strip_prefix('/') {
        if seg.is_empty() || seg.contains('/') {
            return None;
        }
        if seg.contains('{') || seg.contains('}') {
            return allowed_path_placeholders
                .iter()
                .copied()
                .find(|placeholder| *placeholder == seg)
                .map(NativeTemplateKind::PathTemplate);
        }
        return Some(NativeTemplateKind::PathConcrete(seg));
    }
    None
}

/// True when `segment` names a live instance by full UUID or unique prefix.
///
/// Accepts both hyphenated UUID prefixes (as the native `dcc://` resource read
/// path does) and hyphen-free `simple()` prefixes, case-insensitively.
fn instance_segment_is_known(entries: &[ServiceEntry], segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    entries.iter().any(|entry| {
        let full = entry.instance_id.to_string();
        full.eq_ignore_ascii_case(segment)
            || full.to_ascii_lowercase().starts_with(&lower)
            || entry.instance_id.simple().to_string().starts_with(&lower)
    })
}

/// Strip a query string from a concrete path segment so identity checks see
/// only the identifier, consistent with the per-family resource parsers.
fn concrete_segment(segment: &str) -> &str {
    segment.split_once('?').map_or(segment, |(head, _)| head)
}

fn matches_process_uri(uri: &str) -> bool {
    uri.strip_prefix(native_resources::diagnostics::PROCESS_URI)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('?') || rest == "{?dcc_type}")
}

fn parse_native_dcc_uri(uri: &str) -> Option<(&str, &str)> {
    let rest = uri.strip_prefix("dcc://")?;
    let path = rest.split_once('?').map_or(rest, |(p, _)| p);
    let (dcc_seg, inst_seg) = path.split_once('/')?;
    if dcc_seg.is_empty() || inst_seg.is_empty() || inst_seg.contains('/') {
        return None;
    }
    if (dcc_seg.contains('{') || dcc_seg.contains('}')) && dcc_seg != "{dcc_type}" {
        return None;
    }
    if (inst_seg.contains('{') || inst_seg.contains('}'))
        && !matches!(inst_seg, "{instance_prefix}" | "{instance_id}")
    {
        return None;
    }
    Some((dcc_seg, inst_seg))
}

async fn resolve_completion(
    gs: &GatewayState,
    params: CompleteParams,
) -> Result<CompletionValues, (i64, String)> {
    match &params.r#ref {
        CompletionRef::Resource { uri } => complete_resource(gs, uri, &params).await,
        CompletionRef::Prompt { name, .. } => complete_prompt(gs, name, &params).await,
    }
}

async fn complete_resource(
    gs: &GatewayState,
    uri: &str,
    params: &CompleteParams,
) -> Result<CompletionValues, (i64, String)> {
    let arg_name = params.argument.name.as_str();
    let arg_value = params.argument.value.as_str();

    // Gateway-native: gateway://instances/{instance_id} and
    // gateway://instances{?include_stale,include_dead}
    if let Some(kind) = classify_native_uri(
        uri,
        native_resources::instances::ROOT_URI,
        "{?include_stale,include_dead}",
        &["{instance_id}", "{instance_prefix}"],
    ) {
        let allows_query_arg = kind.allows_query();
        let allows_path_arg = kind.allows_path();
        if allows_query_arg && matches!(arg_name, "include_stale" | "include_dead") {
            return Ok(CompletionValues::from_candidates(
                ["false", "true"],
                arg_value,
            ));
        }
        if !allows_path_arg
            || !matches!(arg_name, "instance_id" | "instance_prefix")
            || kind.rejects_unbound_arg(arg_name)
        {
            return Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            ));
        }
        let live = gs.live_instances_async().await;
        if let NativeTemplateKind::PathConcrete(raw_segment) = &kind {
            let segment = concrete_segment(raw_segment);
            if segment.len() < crate::gateway::state::MIN_PREFIX_LEN {
                return Err((
                    INVALID_PARAMS,
                    format!(
                        "Instance prefix '{segment}' is shorter than the minimum length for '{uri}'"
                    ),
                ));
            }
            if !instance_segment_is_known(&live, segment) {
                return Err((
                    INVALID_PARAMS,
                    format!("Unknown instance '{segment}' for resource '{uri}'"),
                ));
            }
        }
        let mut candidates = Vec::new();
        for entry in live {
            let full = entry.instance_id.to_string();
            let short = full.chars().take(8).collect::<String>();
            if arg_name == "instance_prefix" {
                candidates.push(short);
            } else {
                candidates.push(full);
            }
        }
        return Ok(CompletionValues::from_candidates(candidates, arg_value));
    }

    // Gateway-native: gateway://diagnostics/process{?dcc_type}
    if matches_process_uri(uri) {
        if arg_name != "dcc_type" {
            return Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            ));
        }
        let mut candidates: Vec<String> = gs
            .all_instances_async()
            .await
            .into_iter()
            .map(|entry| entry.dcc_type)
            .collect();
        candidates.sort();
        candidates.dedup();
        return Ok(CompletionValues::from_candidates(candidates, arg_value));
    }

    // Gateway-native: gateway://catalog/{name} and gateway://catalog{?query}
    if let Some(kind) = classify_native_uri(
        uri,
        native_resources::catalog::ROOT_URI,
        "{?query}",
        &["{name}"],
    ) {
        let valid_query =
            kind.allows_query() && arg_name == "query" && !kind.rejects_unbound_arg(arg_name);
        let valid_path =
            kind.allows_path() && arg_name == "name" && !kind.rejects_unbound_arg(arg_name);
        if !valid_query && !valid_path {
            return Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            ));
        }
        let candidates = match native_resources::catalog::entry_names().await {
            Ok(names) => names,
            Err(err) => {
                tracing::debug!(error = %err, "catalog unavailable for completion/complete");
                return Ok(CompletionValues::empty());
            }
        };
        if let NativeTemplateKind::PathConcrete(raw_segment) = &kind {
            let segment = concrete_segment(raw_segment);
            if !candidates.iter().any(|name| name == segment) {
                return Err((
                    INVALID_PARAMS,
                    format!("Unknown catalog entry '{segment}' for resource '{uri}'"),
                ));
            }
        }
        return Ok(CompletionValues::from_candidates(candidates, arg_value));
    }

    // Prefixed backend resource URI: decode before the native `dcc://`
    // fallback so backend-owned `dcc://<id8>/...` templates forward properly.
    if let Some((id8, backend_uri)) = decode_resource_uri(uri) {
        let Some(entry) = aggregator::find_instance_by_prefix(gs, &id8).await else {
            return Err((
                INVALID_PARAMS,
                format!("No live instance matches prefix '{id8}' for resource '{uri}'"),
            ));
        };
        if !safe_discovery_target(&entry) {
            return Ok(CompletionValues::empty());
        }
        let mut forwarded = params.clone();
        forwarded.r#ref = CompletionRef::resource(backend_uri);
        return forward_completion(gs, &entry, &forwarded).await;
    }

    // Gateway-native: dcc://{dcc_type}/{instance_prefix}
    if let Some((dcc_seg, inst_seg)) = parse_native_dcc_uri(uri) {
        let context_dcc = params
            .context
            .as_ref()
            .and_then(|ctx| ctx.arguments.as_ref())
            .and_then(|args| args.get("dcc_type"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let uri_dcc = (!dcc_seg.contains('{')).then_some(dcc_seg);
        let filter_dcc = context_dcc.or(uri_dcc);
        let entries = gs.live_instances_async().await;
        // A concrete instance segment must resolve to a live instance of the
        // DCC type named by the URI (when concrete), regardless of which
        // argument is being completed — including `dcc_type`.
        if !inst_seg.contains('{') {
            let typed: Vec<ServiceEntry> = entries
                .iter()
                .filter(|e| uri_dcc.is_none_or(|d| e.dcc_type.eq_ignore_ascii_case(d)))
                .cloned()
                .collect();
            if !instance_segment_is_known(&typed, inst_seg) {
                return Err((
                    INVALID_PARAMS,
                    format!("Unknown instance '{inst_seg}' for resource '{uri}'"),
                ));
            }
        }
        return match arg_name {
            "dcc_type" if dcc_seg == "{dcc_type}" => {
                let candidates: Vec<String> = entries.into_iter().map(|e| e.dcc_type).collect();
                Ok(CompletionValues::from_candidates(candidates, arg_value))
            }
            "instance_prefix" | "instance_id"
                if inst_seg == format!("{{{arg_name}}}") || !inst_seg.contains('{') =>
            {
                let candidates: Vec<String> = entries
                    .into_iter()
                    .filter(|e| filter_dcc.is_none_or(|d| e.dcc_type.eq_ignore_ascii_case(d)))
                    .map(|e| {
                        let full = e.instance_id.to_string();
                        if arg_name == "instance_prefix" {
                            full.chars().take(8).collect::<String>()
                        } else {
                            full
                        }
                    })
                    .collect();
                Ok(CompletionValues::from_candidates(candidates, arg_value))
            }
            _ => Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            )),
        };
    }

    Err((
        INVALID_PARAMS,
        format!("Unknown or unsupported resource template URI: '{uri}'"),
    ))
}

async fn complete_prompt(
    gs: &GatewayState,
    name: &str,
    params: &CompleteParams,
) -> Result<CompletionValues, (i64, String)> {
    let (entry, original) = match decode_tool_name(name) {
        Some((prefix, original)) => match aggregator::find_instance_by_prefix(gs, &prefix).await {
            Some(entry) => (entry, original),
            None => {
                return Err((
                    INVALID_PARAMS,
                    format!("No live DCC instance matches prefix '{prefix}' in prompt '{name}'"),
                ));
            }
        },
        None => {
            let instances = aggregator::live_backends(gs)
                .await
                .into_iter()
                .filter(safe_discovery_target)
                .collect::<Vec<_>>();
            match instances.len() {
                0 => {
                    return Err((
                        INVALID_PARAMS,
                        "No live DCC instances for prompt completion".to_string(),
                    ));
                }
                1 => (
                    instances
                        .into_iter()
                        .next()
                        .expect("instances.len() == 1 guarantees an element"),
                    name.to_string(),
                ),
                _ => {
                    return Err((
                        INVALID_PARAMS,
                        format!(
                            "Ambiguous bare prompt name '{name}' — multiple backends live. \
                             Use the prefixed form from prompts/list."
                        ),
                    ));
                }
            }
        }
    };

    if !safe_discovery_target(&entry) {
        return Ok(CompletionValues::empty());
    }

    let mut forwarded = params.clone();
    forwarded.r#ref = CompletionRef::Prompt {
        name: original,
        title: match &params.r#ref {
            CompletionRef::Prompt { title, .. } => title.clone(),
            _ => None,
        },
    };
    forward_completion(gs, &entry, &forwarded).await
}

async fn forward_completion(
    gs: &GatewayState,
    entry: &dcc_mcp_transport::discovery::types::ServiceEntry,
    params: &CompleteParams,
) -> Result<CompletionValues, (i64, String)> {
    let url = entry_discovery_mcp_url(entry);
    let body = serde_json::to_value(params).map_err(|e| {
        (
            dcc_mcp_jsonrpc::error_codes::INTERNAL_ERROR,
            format!("Failed to serialize completion request: {e}"),
        )
    })?;
    match crate::gateway::backend_client::complete_argument(
        &gs.http_client,
        &gs.resilience,
        &url,
        body,
        gs.backend_timeout,
    )
    .await
    {
        Ok(result) => {
            let values = result
                .get("completion")
                .cloned()
                .and_then(|v| serde_json::from_value::<CompletionValues>(v).ok())
                .map(CompletionValues::normalize_pagination)
                .unwrap_or_else(CompletionValues::empty);
            Ok(values)
        }
        Err(BackendCallError::Backend { code, message, .. }) if code == INVALID_PARAMS => {
            Err((INVALID_PARAMS, message))
        }
        Err(err) => {
            tracing::warn!(
                instance_id = %entry.instance_id,
                dcc_type = %entry.dcc_type,
                error = %err,
                "Backend completion/complete failed; returning empty completions"
            );
            Ok(CompletionValues::empty())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use axum::routing::post;
    use dcc_mcp_test_utils::EnvVarsGuard;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use tower::ServiceExt;

    use crate::gateway::handlers::mcp_impl::{JsonRpcRequest, dispatch_registered_request};
    use crate::gateway::handlers::test_gateway_state;

    fn req(method: &str, params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(1)),
            method: method.into(),
            params: Some(params),
        }
    }

    async fn call_legacy(gs: &GatewayState, method: &str, params: Value) -> Value {
        dispatch_registered_request(gs, &req(method, params), "sess-1", &HeaderMap::new())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn gateway_completes_instances_diagnostics_catalog_and_dcc_templates() {
        let gs = test_gateway_state("0.1.0");
        let maya = ServiceEntry::new("maya", "127.0.0.1", 19101);
        let maya_id = maya.instance_id.to_string();
        let maya_short: String = maya_id.chars().take(8).collect();
        let blender = ServiceEntry::new("blender", "127.0.0.1", 19102);
        gs.registry.register(maya).unwrap();
        gs.registry.register(blender).unwrap();

        // gateway://instances/{instance_id}
        let inst = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://instances/{instance_id}"},
                "argument": {"name": "instance_id", "value": &maya_short}
            }),
        )
        .await;
        let vals = inst["result"]["completion"]["values"].as_array().unwrap();
        assert!(vals.iter().any(|v| v.as_str() == Some(&maya_id)));
        assert_eq!(inst["result"]["completion"]["hasMore"], false);

        // gateway://diagnostics/process{?dcc_type}
        let diag = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://diagnostics/process{?dcc_type}"},
                "argument": {"name": "dcc_type", "value": "ma"}
            }),
        )
        .await;
        assert_eq!(diag["result"]["completion"]["values"], json!(["maya"]));

        // dcc://{dcc_type}/{instance_prefix}
        let dcc = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "dcc://{dcc_type}/{instance_prefix}"},
                "argument": {"name": "instance_prefix", "value": ""},
                "context": {"arguments": {"dcc_type": "maya"}}
            }),
        )
        .await;
        assert_eq!(dcc["result"]["completion"]["values"], json!([maya_short]));

        // gateway://catalog/{name}
        let mut catalog_file = NamedTempFile::new().unwrap();
        catalog_file
            .write_all(
                br#"
version: "1"
entries:
  - name: dcc-mcp-maya-skills
    description: Maya skills
    dcc: [maya]
    url: https://example.com/maya
  - name: dcc-mcp-blender-skills
    description: Blender skills
    dcc: [blender]
    url: https://example.com/blender
"#,
            )
            .unwrap();
        let catalog_path = catalog_file.path().to_str().unwrap().to_string();
        let _env = EnvVarsGuard::set(&[
            ("DCC_MCP_MARKETPLACE_OFFLINE", Some("1")),
            ("DCC_MCP_CATALOG_PATH", Some(&catalog_path)),
        ]);
        native_resources::catalog::clear_cache_for_test().await;
        let cat = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://catalog/{name}"},
                "argument": {"name": "name", "value": "maya"}
            }),
        )
        .await;
        assert_eq!(
            cat["result"]["completion"]["values"],
            json!(["dcc-mcp-maya-skills"])
        );
    }

    #[tokio::test]
    async fn gateway_completion_forwards_prompt_and_fails_soft_on_unreachable_backend() {
        let app = Router::new().route(
            "/mcp",
            post(|body: String| async move {
                let req: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(req["method"], "completion/complete");
                assert_eq!(req["params"]["ref"]["name"], "review_scene");
                axum::Json(json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "completion": {
                            "values": ["maya-anim", "maya-rig"],
                            "total": 2,
                            "hasMore": false
                        }
                    }
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        let gs = test_gateway_state("0.1.0");
        let live = ServiceEntry::new("maya", "127.0.0.1", port);
        let live_encoded = dcc_mcp_gateway_core::capability_naming::encode_tool_name_cursor_safe(
            &live.instance_id,
            "review_scene",
        );
        let dead = ServiceEntry::new("blender", "127.0.0.1", 1);
        let dead_encoded = dcc_mcp_gateway_core::capability_naming::encode_tool_name_cursor_safe(
            &dead.instance_id,
            "review_scene",
        );
        gs.registry.register(live).unwrap();
        gs.registry.register(dead).unwrap();

        let ok = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/prompt", "name": live_encoded},
                "argument": {"name": "skill", "value": "ma"}
            }),
        )
        .await;
        assert_eq!(
            ok["result"]["completion"]["values"],
            json!(["maya-anim", "maya-rig"]),
            "{ok}"
        );

        let dead_resp = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/prompt", "name": dead_encoded},
                "argument": {"name": "skill", "value": "bl"}
            }),
        )
        .await;
        assert_eq!(dead_resp["result"]["completion"]["values"], json!([]));
        assert_eq!(dead_resp["result"]["completion"]["total"], 0);
        assert_eq!(dead_resp["result"]["completion"]["hasMore"], false);

        let _ = tx.send(());
    }

    #[tokio::test]
    async fn gateway_completion_rejects_invalid_params_and_serves_modern_2026_07_28() {
        let gs = test_gateway_state("0.1.0");
        let entry = ServiceEntry::new("maya", "127.0.0.1", 19105);
        gs.registry.register(entry).unwrap();

        for params in [
            json!({}),
            json!({"ref": {"type": "ref/tool", "name": "x"}, "argument": {"name": "a", "value": ""}}),
            json!({"ref": {"type": "ref/resource", "uri": "gateway://instances/{instance_id}"}, "argument": {"name": "", "value": ""}}),
            json!({"ref": {"type": "ref/resource", "uri": "unknown://x"}, "argument": {"name": "id", "value": ""}}),
            json!({"ref": {"type": "ref/prompt", "name": "i_deadbeef__p"}, "argument": {"name": "a", "value": ""}}),
        ] {
            let resp = call_legacy(&gs, "completion/complete", params).await;
            assert_eq!(resp["error"]["code"], INVALID_PARAMS, "{resp}");
        }

        // Legacy initialize declares capabilities.completions = {}
        let init = call_legacy(&gs, "initialize", json!({"protocolVersion": "2025-11-25"})).await;
        assert_eq!(init["result"]["capabilities"]["completions"], json!({}));

        // Modern 2026-07-28 route advertises completions and omits ttlMs/cacheScope.
        let router = crate::gateway::build_gateway_router(gs);
        let discover_resp = router
            .clone()
            .oneshot(
                Request::post("/mcp")
                    .header("Host", "127.0.0.1")
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream")
                    .header("Mcp-Protocol-Version", "2026-07-28")
                    .header("Mcp-Method", "server/discover")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": "disc",
                            "method": "server/discover",
                            "params": {
                                "_meta": {
                                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                                    "io.modelcontextprotocol/clientCapabilities": {}
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(discover_resp.status(), StatusCode::OK);
        let disc_json: Value = serde_json::from_slice(
            &to_bytes(discover_resp.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            disc_json["result"]["capabilities"]["completions"],
            json!({})
        );

        let comp_resp = router
            .oneshot(
                Request::post("/mcp")
                    .header("Host", "127.0.0.1")
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream")
                    .header("Mcp-Protocol-Version", "2026-07-28")
                    .header("Mcp-Method", "completion/complete")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": "comp",
                            "method": "completion/complete",
                            "params": {
                                "ref": {"type": "ref/resource", "uri": "gateway://diagnostics/process{?dcc_type}"},
                                "argument": {"name": "dcc_type", "value": "ma"},
                                "_meta": {
                                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                                    "io.modelcontextprotocol/clientCapabilities": {}
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(comp_resp.status(), StatusCode::OK);
        let comp_json: Value =
            serde_json::from_slice(&to_bytes(comp_resp.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(comp_json["result"]["resultType"], "complete", "{comp_json}");
        assert!(
            comp_json["result"]["_meta"][dcc_mcp_jsonrpc::SERVER_INFO_META_KEY].is_object(),
            "{comp_json}"
        );
        assert!(comp_json["result"].get("ttlMs").is_none(), "{comp_json}");
        assert!(
            comp_json["result"].get("cacheScope").is_none(),
            "{comp_json}"
        );
        assert_eq!(
            comp_json["result"]["completion"]["values"],
            json!(["maya"]),
            "{comp_json}"
        );
    }

    #[tokio::test]
    async fn gateway_completion_enforces_uri_boundaries_and_dcc_type_context() {
        let gs = test_gateway_state("0.1.0");
        let maya = ServiceEntry::new("maya", "127.0.0.1", 19106);
        let maya_short: String = maya.instance_id.to_string().chars().take(8).collect();
        let blender = ServiceEntry::new("blender", "127.0.0.1", 19107);
        let blender_short: String = blender.instance_id.to_string().chars().take(8).collect();
        gs.registry.register(maya).unwrap();
        gs.registry.register(blender).unwrap();

        for bogus_uri in [
            "gateway://instances-bogus",
            "gateway://catalog-bogus",
            "gateway://diagnostics/process-bogus",
        ] {
            let resp = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": bogus_uri},
                    "argument": {"name": "instance_id", "value": ""}
                }),
            )
            .await;
            assert_eq!(
                resp["error"]["code"], INVALID_PARAMS,
                "expected -32602 for {bogus_uri}: {resp}"
            );
        }

        // Empty context.arguments.dcc_type must not filter out all instances.
        let empty_ctx = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "dcc://{dcc_type}/{instance_prefix}"},
                "argument": {"name": "instance_prefix", "value": ""},
                "context": {"arguments": {"dcc_type": ""}}
            }),
        )
        .await;
        let vals: Vec<&str> = empty_ctx["result"]["completion"]["values"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(vals.contains(&maya_short.as_str()), "{empty_ctx}");
        assert!(vals.contains(&blender_short.as_str()), "{empty_ctx}");

        // Case-insensitive context.arguments.dcc_type matches registered instance.
        let upper_ctx = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "dcc://{dcc_type}/{instance_prefix}"},
                "argument": {"name": "instance_prefix", "value": ""},
                "context": {"arguments": {"dcc_type": "MAYA"}}
            }),
        )
        .await;
        assert_eq!(
            upper_ctx["result"]["completion"]["values"],
            json!([maya_short]),
            "{upper_ctx}"
        );
    }

    #[tokio::test]
    async fn gateway_completion_forwards_resource_preserves_pagination_and_passthrough_errors() {
        let app = Router::new().route(
            "/mcp",
            post(|body: String| async move {
                let req: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(req["method"], "completion/complete");
                let uri = req["params"]["ref"]["uri"].as_str().unwrap_or("");
                if uri == "output://instance/{instance_id}" {
                    let values: Vec<String> = (0..100).map(|i| format!("out-{i:03}")).collect();
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "completion": {
                                "values": values,
                                "total": 135,
                                "hasMore": true
                            }
                        }
                    }))
                } else if uri == "events://session/{instance_id}" {
                    let values: Vec<String> = (0..100).map(|i| format!("ev-{i:03}")).collect();
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "completion": {
                                "values": values,
                                "hasMore": true
                            }
                        }
                    }))
                } else {
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "error": {
                            "code": INVALID_PARAMS,
                            "message": "Unknown backend resource"
                        }
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        let gs = test_gateway_state("0.1.0");
        let live = ServiceEntry::new("maya", "127.0.0.1", port);
        let live_id = live.instance_id;
        gs.registry.register(live).unwrap();

        let encoded_output = dcc_mcp_gateway_core::resource_uri::encode_resource_uri(
            &live_id,
            "output://instance/{instance_id}",
        )
        .unwrap();
        let ok = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": encoded_output},
                "argument": {"name": "instance_id", "value": "out-"}
            }),
        )
        .await;
        assert_eq!(
            ok["result"]["completion"]["values"]
                .as_array()
                .unwrap()
                .len(),
            100
        );
        assert_eq!(ok["result"]["completion"]["total"], 135, "{ok}");
        assert_eq!(ok["result"]["completion"]["hasMore"], true, "{ok}");

        let encoded_events = dcc_mcp_gateway_core::resource_uri::encode_resource_uri(
            &live_id,
            "events://session/{instance_id}",
        )
        .unwrap();
        let no_total = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": encoded_events},
                "argument": {"name": "instance_id", "value": "ev-"}
            }),
        )
        .await;
        assert_eq!(
            no_total["result"]["completion"]["values"]
                .as_array()
                .unwrap()
                .len(),
            100
        );
        assert!(
            no_total["result"]["completion"].get("total").is_none(),
            "{no_total}"
        );
        assert_eq!(
            no_total["result"]["completion"]["hasMore"], true,
            "{no_total}"
        );

        let encoded_bad =
            dcc_mcp_gateway_core::resource_uri::encode_resource_uri(&live_id, "unknown://missing")
                .unwrap();
        let err = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": encoded_bad},
                "argument": {"name": "instance_id", "value": ""}
            }),
        )
        .await;
        assert_eq!(err["error"]["code"], INVALID_PARAMS, "{err}");

        let _ = tx.send(());
    }

    #[tokio::test]
    async fn gateway_modern_2026_07_28_rejects_malformed_completion_with_invalid_params() {
        let gs = test_gateway_state("0.1.0");
        let entry = ServiceEntry::new("maya", "127.0.0.1", 19108);
        gs.registry.register(entry).unwrap();
        let router = crate::gateway::build_gateway_router(gs);

        for params in [
            json!({}),
            json!({"ref": {"type": "ref/tool", "name": "x"}, "argument": {"name": "a", "value": ""}}),
            json!({"ref": {"type": "ref/prompt", "name": "p", "title": 123}, "argument": {"name": "a", "value": ""}}),
            json!({"ref": {"type": "ref/prompt", "name": "p"}}),
            json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": 42}}),
            json!({"ref": {"type": "ref/prompt", "name": "p"}, "argument": {"name": "a", "value": ""}, "context": {"arguments": {"k": 1}}}),
        ] {
            let mut full_params = params.clone();
            full_params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}
            });
            let resp = router
                .clone()
                .oneshot(
                    Request::post("/mcp")
                        .header("Host", "127.0.0.1")
                        .header("Content-Type", "application/json")
                        .header("Accept", "application/json, text/event-stream")
                        .header("Mcp-Protocol-Version", "2026-07-28")
                        .header("Mcp-Method", "completion/complete")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": "bad",
                                "method": "completion/complete",
                                "params": full_params
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "params={params}");
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 64 * 1024).await.unwrap())
                    .unwrap();
            assert_eq!(
                body["error"]["code"], INVALID_PARAMS,
                "params={params}, body={body}"
            );
        }
    }

    #[tokio::test]
    async fn gateway_decodes_prefixed_dcc_resource_and_rejects_diagnostics_subpath() {
        let app = Router::new().route(
            "/mcp",
            post(|axum::Json(req): axum::Json<Value>| async move {
                let uri = req["params"]["ref"]["uri"].as_str().unwrap_or("");
                if uri == "dcc://scene/{node}" {
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "completion": {
                                "values": ["pSphere1", "pCube1"],
                                "total": 2,
                                "hasMore": false
                            }
                        }
                    }))
                } else {
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "error": {
                            "code": INVALID_PARAMS,
                            "message": format!("unexpected uri: {uri}")
                        }
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        let gs = test_gateway_state("0.1.0");
        let live = ServiceEntry::new("maya", "127.0.0.1", port);
        let live_id = live.instance_id;
        gs.registry.register(live).unwrap();

        let encoded_dcc =
            dcc_mcp_gateway_core::resource_uri::encode_resource_uri(&live_id, "dcc://scene/{node}")
                .unwrap();
        let forwarded = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": encoded_dcc},
                "argument": {"name": "node", "value": "p"}
            }),
        )
        .await;
        assert_eq!(
            forwarded["result"]["completion"]["values"],
            json!(["pSphere1", "pCube1"]),
            "{forwarded}"
        );

        for diag_uri in [
            "gateway://diagnostics/process",
            "gateway://diagnostics/process?dcc_type=maya",
            "gateway://diagnostics/process{?dcc_type}",
        ] {
            let diag_ok = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": diag_uri},
                    "argument": {"name": "dcc_type", "value": "ma"}
                }),
            )
            .await;
            assert_eq!(
                diag_ok["result"]["completion"]["values"],
                json!(["maya"]),
                "uri={diag_uri}, body={diag_ok}"
            );
        }

        for bad_diag_uri in [
            "gateway://diagnostics/process/missing",
            "gateway://diagnostics/process{x}",
            "gateway://diagnostics/process{}",
        ] {
            let diag_bad = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": bad_diag_uri},
                    "argument": {"name": "dcc_type", "value": ""}
                }),
            )
            .await;
            assert_eq!(
                diag_bad["error"]["code"], INVALID_PARAMS,
                "uri={bad_diag_uri}, body={diag_bad}"
            );
        }

        let _ = tx.send(());
    }

    #[tokio::test]
    async fn completion_accepts_all_advertised_gateway_native_templates() {
        let gs = test_gateway_state("0.1.0");
        let live = ServiceEntry::new("maya", "127.0.0.1", 19090);
        gs.registry.register(live).unwrap();

        for tpl in native_resources::templates_for_list() {
            let uri = tpl["uriTemplate"].as_str().expect("uriTemplate string");
            let mut vars = Vec::new();
            let mut rest = uri;
            while let Some(open) = rest.find('{') {
                let after = &rest[open + 1..];
                let Some(close) = after.find('}') else {
                    break;
                };
                let expr = after[..close].trim_start_matches(['?', '&', '/', '+', '#', '.', ';']);
                for part in expr.split(',') {
                    let var = part.trim_end_matches('*').split(':').next().unwrap_or("");
                    if !var.is_empty() {
                        vars.push(var.to_string());
                    }
                }
                rest = &after[close + 1..];
            }
            assert!(!vars.is_empty(), "expected vars in template {uri}");
            for var in vars {
                let resp = call_legacy(
                    &gs,
                    "completion/complete",
                    json!({
                        "ref": {"type": "ref/resource", "uri": uri},
                        "argument": {"name": var, "value": ""}
                    }),
                )
                .await;
                assert!(
                    resp.get("result").is_some(),
                    "template {uri} arg {var} should succeed, got: {resp}"
                );
            }
        }

        let stale = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://instances{?include_stale,include_dead}"},
                "argument": {"name": "include_stale", "value": "tr"}
            }),
        )
        .await;
        assert_eq!(stale["result"]["completion"]["values"], json!(["true"]));

        // Bidirectional negative checks: query templates reject path args and
        // path templates reject query args.
        for (uri, bad_arg) in [
            ("gateway://instances{?include_stale,include_dead}", "bogus"),
            (
                "gateway://instances{?include_stale,include_dead}",
                "instance_id",
            ),
            (
                "gateway://instances{?include_stale,include_dead}",
                "instance_prefix",
            ),
            ("gateway://instances?include_stale=true", "instance_id"),
            ("gateway://instances/{instance_id}", "include_stale"),
            ("gateway://instances/{instance_id}", "include_dead"),
            ("gateway://catalog{?query}", "bogus"),
            ("gateway://catalog{?query}", "name"),
            ("gateway://catalog?query=maya", "name"),
            ("gateway://catalog/{name}", "query"),
            ("dcc://maya/{instance_prefix}", "dcc_type"),
        ] {
            let err = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": uri},
                    "argument": {"name": bad_arg, "value": ""}
                }),
            )
            .await;
            assert_eq!(
                err["error"]["code"], INVALID_PARAMS,
                "uri={uri} arg={bad_arg} body={err}"
            );
        }

        // Malformed native URIs must return -32602 instead of leaking candidates.
        for (bad_uri, arg) in [
            ("gateway://instances{}", "instance_id"),
            ("gateway://instances{x}", "instance_id"),
            ("gateway://instances/{x}", "instance_id"),
            ("gateway://instances/", "instance_id"),
            ("gateway://instances/a/b", "instance_id"),
            ("gateway://catalog{}", "name"),
            ("gateway://catalog{x}", "name"),
            ("gateway://catalog/{x}", "name"),
            ("gateway://catalog/", "name"),
            ("gateway://catalog/a/b", "name"),
            ("dcc://", "dcc_type"),
            ("dcc://maya", "dcc_type"),
            ("dcc://maya/", "instance_prefix"),
            ("dcc://{x}/abc", "dcc_type"),
            ("dcc://maya/{x}", "instance_prefix"),
            ("dcc://maya/abc/extra", "instance_prefix"),
            ("dcc://{}", "dcc_type"),
        ] {
            let err = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": bad_uri},
                    "argument": {"name": arg, "value": ""}
                }),
            )
            .await;
            assert_eq!(
                err["error"]["code"], INVALID_PARAMS,
                "bad_uri={bad_uri} arg={arg} body={err}"
            );
        }
    }

    #[tokio::test]
    async fn completion_binds_template_placeholders_and_validates_concrete_identities() {
        let gs = test_gateway_state("0.1.0");
        let maya = ServiceEntry::new("maya", "127.0.0.1", 19111);
        let maya_id = maya.instance_id.to_string();
        let maya_prefix: String = maya_id.chars().take(8).collect();
        gs.registry.register(maya).unwrap();

        // Concrete instance identity must resolve; unknown concrete IDs are
        // rejected with -32602 rather than leaking the full candidate list.
        let known = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": format!("gateway://instances/{maya_prefix}")},
                "argument": {"name": "instance_id", "value": ""}
            }),
        )
        .await;
        assert!(known.get("result").is_some(), "body={known}");
        assert!(
            known["result"]["completion"]["values"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some(&maya_id))
        );

        let unknown = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://instances/not-registered"},
                "argument": {"name": "instance_id", "value": ""}
            }),
        )
        .await;
        assert_eq!(unknown["error"]["code"], INVALID_PARAMS, "body={unknown}");

        // Argument name must match the placeholder declared by the template:
        // `instance_prefix` is not valid against `{instance_id}`, and vice versa.
        for (uri, arg) in [
            ("gateway://instances/{instance_id}", "instance_prefix"),
            ("dcc://{dcc_type}/{instance_prefix}", "instance_id"),
        ] {
            let err = call_legacy(
                &gs,
                "completion/complete",
                json!({
                    "ref": {"type": "ref/resource", "uri": uri},
                    "argument": {"name": arg, "value": ""},
                    "context": {"arguments": {"dcc_type": "maya"}}
                }),
            )
            .await;
            assert_eq!(
                err["error"]["code"], INVALID_PARAMS,
                "uri={uri} arg={arg} body={err}"
            );
        }

        // A concrete native `dcc://maya/<id>` must resolve to a live instance.
        let dcc_unknown = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "dcc://maya/not-registered"},
                "argument": {"name": "instance_prefix", "value": ""}
            }),
        )
        .await;
        assert_eq!(
            dcc_unknown["error"]["code"], INVALID_PARAMS,
            "body={dcc_unknown}"
        );

        // Catalog concrete path: unknown entry is rejected, known entry
        // completes successfully.
        let mut catalog_file = NamedTempFile::new().unwrap();
        catalog_file
            .write_all(
                br#"
version: "1"
entries:
  - name: dcc-mcp-maya-skills
    description: Maya skills
    dcc: [maya]
    url: https://example.com/maya
"#,
            )
            .unwrap();
        let catalog_path = catalog_file.path().to_str().unwrap().to_string();
        let _env = EnvVarsGuard::set(&[
            ("DCC_MCP_MARKETPLACE_OFFLINE", Some("1")),
            ("DCC_MCP_CATALOG_PATH", Some(&catalog_path)),
        ]);
        native_resources::catalog::clear_cache_for_test().await;

        let cat_known = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://catalog/dcc-mcp-maya-skills"},
                "argument": {"name": "name", "value": ""}
            }),
        )
        .await;
        assert!(cat_known.get("result").is_some(), "body={cat_known}");

        let cat_unknown = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://catalog/not-a-real-entry"},
                "argument": {"name": "name", "value": ""}
            }),
        )
        .await;
        assert_eq!(
            cat_unknown["error"]["code"], INVALID_PARAMS,
            "body={cat_unknown}"
        );
    }

    #[tokio::test]
    async fn completion_concrete_identity_checks_match_read_path_semantics() {
        let gs = test_gateway_state("0.1.0");
        let maya = ServiceEntry::new("maya", "127.0.0.1", 19121);
        let maya_id = maya.instance_id.to_string();
        let maya_prefix: String = maya_id.chars().take(8).collect();
        let hyphen_prefix: String = maya_id.chars().take(13).collect();
        gs.registry.register(maya).unwrap();

        // #1: a concrete instance URI carrying a query must still resolve.
        let with_query = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": format!("gateway://instances/{maya_prefix}?fresh=1")},
                "argument": {"name": "instance_id", "value": ""}
            }),
        )
        .await;
        assert!(with_query.get("result").is_some(), "body={with_query}");

        // #2: a concrete instance of the wrong DCC type is unknown, including
        // when completing `dcc_type` (which used to bypass the identity check).
        let wrong_type = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": format!("dcc://blender/{maya_id}")},
                "argument": {"name": "dcc_type", "value": ""}
            }),
        )
        .await;
        assert_eq!(
            wrong_type["error"]["code"], INVALID_PARAMS,
            "body={wrong_type}"
        );
        let wrong_type_prefix = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": format!("dcc://blender/{maya_prefix}")},
                "argument": {"name": "instance_prefix", "value": ""}
            }),
        )
        .await;
        assert_eq!(
            wrong_type_prefix["error"]["code"], INVALID_PARAMS,
            "body={wrong_type_prefix}"
        );

        // #4: a concrete instance prefix shorter than the read-path minimum
        // is rejected for gateway://instances but remains valid for dcc://.
        let short = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://instances/a"},
                "argument": {"name": "instance_id", "value": ""}
            }),
        )
        .await;
        assert_eq!(short["error"]["code"], INVALID_PARAMS, "body={short}");

        // #5: a hyphenated UUID prefix accepted by the native dcc:// read path
        // must also pass completion's concrete-identity check.
        let hyphenated = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": format!("dcc://maya/{hyphen_prefix}")},
                "argument": {"name": "instance_prefix", "value": ""}
            }),
        )
        .await;
        assert!(hyphenated.get("result").is_some(), "body={hyphenated}");

        // #3: catalog concrete name with a query still resolves.
        let mut catalog_file = NamedTempFile::new().unwrap();
        catalog_file
            .write_all(
                br#"
version: "1"
entries:
  - name: dcc-mcp-maya-skills
    description: Maya skills
    dcc: [maya]
    url: https://example.com/maya
"#,
            )
            .unwrap();
        let catalog_path = catalog_file.path().to_str().unwrap().to_string();
        let _env = EnvVarsGuard::set(&[
            ("DCC_MCP_MARKETPLACE_OFFLINE", Some("1")),
            ("DCC_MCP_CATALOG_PATH", Some(&catalog_path)),
        ]);
        native_resources::catalog::clear_cache_for_test().await;
        let cat_query = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://catalog/dcc-mcp-maya-skills?fresh=1"},
                "argument": {"name": "name", "value": ""}
            }),
        )
        .await;
        assert!(cat_query.get("result").is_some(), "body={cat_query}");
        drop(_env);

        // #3 (fail-soft): a failed catalog load (malformed YAML) returns
        // empty completion instead of -32602 for a concrete name.
        let mut broken_catalog = NamedTempFile::new().unwrap();
        broken_catalog
            .write_all(b"version: \"1\"\nentries: [this is: not: valid: yaml\n")
            .unwrap();
        let broken_path = broken_catalog.path().to_str().unwrap().to_string();
        native_resources::catalog::clear_cache_for_test().await;
        let _env_fail = EnvVarsGuard::set(&[
            ("DCC_MCP_MARKETPLACE_OFFLINE", Some("1")),
            ("DCC_MCP_CATALOG_PATH", Some(&broken_path)),
        ]);
        native_resources::catalog::clear_cache_for_test().await;
        let cat_unavailable = call_legacy(
            &gs,
            "completion/complete",
            json!({
                "ref": {"type": "ref/resource", "uri": "gateway://catalog/dcc-mcp-maya-skills"},
                "argument": {"name": "name", "value": ""}
            }),
        )
        .await;
        assert!(
            cat_unavailable.get("result").is_some(),
            "body={cat_unavailable}"
        );
    }
}
