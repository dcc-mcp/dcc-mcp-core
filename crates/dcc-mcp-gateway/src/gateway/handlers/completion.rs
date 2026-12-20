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
    let obj = raw
        .as_object()
        .ok_or_else(|| "completion/complete params must be an object".to_string())?;
    let ref_obj = obj
        .get("ref")
        .and_then(Value::as_object)
        .ok_or_else(|| "completion/complete requires a 'ref' object".to_string())?;
    match ref_obj.get("type").and_then(Value::as_str) {
        Some("ref/prompt") => {
            if ref_obj
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err("completion/complete ref/prompt requires a non-empty 'name'".into());
            }
        }
        Some("ref/resource") => {
            if ref_obj
                .get("uri")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err("completion/complete ref/resource requires a non-empty 'uri'".into());
            }
        }
        _ => {
            return Err(
                "completion/complete ref.type must be 'ref/prompt' or 'ref/resource'".into(),
            );
        }
    }
    let arg_obj = obj
        .get("argument")
        .and_then(Value::as_object)
        .ok_or_else(|| "completion/complete requires an 'argument' object".to_string())?;
    if arg_obj
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err("completion/complete requires a non-empty 'argument.name'".into());
    }
    if !arg_obj.get("value").is_some_and(Value::is_string) {
        return Err("completion/complete requires a string 'argument.value'".into());
    }
    if let Some(ctx) = obj.get("context") {
        let ctx_obj = ctx
            .as_object()
            .ok_or_else(|| "completion/complete context must be an object".to_string())?;
        if let Some(args) = ctx_obj.get("arguments")
            && !args
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string))
        {
            return Err("completion/complete context.arguments must map strings to strings".into());
        }
    }
    serde_json::from_value(raw).map_err(|e| format!("invalid completion/complete params: {e}"))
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

    // Gateway-native: gateway://instances/{instance_id}
    if uri.starts_with(native_resources::instances::ROOT_URI) {
        if !matches!(arg_name, "instance_id" | "instance_prefix") {
            return Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            ));
        }
        let mut candidates = Vec::new();
        for entry in gs.live_instances_async().await {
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
    if uri.starts_with(native_resources::diagnostics::PROCESS_URI) {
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

    // Gateway-native: gateway://catalog/{name}
    if uri.starts_with(native_resources::catalog::ROOT_URI) {
        if arg_name != "name" {
            return Err((
                INVALID_PARAMS,
                format!("Unsupported argument '{arg_name}' for resource '{uri}'"),
            ));
        }
        let candidates = native_resources::catalog::entry_names().await;
        return Ok(CompletionValues::from_candidates(candidates, arg_value));
    }

    // Gateway-native: dcc://{dcc_type}/{instance_prefix}
    if uri.starts_with("dcc://") {
        let context_dcc = params
            .context
            .as_ref()
            .and_then(|ctx| ctx.arguments.as_ref())
            .and_then(|args| args.get("dcc_type"))
            .map(String::as_str);
        let uri_dcc = uri
            .strip_prefix("dcc://")
            .and_then(|rest| rest.split('/').next())
            .filter(|seg| !seg.is_empty() && !seg.contains('{'));
        let filter_dcc = context_dcc.or(uri_dcc);
        let entries = gs.live_instances_async().await;
        return match arg_name {
            "dcc_type" => {
                let candidates: Vec<String> = entries.into_iter().map(|e| e.dcc_type).collect();
                Ok(CompletionValues::from_candidates(candidates, arg_value))
            }
            "instance_prefix" | "instance_id" => {
                let candidates: Vec<String> = entries
                    .into_iter()
                    .filter(|e| filter_dcc.is_none_or(|d| e.dcc_type == d))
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

    // Prefixed backend resource URI: forward to owning live backend.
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
                .map(|v| CompletionValues::truncate(v.values))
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
    use dcc_mcp_transport::discovery::types::ServiceEntry;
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
}
