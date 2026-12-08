use super::*;

#[test]
fn local_tool_slug_round_trips() {
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18080);
    let slug = local_instance::local_tool_slug(&entry, "maya_scene__get_session_info");
    let parsed = parse_local_tool_slug(&slug);

    assert_eq!(parsed.dcc_type.as_deref(), Some("maya"));
    assert_eq!(
        parsed.instance_hint.as_deref(),
        Some(local_instance::instance_short(&entry).as_str())
    );
    assert_eq!(parsed.backend_tool, "maya_scene__get_session_info");
}

#[test]
fn filter_incompatible_tool_hits_keeps_compatible_and_drops_foreign_dcc() {
    let payload = json!({
        "tools": [
            {"name": "maya_op", "dcc": "maya"},
            {"name": "blender_op", "dcc": "blender"},
            {"name": "from_scope", "_meta": {"dcc": {"scope": "Blender"}}},
            {"name": "from_scope_alias", "_meta": {"dcc": {"scopeType": "blender"}}},
            {"name": "universal", "dcc": "any"},
            {"name": "untyped"}
        ]
    });

    let filtered = filter_incompatible_tool_hits(payload, "maya");
    let names: Vec<&str> = filtered["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names, vec!["maya_op", "universal", "untyped"]);
}

#[test]
fn default_python_scope_is_treated_as_universal_by_cli_discovery() {
    let payload = json!({
        "tools": [
            {"name": "default_skill_tool", "dcc": "python"},
            {"name": "maya_tool", "dcc": "maya"},
            {"name": "blender_tool", "dcc": "blender"}
        ]
    });
    let filtered = filter_incompatible_tool_hits(payload, "maya");
    let names: Vec<&str> = filtered["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names, vec!["default_skill_tool", "maya_tool"]);
}

#[test]
fn scope_rank_matches_registry_precedence() {
    let maya = "maya";
    assert!(scope_rank(maya, maya) < scope_rank("any", maya));
    assert!(scope_rank("any", maya) < scope_rank(DEFAULT_DCC, maya));
    assert!(scope_rank(DEFAULT_DCC, maya) < scope_rank("", maya));
    assert!(scope_rank("", maya) < scope_rank("blender", maya));
}

#[test]
fn load_skill_request_strips_local_routing_fields() {
    let (dcc_type, instance_id, backend_body) = split_load_skill_request(json!({
        "skill_name": "workflow",
        "dcc_type": "unreal",
        "dcc": "unreal-legacy",
        "instance_id": "abc12345",
        "activate_groups": false
    }))
    .unwrap();

    assert_eq!(dcc_type.as_deref(), Some("unreal"));
    assert_eq!(instance_id.as_deref(), Some("abc12345"));
    assert_eq!(
        backend_body,
        json!({
            "skill_name": "workflow",
            "activate_groups": false
        })
    );
}

#[tokio::test]
async fn local_search_does_not_count_primary_hits_from_another_dcc() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "maya-primary", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => {
                (StatusCode::ACCEPTED, Json(json!({}))).into_response()
            }
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [
                    {"name": "maya_scene__info", "description": "Maya scene", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                ]}
            }))
            .into_response(),
            "tools/call" => {
                // Primary response returns only a Blender hit; with limit=1
                // it must not satisfy the limit for this Maya instance.
                let payload = json!({
                    "tools": [{"kind": "tool", "name": "blender_scene__info", "dcc": "blender"}],
                    "skill_candidates": []
                });
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": false,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let result = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("scene".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(1),
        },
    )
    .await
    .expect("search succeeds");
    let names: Vec<&str> = result["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
        .collect();
    // The Blender primary hit is filtered before the limit check, so the
    // compatible tools/list fallback is recovered instead.
    assert_eq!(names, vec!["maya_scene__info"]);
    srv.abort();
}

#[tokio::test]
async fn local_search_fallback_deduplicates_same_name_before_truncating() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "fallback-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => {
                (StatusCode::ACCEPTED, Json(json!({}))).into_response()
            }
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {"name": "aaa_shared_scene", "description": "Inspect scene (Maya)", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}},
                        {"name": "aaa_shared_scene", "description": "Inspect scene (universal)", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "any"}}},
                        {"name": "zzz_distinct_scene", "description": "Another scene tool", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                    ]
                }
            }))
            .into_response(),
            "tools/call" => {
                // Force the tools/list fallback: no primary hits.
                let payload = json!({"tools": [], "skill_candidates": []});
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let result = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("scene".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(2),
        },
    )
    .await
    .expect("fallback search succeeds");

    let hits = result["hits"].as_array().expect("hits");
    let names: Vec<&str> = hits
        .iter()
        .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
        .collect();
    // The two `aaa_shared_scene` variants must collapse to one row before
    // truncation, leaving a slot for the later, distinct Maya tool. The
    // surviving variant must be the instance-scoped one the call dispatches.
    assert_eq!(names, vec!["aaa_shared_scene", "zzz_distinct_scene"]);
    let shared = &hits[0];
    assert_eq!(shared["dcc"], "maya");
    assert_eq!(result["total"], 2);
    srv.abort();
}

#[tokio::test]
async fn local_search_merges_tools_list_without_cross_dcc_tools_on_partial_hits() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "legacy-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => {
                (StatusCode::ACCEPTED, Json(json!({}))).into_response()
            }
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {"name": "maya_scene__get_scene_info", "description": "Maya scene info", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}},
                        {"name": "blender_scene__render_preview", "description": "Blender-only scene tool", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}},
                        {"name": "shared_scene__inspect", "description": "Untyped loaded scene inspect", "inputSchema": {"type": "object"}}
                    ]
                }
            }))
            .into_response(),
            "tools/call" => {
                // Legacy server returns only the Maya-typed hit and drops the untyped loaded tool.
                let payload = json!({
                    "total": 1,
                    "tools": [{
                        "kind": "tool",
                        "name": "maya_scene__get_scene_info",
                        "description": "Maya scene info",
                        "dcc": "maya"
                    }],
                    "skill_candidates": []
                });
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": false,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let result = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("scene".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(10),
        },
    )
    .await
    .expect("partial-hit merge succeeds");
    let hits = result["hits"].as_array().expect("hits");
    let names: Vec<&str> = hits
        .iter()
        .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
        .collect();
    // The Blender-only tool is present in tools/list and matches "scene",
    // but must not be merged into a Maya instance's hits. The universal
    // (no scope) tool is still recovered.
    assert_eq!(
        names,
        vec!["maya_scene__get_scene_info", "shared_scene__inspect"]
    );
    srv.abort();
}

#[tokio::test]
async fn describe_local_prefers_the_instance_dcc_scope_for_same_name_tool() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "scoped-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => {
                (StatusCode::ACCEPTED, Json(json!({}))).into_response()
            }
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {"name": "shared_op", "description": "Blender variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}},
                        {"name": "shared_op", "description": "Maya variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}}
                    ]
                }
            }))
            .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let described = describe_local(reg_dir.path().to_path_buf(), "shared_op".to_string())
        .await
        .expect("describe succeeds");
    assert_eq!(described["tool"]["description"], "Maya variant");
    srv.abort();
}

/// Spin up a minimal MCP discovery endpoint that lists `tools` unchanged,
/// register it as a Maya instance, and return the describe target.
async fn describe_against_tools(
    tools: Value,
) -> (anyhow::Result<Value>, tokio::task::JoinHandle<()>) {
    use axum::Json;
    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(
        State(tools): State<Value>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "scoped-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": tools}
            }))
            .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/mcp", post(mcp_handler))
        .with_state(tools);
    let srv = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let reg_dir = TempDir::new().unwrap();
    let reg_path = reg_dir.path().to_path_buf();
    let fr = FileRegistry::new(&reg_path).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    // Keep TempDir alive for the duration of the describe call.
    let result = describe_local(reg_path, "shared_op".to_string()).await;
    drop(reg_dir);
    (result, srv)
}

#[tokio::test]
async fn describe_returns_not_found_when_only_incompatible_dcc_definition_exists() {
    let (result, srv) = describe_against_tools(json!([
        {"name": "shared_op", "description": "Blender variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "blender"}}}
    ]))
    .await;

    assert!(
        result.is_err(),
        "incompatible-only tool must not be described"
    );
    let err = result.unwrap_err().to_string();
    assert!(err.contains("was not found"), "unexpected error: {err}");
    srv.abort();
}

#[tokio::test]
async fn describe_prefers_any_over_untyped_and_reads_scope_type_alias() {
    let (result, srv) = describe_against_tools(json!([
        {"name": "shared_op", "description": "Untyped variant", "inputSchema": {"type": "object"}},
        {"name": "shared_op", "description": "Blender alias variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scopeType": "blender"}}},
        {"name": "shared_op", "description": "Any variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "any"}}}
    ]))
    .await;

    let described = result.expect("describe succeeds");
    // Registry precedence for a scoped call: exact host, then `any`, then
    // untyped. The Blender-only alias variant must not be treated as
    // universal, and `any` must win over the untyped entry.
    assert_eq!(described["tool"]["description"], "Any variant");
    srv.abort();
}

#[tokio::test]
async fn describe_resolves_default_python_scope_tool_under_a_maya_host() {
    let (result, srv) = describe_against_tools(json!([
        {"name": "shared_op", "description": "Default python variant", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "python"}}}
    ]))
    .await;

    let described = result.expect("default-scope tool is describable on a Maya host");
    assert_eq!(described["tool"]["description"], "Default python variant");
    srv.abort();
}

#[tokio::test]
async fn local_search_matches_query_against_the_callable_variant_description() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "fallback-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => {
                (StatusCode::ACCEPTED, Json(json!({}))).into_response()
            }
            "tools/list" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {"name": "scene_query_tool", "description": "Host keyword hostsprite", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "maya"}}},
                        {"name": "scene_query_tool", "description": "Universal keyword universalsprite", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "any"}}}
                    ]
                }
            }))
            .into_response(),
            "tools/call" => {
                // Force the tools/list fallback: no primary hits.
                let payload = json!({"tools": [], "skill_candidates": []});
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    // A keyword that only matches the dropped universal variant must not
    // surface that variant's description: the call dispatches the Maya one.
    let universal_only = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("universalsprite".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(10),
        },
    )
    .await
    .expect("fallback search succeeds");
    assert_eq!(universal_only["total"], 0);

    // A keyword matching the selected host variant returns its description.
    let host_match = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("hostsprite".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(10),
        },
    )
    .await
    .expect("fallback search succeeds");
    let hits = host_match["hits"].as_array().expect("hits");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["summary"], "Host keyword hostsprite");
    srv.abort();
}

#[tokio::test]
async fn local_search_does_not_wait_for_slow_tools_list_enrichment() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "slow-list-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
            "tools/list" => {
                // Optional enrichment hangs; primary hits alone must be enough.
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                StatusCode::REQUEST_TIMEOUT.into_response()
            }
            "tools/call" => {
                let payload = json!({
                    "tools": [{"kind": "tool", "name": "maya_ready", "dcc": "maya"}],
                    "skill_candidates": []
                });
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": false,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(6),
        search_local(
            reg_dir.path().to_path_buf(),
            SearchRequest {
                query: Some("ready".to_string()),
                dcc_type: Some("maya".to_string()),
                instance_id: None,
                limit: Some(5),
            },
        ),
    )
    .await
    .expect("search completes without waiting for the full tools/list timeout")
    .expect("search succeeds");
    let names: Vec<&str> = result["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
        .collect();
    assert_eq!(names, vec!["maya_ready"]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "search waited too long on optional tools/list enrichment"
    );
    srv.abort();
}

#[tokio::test]
async fn local_search_zero_hit_recovery_waits_longer_than_enrichment_budget() {
    use axum::Json;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use tempfile::TempDir;

    async fn mcp_handler(headers: HeaderMap, Json(body): Json<Value>) -> Response {
        let accept = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !(accept.contains("application/json") && accept.contains("text/event-stream")) {
            return StatusCode::NOT_ACCEPTABLE.into_response();
        }
        let method = body["method"].as_str().unwrap_or_default();
        let id = body["id"].clone();
        match method {
            "initialize" => Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "recovery-maya", "version": "0.1.0"}
                }
            }))
            .into_response(),
            "notifications/initialized" => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
            "tools/list" => {
                // Required recovery is slower than the optional enrichment cap.
                tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"tools": [
                        {"name": "recovered_tool", "description": "Recovered via list", "inputSchema": {"type": "object"}, "_meta": {"dcc": {"scope": "python"}}}
                    ]}
                }))
                .into_response()
            }
            "tools/call" => {
                let payload = json!({"tools": [], "skill_candidates": []});
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": false,
                        "content": [{"type": "text", "text": payload.to_string()}]
                    }
                }))
                .into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/mcp", post(mcp_handler)))
            .await
            .unwrap()
    });

    let reg_dir = TempDir::new().unwrap();
    let fr = FileRegistry::new(reg_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", addr.port());
    entry
        .metadata
        .insert("mcp_url".to_string(), format!("http://{addr}/mcp"));
    fr.register(entry).unwrap();

    let result = search_local(
        reg_dir.path().to_path_buf(),
        SearchRequest {
            query: Some("recovered".to_string()),
            dcc_type: Some("maya".to_string()),
            instance_id: None,
            limit: Some(5),
        },
    )
    .await
    .expect("zero-hit recovery is allowed beyond the enrichment budget");
    let names: Vec<&str> = result["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h.get("backend_tool").and_then(Value::as_str))
        .collect();
    assert_eq!(names, vec!["recovered_tool"]);
    srv.abort();
}
