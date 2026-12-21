use super::error::BackendCallError;
use super::http::{post_jsonrpc, post_jsonrpc_isolated, uuid_like_id};
use super::urls::{healthz_url_from_mcp_url, rest_base_from_mcp_url};
use super::*;

use dcc_mcp_jsonrpc::McpTool;
use serde_json::{Value, json};
use std::time::Duration;

// ── helper used only in tests ────────────────────────────────────────

fn parse_response_body(body: &str) -> Result<Value, String> {
    let parsed: Value =
        serde_json::from_str(body).map_err(|e| format!("invalid JSON-RPC response: {e}"))?;
    if let Some(err) = parsed.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        return Err(format!("backend error {code}: {msg}"));
    }
    parsed
        .get("result")
        .cloned()
        .ok_or_else(|| "empty JSON-RPC result".to_string())
}

async fn spawn_fake_backend(app: axum::Router) -> (String, tokio::sync::oneshot::Sender<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await
            .ok();
    });
    (format!("http://127.0.0.1:{port}/mcp"), tx)
}

fn rest_backend_router() -> axum::Router {
    use axum::extract::Path;
    axum::Router::new()
            .route(
                "/health",
                axum::routing::get(|| async { axum::Json(json!({"ok": true})) }),
            )
            .route("/v1/resources", axum::routing::get(|| async {
                axum::Json(json!({
                    "total": 2,
                    "resources": [
                        {"uri": "scene://current", "name": "Current scene", "mimeType": "application/json"},
                        {"uri": "capture://current_window", "name": "Window capture", "mimeType": "image/png"}
                    ]
                }))
            }))
            .route("/v1/resources/{uri}", axum::routing::get(|Path(uri): Path<String>| async move {
                axum::Json(json!({
                    "contents": [{
                        "uri": uri,
                        "mimeType": "image/png",
                        "blob": "aGVsbG8sIHdvcmxkIQ==",
                    }]
                }))
            }))
}

// ── unit tests ───────────────────────────────────────────────────────

#[test]
fn uuid_like_id_increments_monotonically() {
    let a = uuid_like_id();
    let b = uuid_like_id();
    assert_ne!(a, b);
    assert!(a.starts_with("gw-"));
    assert!(b.starts_with("gw-"));
}

#[test]
fn builds_health_url_from_mcp_url() {
    assert_eq!(
        health_url_from_mcp_url("http://127.0.0.1:64954/mcp"),
        "http://127.0.0.1:64954/health"
    );
    assert_eq!(
        health_url_from_mcp_url("http://127.0.0.1:64954/mcp/"),
        "http://127.0.0.1:64954/health"
    );
    assert_eq!(
        health_url_from_mcp_url("https://backend.example/prefix/mcp?token=abc"),
        "https://backend.example/prefix/health"
    );
}

#[test]
fn builds_healthz_url_from_mcp_url() {
    assert_eq!(
        healthz_url_from_mcp_url("http://127.0.0.1:64954/mcp"),
        "http://127.0.0.1:64954/healthz"
    );
    assert_eq!(
        healthz_url_from_mcp_url("http://127.0.0.1:64954/mcp/"),
        "http://127.0.0.1:64954/healthz"
    );
}

#[test]
fn builds_readyz_url_from_mcp_url() {
    assert_eq!(
        readyz_url_from_mcp_url("http://127.0.0.1:64954/mcp"),
        "http://127.0.0.1:64954/v1/readyz"
    );
    assert_eq!(
        readyz_url_from_mcp_url("http://127.0.0.1:64954/mcp/"),
        "http://127.0.0.1:64954/v1/readyz"
    );
    assert_eq!(
        readyz_url_from_mcp_url("http://127.0.0.1:64954"),
        "http://127.0.0.1:64954/v1/readyz"
    );
    assert_eq!(
        readyz_url_from_mcp_url("https://backend.example/prefix/mcp?token=abc"),
        "https://backend.example/prefix/v1/readyz"
    );
}

#[test]
fn probe_outcome_is_ready_and_is_alive() {
    assert!(ProbeOutcome::Ready.is_ready());
    assert!(!ProbeOutcome::Booting.is_ready());
    assert!(!ProbeOutcome::Unreachable.is_ready());

    assert!(ProbeOutcome::Ready.is_alive());
    assert!(ProbeOutcome::Booting.is_alive());
    assert!(!ProbeOutcome::Unreachable.is_alive());
}

#[tokio::test]
async fn skill_rest_metadata_survives_fetch_and_describe() {
    let app = axum::Router::new()
        .route(
            "/v1/search",
            axum::routing::post(|| async {
                axum::Json(json!({
                    "total": 1,
                    "hits": [{
                        "action": "ui_control__snapshot",
                        "summary": "Capture UI Control snapshot",
                        "has_schema": true,
                        "loaded": true,
                        "annotations": {
                            "readOnlyHint": true,
                            "destructiveHint": false,
                            "idempotentHint": true
                        },
                        "metadata": {
                            "dcc": {
                                "affinity": "any",
                                "execution": "sync",
                                "timeoutHintSecs": 2,
                                "risk": "read-only",
                                "searchAliases": ["screen capture"],
                                "searchTokens": ["schema:session_id"]
                            }
                        }
                    }, {
                        "action": "loadable_export__save",
                        "skill": "loadable-export",
                        "summary": "Save the current document",
                        "has_schema": true,
                        "loaded": false,
                        "metadata": {
                            "dcc": {
                                "searchAliases": ["write file"],
                                "searchTokens": ["required:destination_path"]
                            }
                        }
                    }]
                }))
            }),
        )
        .route(
            "/v1/describe",
            axum::routing::post(|| async {
                axum::Json(json!({
                    "entry": {"action": "ui_control__snapshot"},
                    "description": "Capture UI Control snapshot",
                    "input_schema": {"type": "object", "properties": {"session_id": {"type": "string"}}},
                    "annotations": {"readOnlyHint": true, "idempotentHint": true},
                    "metadata": {
                        "dcc": {
                            "affinity": "any",
                            "execution": "sync",
                            "timeoutHintSecs": 2,
                            "risk": "read-only"
                        },
                        "dcc.next_tools": {
                            "on_success": ["ui_control__inspect"],
                            "on_failure": ["dcc_diagnostics__screenshot"]
                        }
                    }
                }))
            }),
        );
    let (mcp_url, stop) = spawn_fake_backend(app).await;
    let client = reqwest::Client::new();

    let (tools, unloaded) = try_fetch_tools(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        Duration::from_secs(2),
    )
    .await
    .expect("search");
    assert_eq!(unloaded.len(), 1);
    assert_eq!(unloaded[0].skill_name, "loadable-export");
    assert!(
        unloaded[0]
            .search_tokens
            .contains(&"alias:write file".to_string())
    );
    assert!(
        unloaded[0]
            .search_tokens
            .contains(&"required:destination_path".to_string())
    );
    assert_eq!(tools[0].name, "ui_control__snapshot");
    assert_eq!(
        tools[0]
            .annotations
            .as_ref()
            .and_then(|ann| ann.read_only_hint),
        Some(true)
    );
    assert_eq!(
        tools[0]
            .meta
            .as_ref()
            .and_then(|meta| meta.get("dcc"))
            .and_then(|dcc| dcc.get("has_schema"))
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        tools[0]
            .meta
            .as_ref()
            .and_then(|meta| meta.get("dcc"))
            .and_then(|dcc| dcc.get("timeoutHintSecs"))
            .and_then(Value::as_u64),
        Some(2)
    );
    assert_eq!(
        tools[0]
            .meta
            .as_ref()
            .and_then(|meta| meta.get("dcc"))
            .and_then(|dcc| dcc.get("searchTokens"))
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(Value::as_str),
        Some("schema:session_id")
    );

    let described = try_describe_tool(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        "ui_control__snapshot",
        Duration::from_secs(2),
    )
    .await
    .expect("describe");
    assert_eq!(
        described
            .meta
            .as_ref()
            .and_then(|meta| meta.get("dcc"))
            .and_then(|dcc| dcc.get("risk"))
            .and_then(Value::as_str),
        Some("read-only")
    );
    // next-tools hints authored in tools.yaml must survive the describe
    // round-trip so agents can pre-plan failure recovery (issue #1408).
    let next_tools = described
        .meta
        .as_ref()
        .and_then(|meta| meta.get("dcc.next_tools"))
        .expect("dcc.next_tools forwarded through describe");
    assert_eq!(
        next_tools.get("on_failure").and_then(Value::as_array),
        Some(&vec![Value::String("dcc_diagnostics__screenshot".into())])
    );
    assert_eq!(
        next_tools.get("on_success").and_then(Value::as_array),
        Some(&vec![Value::String("ui_control__inspect".into())])
    );
    let _ = stop.send(());
}

#[test]
fn backend_call_error_display_is_stable() {
    let cases: &[(BackendCallError, &[&str])] = &[
        (
            BackendCallError::Booting {
                mcp_url: "http://127.0.0.1:9/mcp".into(),
            },
            &[
                "http://127.0.0.1:9/mcp",
                "backend not ready",
                "/v1/readyz",
                "host DCC still initialising",
            ],
        ),
        (
            BackendCallError::Unreachable {
                mcp_url: "http://127.0.0.1:9/mcp".into(),
            },
            &[
                "http://127.0.0.1:9/mcp",
                "not a DCC MCP HTTP endpoint",
                "/v1/readyz",
                "/health",
                "/healthz",
            ],
        ),
        (
            BackendCallError::Transport {
                mcp_url: "http://x/mcp".into(),
                reason: "connection refused".into(),
            },
            &["http://x/mcp", "transport error", "connection refused"],
        ),
        (
            BackendCallError::Http {
                mcp_url: "http://x/mcp".into(),
                status: "500 Internal Server Error".into(),
                body: "oops".into(),
            },
            &["http://x/mcp", "HTTP ", "500 Internal Server Error", "oops"],
        ),
        (
            BackendCallError::ReadBody {
                mcp_url: "http://x/mcp".into(),
                reason: "eof".into(),
            },
            &["http://x/mcp", "read body", "eof"],
        ),
        (
            BackendCallError::InvalidJson {
                mcp_url: "http://x/mcp".into(),
                reason: "expected value".into(),
            },
            &[
                "http://x/mcp",
                "invalid JSON-RPC response",
                "expected value",
            ],
        ),
        (
            BackendCallError::Backend {
                mcp_url: "http://x/mcp".into(),
                code: -32601,
                message: "Method not found".into(),
            },
            &[
                "http://x/mcp",
                "backend error",
                "-32601",
                "Method not found",
            ],
        ),
        (
            BackendCallError::EmptyResult {
                mcp_url: "http://x/mcp".into(),
            },
            &["http://x/mcp", "empty JSON-RPC result"],
        ),
    ];

    for (err, needles) in cases {
        let rendered = err.to_string();
        for needle in *needles {
            assert!(
                rendered.contains(needle),
                "variant {err:?} missing {needle:?} in output: {rendered}",
            );
        }
    }
}

#[tokio::test]
async fn post_jsonrpc_forwards_session_header_when_provided() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let saw_header = Arc::new(AtomicBool::new(false));
    let saw_header_clone = saw_header.clone();
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, _body: axum::body::Bytes| {
                let saw = saw_header_clone.clone();
                async move {
                    if headers.get("mcp-session-id").and_then(|v| v.to_str().ok())
                        == Some("session-abc")
                    {
                        saw.store(true, Ordering::SeqCst);
                    }
                    axum::Json(json!({"jsonrpc":"2.0","id":"x","result":{"ok":true}}))
                }
            },
        ),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let body = json!({"jsonrpc":"2.0","id":"x","method":"ping"});
    let result = post_jsonrpc(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        body,
        Some("session-abc"),
        Duration::from_secs(2),
    )
    .await
    .expect("post_jsonrpc must succeed against the fake backend");
    assert_eq!(result, json!({"ok": true}));
    assert!(
        saw_header.load(Ordering::SeqCst),
        "backend must observe the Mcp-Session-Id header the caller requested",
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn post_jsonrpc_omits_session_header_when_none() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let had_header = Arc::new(AtomicBool::new(false));
    let had_header_clone = had_header.clone();
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, _body: axum::body::Bytes| {
                let h = had_header_clone.clone();
                async move {
                    if headers.get("mcp-session-id").is_some() {
                        h.store(true, Ordering::SeqCst);
                    }
                    axum::Json(json!({"jsonrpc":"2.0","id":"x","result":{}}))
                }
            },
        ),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let _ = post_jsonrpc(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        json!({"jsonrpc":"2.0","id":"x","method":"ping"}),
        None,
        Duration::from_secs(2),
    )
    .await
    .expect("must succeed");
    assert!(
        !had_header.load(Ordering::SeqCst),
        "no session id → no Mcp-Session-Id header leaks to the backend",
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn post_jsonrpc_decodes_sse_completion_response() {
    // A backend may answer the completion forwarding POST with a
    // `text/event-stream` body advertising the correlated JSON-RPC result.
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(|| async {
            let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":\"gw-1\",\"result\":{\"values\":[\"alpha\",\"beta\"]}}\n\n";
            axum::response::Response::builder()
                .header(axum::http::header::CONTENT_TYPE, "text/event-stream")
                .body(axum::body::Body::from(body))
                .unwrap()
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let result = post_jsonrpc_isolated(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        json!({"jsonrpc":"2.0","id":"gw-1","method":"completion/complete"}),
        None,
        Duration::from_secs(2),
    )
    .await
    .expect("SSE completion response must decode to the correlated result");

    assert_eq!(result, json!({"values": ["alpha", "beta"]}));
    let _ = stop.send(());
}

#[test]
fn parse_jsonrpc_result_decodes_sse_with_multiline_data_and_other_ids() {
    let body = concat!(
        ": keepalive\n\n",
        "event: message\n",
        "data: {\"jsonrpc\":\"2.0\",\n",
        "data: \"id\":\"other\",\"result\":{\"values\":[\"wrong\"]}}\n\n",
        "event: message\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":\"gw-1\",\n",
        "data: \"result\":{\"values\":[\"right\"]}}\n\n",
    );
    let result = super::http::parse_jsonrpc_result("http://x/mcp", body, &json!("gw-1"))
        .expect("must match the correlated SSE event");
    assert_eq!(result, json!({"values": ["right"]}));
}

#[test]
fn parse_jsonrpc_result_sse_without_matching_id_is_invalid_json() {
    let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":\"other\",\"result\":{}}\n\n";
    let error = super::http::parse_jsonrpc_result("http://x/mcp", body, &json!("gw-1"))
        .expect_err("an SSE event for another request must not be used");
    assert!(matches!(error, BackendCallError::InvalidJson { .. }));
}

#[test]
fn parse_jsonrpc_result_preserves_plain_json_backend_error() {
    let body =
        r#"{"jsonrpc":"2.0","id":"gw-1","error":{"code":-32601,"message":"Method not found"}}"#;
    let error = super::http::parse_jsonrpc_result("http://x/mcp", body, &json!("gw-1"))
        .expect_err("plain JSON backend errors must still propagate");
    assert!(matches!(
        error,
        BackendCallError::Backend { code: -32601, .. }
    ));
}

#[tokio::test]
async fn post_jsonrpc_rejects_a_stale_response_id() {
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(|| async {
            axum::Json(json!({
                "jsonrpc": "2.0",
                "id": "previous-call",
                "result": {"ok": true}
            }))
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let error = post_jsonrpc(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        json!({"jsonrpc":"2.0","id":"current-call","method":"ping"}),
        None,
        Duration::from_secs(2),
    )
    .await
    .expect_err("a response from the previous call must fail closed");

    assert!(
        matches!(error, BackendCallError::ResponseIdMismatch { .. }),
        "unexpected error: {error:?}",
    );
    assert!(error.to_string().contains("transport desync"));
    let _ = stop.send(());
}

#[test]
fn parses_success_result() {
    let body = r#"{"jsonrpc":"2.0","id":"gw-1","result":{"tools":[]}}"#;
    let result = parse_response_body(body).unwrap();
    assert_eq!(result, json!({"tools": []}));
}

#[test]
fn parses_backend_error_into_error_string() {
    let body =
        r#"{"jsonrpc":"2.0","id":"gw-1","error":{"code":-32601,"message":"Method not found"}}"#;
    let err = parse_response_body(body).unwrap_err();
    assert!(err.contains("-32601"));
    assert!(err.contains("Method not found"));
}

#[test]
fn treats_missing_result_as_error() {
    let body = r#"{"jsonrpc":"2.0","id":"gw-1"}"#;
    let err = parse_response_body(body).unwrap_err();
    assert!(err.contains("empty"), "got: {err}");
}

#[test]
fn rejects_malformed_json() {
    let body = "not json at all";
    let err = parse_response_body(body).unwrap_err();
    assert!(err.contains("invalid JSON-RPC"), "got: {err}");
}

#[test]
fn extracts_tools_array_from_tools_list_result() {
    let result = json!({
        "tools": [
            {"name": "create_sphere", "description": "make sphere", "inputSchema": {"type": "object"}},
            {"name": "delete_node", "description": "delete", "inputSchema": {"type": "object"}}
        ]
    });
    let tools: Vec<McpTool> = result
        .get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<McpTool>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "create_sphere");
    assert_eq!(tools[1].name, "delete_node");
}

#[test]
fn handles_tools_list_with_malformed_entries_gracefully() {
    let result = json!({
        "tools": [
            {"name": "good_tool", "description": "ok", "inputSchema": {"type": "object"}},
            {"not_a_tool": true}
        ]
    });
    let tools: Vec<McpTool> = result
        .get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<McpTool>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "good_tool");
}

// ── #713 integration tests: readiness probe ──────────────────────────

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[tokio::test]
async fn probe_readiness_parses_200_green_report() {
    let app = axum::Router::new().route(
        "/v1/readyz",
        axum::routing::get(|| async {
            axum::Json(json!({
                "process": true,
                "dispatcher": true,
                "dcc": true,
            }))
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let report = probe_readiness(&client, &mcp_url, Duration::from_secs(2))
        .await
        .expect("readyz should answer");
    assert!(report.is_ready(), "base routing bits green -> is_ready()");
    assert_eq!(
        probe_mcp_readiness(&client, &mcp_url, Duration::from_secs(2)).await,
        ProbeOutcome::Ready
    );
    assert!(probe_mcp_health(&client, &mcp_url, Duration::from_secs(2)).await);
    let _ = stop.send(());
}

#[tokio::test]
async fn probe_readiness_parses_503_red_report_as_booting() {
    let app = axum::Router::new().route(
        "/v1/readyz",
        axum::routing::get(|| async {
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(json!({
                    "process": true,
                    "dispatcher": true,
                    "dcc": false,
                })),
            )
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let report = probe_readiness(&client, &mcp_url, Duration::from_secs(2))
        .await
        .expect("red readyz still returns a parseable body");
    assert!(!report.is_ready());
    assert!(report.process);
    assert!(!report.dcc);

    let outcome = probe_mcp_readiness(&client, &mcp_url, Duration::from_secs(2)).await;
    assert_eq!(outcome, ProbeOutcome::Booting);
    assert!(outcome.is_alive(), "booting backends stay in the registry");
    assert!(
        !outcome.is_ready(),
        "booting backends must not receive tools/call"
    );
    assert!(!probe_mcp_health(&client, &mcp_url, Duration::from_secs(2)).await);
    let _ = stop.send(());
}

#[tokio::test]
async fn probe_mcp_readiness_falls_back_to_health_when_readyz_missing() {
    let app = axum::Router::new().route(
        "/health",
        axum::routing::get(|| async { axum::Json(json!({"ok": true})) }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    assert!(
        probe_readiness(&client, &mcp_url, Duration::from_secs(2))
            .await
            .is_none(),
        "no /v1/readyz -> probe_readiness returns None"
    );
    assert_eq!(
        probe_mcp_readiness(&client, &mcp_url, Duration::from_secs(2)).await,
        ProbeOutcome::Ready
    );
    assert!(probe_mcp_health(&client, &mcp_url, Duration::from_secs(2)).await);
    let _ = stop.send(());
}

#[tokio::test]
async fn probe_mcp_readiness_falls_back_to_sidecar_healthz() {
    let app = axum::Router::new().route("/healthz", axum::routing::get(|| async { "ok" }));
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    assert_eq!(
        probe_mcp_readiness(&client, &mcp_url, Duration::from_secs(2)).await,
        ProbeOutcome::Ready
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn probe_mcp_readiness_returns_unreachable_when_nothing_answers() {
    let app = axum::Router::new();
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    assert_eq!(
        probe_mcp_readiness(&client, &mcp_url, Duration::from_secs(2)).await,
        ProbeOutcome::Unreachable
    );
    assert!(!probe_mcp_health(&client, &mcp_url, Duration::from_secs(2)).await);
    let _ = stop.send(());
}

// ── #4209 integration tests: the probe must explain itself ─────────

#[tokio::test]
async fn detailed_probe_names_the_url_when_nothing_listens() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mcp_url = format!("http://127.0.0.1:{port}/mcp");

    let client = reqwest::Client::new();
    let result = probe_mcp_readiness_detailed(&client, &mcp_url, Duration::from_secs(2)).await;
    assert_eq!(result.outcome, ProbeOutcome::Unreachable);
    assert!(result.report.is_none(), "no readiness surface -> no report");

    let failure = result
        .failure
        .expect("#4209: unreachable probes must carry a reason");
    assert_eq!(failure.kind, "unreachable");
    assert_eq!(
        failure.probed_url,
        format!("http://127.0.0.1:{port}/v1/readyz")
    );
    assert!(
        failure.message.contains("/v1/readyz"),
        "the message must name the URL that failed, got: {}",
        failure.message
    );
}

#[tokio::test]
async fn detailed_probe_flags_a_readyz_that_is_not_a_readiness_endpoint() {
    // The failure mode reported in #4209: the endpoint answers, but not at the
    // path the gateway probes. A bare "probes failed" message hid the fact that
    // the URL itself was wrong.
    let app = axum::Router::new();
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let result = probe_mcp_readiness_detailed(&client, &mcp_url, Duration::from_secs(2)).await;
    assert_eq!(result.outcome, ProbeOutcome::Unreachable);

    let failure = result
        .failure
        .expect("#4209: a non-readiness answer must be reported, not swallowed");
    assert_eq!(failure.kind, "no-readiness-surface");
    assert_eq!(
        failure.probed_url,
        readyz_url_from_mcp_url(&mcp_url),
        "the failure must name the exact URL that was probed"
    );
    assert!(
        failure.message.contains("HTTP 404"),
        "the message must carry the HTTP status, got: {}",
        failure.message
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn detailed_probe_flags_a_non_report_readyz_body() {
    let app = axum::Router::new().route(
        "/v1/readyz",
        axum::routing::get(|| async { axum::Json(json!({"unexpected": "shape"})) }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let result = probe_mcp_readiness_detailed(&client, &mcp_url, Duration::from_secs(2)).await;
    assert_eq!(result.outcome, ProbeOutcome::Unreachable);

    let failure = result
        .failure
        .expect("an unparseable readyz body must be reported, not swallowed");
    assert_eq!(failure.kind, "unparseable-readiness");
    assert_eq!(
        failure.probed_url,
        readyz_url_from_mcp_url(&mcp_url),
        "the failure must name the exact URL that was probed"
    );
    assert!(
        failure.message.contains("HTTP 200"),
        "the message must carry the HTTP status, got: {}",
        failure.message
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn detailed_probe_carries_no_failure_when_ready() {
    let app = axum::Router::new().route(
        "/v1/readyz",
        axum::routing::get(|| async {
            axum::Json(json!({
                "process": true,
                "dispatcher": true,
                "dcc": true,
                "skill_catalog": true,
            }))
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let result = probe_mcp_readiness_detailed(&client, &mcp_url, Duration::from_secs(2)).await;
    assert_eq!(result.outcome, ProbeOutcome::Ready);
    assert!(result.failure.is_none(), "a green report explains itself");
    let _ = stop.send(());
}

#[tokio::test]
async fn call_backend_refuses_forward_while_backend_is_booting() {
    let hit = Arc::new(AtomicBool::new(false));
    let hit_clone = hit.clone();
    let app = axum::Router::new()
        .route(
            "/v1/readyz",
            axum::routing::get(|| async {
                (
                    axum::http::StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(json!({
                        "process": true,
                        "dispatcher": false,
                        "dcc": false,
                    })),
                )
            }),
        )
        .route(
            "/mcp",
            axum::routing::post(move || {
                let hit = hit_clone.clone();
                async move {
                    hit.store(true, Ordering::SeqCst);
                    axum::Json(json!({"jsonrpc":"2.0","id":"gw-x","result":{}}))
                }
            }),
        );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let err = call_backend(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        "tools/list",
        None,
        None,
        Duration::from_secs(2),
    )
    .await
    .expect_err("booting backend must surface an error");
    assert!(
        err.contains("backend not ready") && err.contains("/v1/readyz"),
        "expected booting diagnostic, got: {err}"
    );
    assert!(
        !hit.load(Ordering::SeqCst),
        "call_backend must not post to /mcp while backend is red"
    );

    call_backend_with_observability(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        BackendJsonRpcCallRequest {
            method: "tools/call",
            params: Some(json!({"name": "jobs_get_status", "arguments": {"job_id": "job-1"}})),
            request_id: Some("gw-x".into()),
            require_ready: false,
            trace_context: None,
            traffic_capture: None,
            timeout: Duration::from_secs(2),
        },
    )
    .await
    .expect("job polling may bypass transient readiness");
    assert!(hit.load(Ordering::SeqCst), "job polling must reach /mcp");
    let _ = stop.send(());
}

// ── #732 / #818 integration tests: REST resource/prompt helpers ──────

#[tokio::test]
async fn try_fetch_resources_returns_backend_resources() {
    let app = rest_backend_router();
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let resources = try_fetch_resources(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        Duration::from_secs(2),
    )
    .await
    .expect("GET /v1/resources must succeed");
    assert_eq!(resources.len(), 2);
    assert_eq!(resources[0]["uri"], json!("scene://current"));
    assert_eq!(resources[1]["mimeType"], json!("image/png"));
    let _ = stop.send(());
}

#[tokio::test]
async fn fetch_resources_returns_empty_on_error() {
    let app = axum::Router::new().route(
        "/health",
        axum::routing::get(|| async { axum::Json(json!({"ok": true})) }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let resources = fetch_resources(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        Duration::from_secs(2),
    )
    .await;
    assert!(
        resources.is_empty(),
        "fetch_resources must fail-soft to an empty vector"
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn read_resource_preserves_blob_bytes() {
    const BLOB_B64: &str = "aGVsbG8sIHdvcmxkIQ==";
    let app = rest_backend_router();
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    let result = read_resource(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        "capture://current_window",
        Duration::from_secs(2),
    )
    .await
    .expect("GET /v1/resources/{uri} must succeed");
    let content = &result["contents"][0];
    assert_eq!(content["mimeType"], json!("image/png"));
    assert_eq!(content["blob"], json!(BLOB_B64));
    let _ = stop.send(());
}

#[tokio::test]
async fn forward_tools_call_propagates_trace_context_headers() {
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<(
        String,
        String,
        String,
        String,
    )>::new()));
    let seen_clone = seen.clone();
    let app = axum::Router::new().route(
        "/v1/call",
        axum::routing::post(move |headers: axum::http::HeaderMap| {
            let seen = seen_clone.clone();
            async move {
                let header = |name| {
                    headers
                        .get(name)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string()
                };
                seen.lock().push((
                    header("x-request-id"),
                    header("x-dcc-mcp-parent-request-id"),
                    header("traceparent"),
                    header("tracestate"),
                ));
                axum::Json(json!({"success": true, "request_id": "req-forward"}))
            }
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;
    let trace_context = crate::gateway::admin::trace::TraceContext {
        trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
        request_id: "req-forward".into(),
        span_id: Some("00f067aa0ba902b7".into()),
        parent_span_id: None,
        parent_request_id: Some("req-parent".into()),
        trace_flags: Some("01".into()),
        trace_state: Some("vendor=value".into()),
        trace_id_generated: false,
    };

    forward_tools_call(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        ForwardToolsCallRequest {
            tool_name: "maya.render",
            arguments: Some(json!({})),
            meta: None,
            request_id: None,
            trace_context: Some(&trace_context),
            traffic_capture: None,
            timeout: Duration::from_secs(2),
        },
    )
    .await
    .expect("forward should succeed");

    let seen = seen.lock();
    assert_eq!(seen[0].0, "req-forward");
    assert_eq!(seen[0].1, "req-parent");
    assert_eq!(
        seen[0].2,
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
    );
    assert_eq!(seen[0].3, "vendor=value");
    let _ = stop.send(());
}

#[tokio::test]
async fn forward_tools_call_rejects_a_stale_response_request_id() {
    let app = axum::Router::new().route(
        "/v1/call",
        axum::routing::post(|| async {
            axum::Json(json!({
                "success": true,
                "request_id": "previous-call"
            }))
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let error = forward_tools_call(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        ForwardToolsCallRequest {
            tool_name: "maya.render",
            arguments: Some(json!({})),
            meta: None,
            request_id: Some("current-call".into()),
            trace_context: None,
            traffic_capture: None,
            timeout: Duration::from_secs(2),
        },
    )
    .await
    .expect_err("a stale backend REST response must fail closed");

    assert!(
        error.contains("transport desync"),
        "unexpected error: {error}"
    );
    assert!(error.contains("current-call"));
    assert!(error.contains("previous-call"));
    let _ = stop.send(());
}

#[tokio::test]
async fn forward_tools_call_rejects_a_stale_error_response_request_id() {
    let app = axum::Router::new().route(
        "/v1/call",
        axum::routing::post(|| async {
            (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(json!({
                    "success": false,
                    "request_id": "previous-call",
                    "error": {"kind": "invalid-arguments", "message": "bad input"}
                })),
            )
        }),
    );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let error = forward_tools_call(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        ForwardToolsCallRequest {
            tool_name: "maya.render",
            arguments: Some(json!({})),
            meta: None,
            request_id: Some("current-call".into()),
            trace_context: None,
            traffic_capture: None,
            timeout: Duration::from_secs(2),
        },
    )
    .await
    .expect_err("a stale backend REST error must fail closed before status handling");

    assert!(
        error.contains("transport desync"),
        "unexpected error: {error}"
    );
    assert!(error.contains("current-call"));
    assert!(error.contains("previous-call"));
    let _ = stop.send(());
}

#[tokio::test]
async fn call_backend_with_observability_propagates_trace_and_captures_traffic() {
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<(
        String,
        String,
        String,
        String,
    )>::new()));
    let seen_clone = seen.clone();
    let app = axum::Router::new()
        .route(
            "/health",
            axum::routing::get(|| async { axum::Json(json!({"ok": true})) }),
        )
        .route(
            "/mcp",
            axum::routing::post(move |headers: axum::http::HeaderMap, body: axum::Json<Value>| {
                let seen = seen_clone.clone();
                async move {
                    let header = |name| {
                        headers
                            .get(name)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string()
                    };
                    seen.lock().push((
                        header("x-request-id"),
                        header("x-dcc-mcp-parent-request-id"),
                        header("traceparent"),
                        header("tracestate"),
                    ));
                    let id = body.get("id").cloned().unwrap_or(Value::Null);
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"content": [{"type": "text", "text": "ok"}], "isError": false}
                    }))
                }
            }),
        );
    let (mcp_url, stop) = spawn_fake_backend(app).await;
    let trace_context = crate::gateway::admin::trace::TraceContext {
        trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
        request_id: "req-jsonrpc".into(),
        span_id: Some("00f067aa0ba902b7".into()),
        parent_span_id: None,
        parent_request_id: Some("req-parent".into()),
        trace_flags: Some("01".into()),
        trace_state: Some("vendor=value".into()),
        trace_id_generated: false,
    };
    let dir = tempfile::tempdir().unwrap();
    let capture =
        crate::gateway::traffic::TrafficCapture::with_jsonl_sink(dir.path().join("traffic.jsonl"))
            .unwrap();

    call_backend_with_observability(
        &reqwest::Client::new(),
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        BackendJsonRpcCallRequest {
            method: "tools/call",
            params: Some(json!({"name": "maya_primitives__create_sphere", "arguments": {}})),
            request_id: Some("req-jsonrpc".into()),
            require_ready: true,
            trace_context: Some(&trace_context),
            traffic_capture: Some(&capture),
            timeout: Duration::from_secs(2),
        },
    )
    .await
    .expect("JSON-RPC backend call should succeed");

    let seen = seen.lock();
    assert_eq!(seen[0].0, "req-jsonrpc");
    assert_eq!(seen[0].1, "req-parent");
    assert_eq!(
        seen[0].2,
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
    );
    assert_eq!(seen[0].3, "vendor=value");

    let snapshot = capture.governance_snapshot();
    let captured: Vec<_> = snapshot
        .recent_decisions
        .iter()
        .filter(|decision| decision.outcome == "captured")
        .collect();
    assert_eq!(
        captured.len(),
        2,
        "request and response frames are captured"
    );
    assert!(
        captured
            .iter()
            .any(|decision| decision.leg == "gateway_to_adapter"
                && decision.mcp_method.as_deref() == Some("tools/call")
                && decision.request_id.as_deref() == Some("req-jsonrpc"))
    );
    assert!(
        captured
            .iter()
            .any(|decision| decision.leg == "adapter_to_gateway"
                && decision.mcp_method.as_deref() == Some("tools/call")
                && decision.trace_id.as_deref() == Some("4bf92f3577b34da6a3ce929d0e0e4736"))
    );
    let _ = stop.send(());
}

#[tokio::test]
async fn subscribe_resource_forwards_subscribe_and_unsubscribe_methods() {
    let hits = Arc::new(parking_lot::Mutex::new(
        Vec::<(String, Option<String>)>::new(),
    ));
    let hits_clone = hits.clone();
    let app = axum::Router::new()
        .route(
            "/health",
            axum::routing::get(|| async { axum::Json(json!({"ok": true})) }),
        )
        .route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, body: axum::Json<Value>| {
                    let hits = hits_clone.clone();
                    async move {
                        let method = body
                            .get("method")
                            .and_then(|m| m.as_str())
                            .unwrap_or("")
                            .to_owned();
                        let session = headers
                            .get("mcp-session-id")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        hits.lock().push((method, session));
                        axum::Json(json!({
                            "jsonrpc": "2.0",
                            "id": body.get("id").cloned().unwrap_or(json!("gw-test")),
                            "result": {}
                        }))
                    }
                },
            ),
        );
    let (mcp_url, stop) = spawn_fake_backend(app).await;

    let client = reqwest::Client::new();
    subscribe_resource(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        "scene://current",
        true,
        "gw-sub-abc123",
        Duration::from_secs(2),
    )
    .await
    .expect("subscribe must succeed");
    subscribe_resource(
        &client,
        &crate::gateway::resilience::GatewayResilienceState::default(),
        &mcp_url,
        "scene://current",
        false,
        "gw-sub-abc123",
        Duration::from_secs(2),
    )
    .await
    .expect("unsubscribe must succeed");

    let recorded = hits.lock().clone();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].0, "resources/subscribe");
    assert_eq!(recorded[1].0, "resources/unsubscribe");
    assert_eq!(
        recorded[0].1.as_deref(),
        Some("gw-sub-abc123"),
        "Mcp-Session-Id must be forwarded on subscribe",
    );
    assert_eq!(
        recorded[1].1.as_deref(),
        Some("gw-sub-abc123"),
        "Mcp-Session-Id must be forwarded on unsubscribe",
    );
    let _ = stop.send(());
}

#[test]
fn rest_base_from_mcp_url_strips_mcp_suffix() {
    assert_eq!(
        rest_base_from_mcp_url("http://127.0.0.1:64954/mcp"),
        "http://127.0.0.1:64954"
    );
    assert_eq!(
        rest_base_from_mcp_url("http://127.0.0.1:64954/mcp/"),
        "http://127.0.0.1:64954"
    );
    assert_eq!(
        rest_base_from_mcp_url("http://127.0.0.1:64954"),
        "http://127.0.0.1:64954"
    );
}

#[test]
fn percent_encode_uri_encodes_colons_and_slashes() {
    use super::http::percent_encode_uri;
    let encoded = percent_encode_uri("capture://current_window");
    assert!(!encoded.contains(':'), "colon must be encoded");
    assert!(!encoded.contains('/'), "slash must be encoded");
    assert!(encoded.contains('%'), "must have percent-encoded chars");
}

#[tokio::test]
async fn complete_argument_is_isolated_from_shared_circuit_breaker() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(move |axum::Json(req): axum::Json<Value>| {
            let hits_srv = hits_srv.clone();
            async move {
                let n = hits_srv.fetch_add(1, Ordering::Relaxed);
                if n < 3 {
                    return (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(json!({"error": "completion boom"})),
                    );
                }
                (
                    axum::http::StatusCode::OK,
                    axum::Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "error": {
                            "code": dcc_mcp_jsonrpc::error_codes::METHOD_NOT_FOUND,
                            "message": "Method not found"
                        }
                    })),
                )
            }
        }),
    );

    let (mcp_url, stop) = spawn_fake_backend(app).await;
    let circuit_key = rest_base_from_mcp_url(&mcp_url);
    let resilience =
        crate::gateway::resilience::GatewayResilienceState::new(0, 2, Duration::from_secs(30));
    let client = reqwest::Client::new();
    let params = json!({
        "ref": {"type": "ref/prompt", "name": "review"},
        "argument": {"name": "skill", "value": ""}
    });

    // Repeated 5xx completion errors must not trip the shared business breaker.
    for _ in 0..3 {
        let err = complete_argument(
            &client,
            &resilience,
            &mcp_url,
            params.clone(),
            Duration::from_secs(2),
        )
        .await
        .expect_err("expected HTTP 500 error");
        assert!(matches!(err, BackendCallError::Http { .. }), "got {err:?}");
        assert!(
            !resilience.circuits().is_open(&circuit_key),
            "completion failure must not open shared circuit breaker"
        );
    }

    // Record one real business failure (threshold = 2), then receive an
    // expected -32601 from completion/complete. The -32601 must not reset the
    // failure counter, so one more real failure must open the breaker.
    resilience.circuits().on_transport_failure(&circuit_key);
    assert!(!resilience.circuits().is_open(&circuit_key));
    let method_err = complete_argument(
        &client,
        &resilience,
        &mcp_url,
        params.clone(),
        Duration::from_secs(2),
    )
    .await
    .expect_err("expected -32601 error");
    assert!(
        matches!(
            method_err,
            BackendCallError::Backend { code, .. }
                if code == dcc_mcp_jsonrpc::error_codes::METHOD_NOT_FOUND
        ),
        "got {method_err:?}"
    );
    assert!(!resilience.circuits().is_open(&circuit_key));
    resilience.circuits().on_transport_failure(&circuit_key);
    assert!(
        resilience.circuits().is_open(&circuit_key),
        "expected -32601 from completion/complete must not clear shared failure count"
    );

    // Once the shared business breaker IS open, completion/complete must
    // short-circuit without issuing a network request to the degraded backend.
    let hits_before_open = hits.load(Ordering::Relaxed);
    let open_err = complete_argument(
        &client,
        &resilience,
        &mcp_url,
        params,
        Duration::from_secs(2),
    )
    .await
    .expect_err("expected short-circuit when circuit breaker is open");
    assert!(
        matches!(
            &open_err,
            BackendCallError::Transport { reason, .. } if reason.contains("circuit breaker open")
        ),
        "got {open_err:?}"
    );
    assert_eq!(
        hits.load(Ordering::Relaxed),
        hits_before_open,
        "completion/complete must not hit backend while shared circuit breaker is open"
    );

    let _ = stop.send(());
}
