use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use dcc_mcp_host_rpc::{
    HostRpcClient, QtServerClient, StubHostRpcClient, UnavailableHostRpcClient,
};
use dcc_mcp_jsonrpc::{CallToolResult, ToolContent};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::*;

#[test]
fn configured_persistence_is_unavailable_in_dispatch_only_sidecar() {
    let health = sidecar_job_persistence_health(true);
    assert_eq!(health["state"], "unavailable");
    assert_eq!(health["last_error_kind"], "feature_disabled");
}

async fn connected_stub_client() -> Box<dyn HostRpcClient> {
    let mut client = StubHostRpcClient::new();
    client
        .connect("stub://localhost", Duration::from_millis(10))
        .await
        .expect("connect stub client");
    Box::new(client)
}

async fn fresh_listener() -> SidecarMcpListenerHandle {
    let client = connected_stub_client().await;
    let state = SidecarMcpState::new(client, "test-0.0.0");
    spawn_listener(state, "127.0.0.1", 0)
        .await
        .expect("spawn_listener")
}

async fn post_mcp(url: &str, body: Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(url)
        .json(&body)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .expect("POST /mcp")
}

fn assert_call_tool_result_payload(body: &Value, expected_is_error: bool) -> Value {
    let result_value = body
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("expected JSON-RPC result field: {body}"));
    let parsed: CallToolResult = serde_json::from_value(result_value)
        .unwrap_or_else(|err| panic!("expected MCP CallToolResult ({err}): {body}"));
    assert_eq!(
        parsed.is_error, expected_is_error,
        "unexpected CallToolResult.isError: {body}"
    );
    let structured = parsed
        .structured_content
        .clone()
        .unwrap_or_else(|| panic!("expected structuredContent: {body}"));
    assert_eq!(
        parsed.content.len(),
        1,
        "expected single text content entry: {body}"
    );
    match &parsed.content[0] {
        ToolContent::Text { text } => {
            let decoded: Value = serde_json::from_str(text)
                .unwrap_or_else(|err| panic!("content[0].text must be JSON ({err}): {text}"));
            assert_eq!(
                decoded, structured,
                "content[0].text and structuredContent must match: {body}"
            );
        }
        other => panic!("expected text content item, got {other:?}"),
    }
    structured
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qtserver_sidecar_skips_late_responses_and_returns_the_fast_call_result() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let qt_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake Qt server");
    let qt_port = qt_listener.local_addr().expect("Qt server address").port();
    let (slow_frame_tx, slow_frame_rx) = oneshot::channel();
    let (slow_response_release_tx, slow_response_release_rx) = oneshot::channel();
    let fake_host = tokio::spawn(async move {
        let (stream, _) = qt_listener.accept().await.expect("accept sidecar");
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        let mut slow_line = String::new();
        reader
            .read_line(&mut slow_line)
            .await
            .expect("read slow call");
        let slow_request: Value = serde_json::from_str(&slow_line).expect("slow call JSON");
        assert_eq!(slow_request["id"], "sidecar-slow");
        assert_eq!(
            slow_request["params"]["action"],
            "3dsmax_scripting__execute_maxscript"
        );
        let _ = slow_frame_tx.send(());
        let _ = slow_response_release_rx.await;
        write_half
            .write_all(
                br#"{"jsonrpc":"2.0","id":"sidecar-slow","result":{"marker":"ALPHA"}}
"#,
            )
            .await
            .expect("write slow response");
        write_half.flush().await.expect("flush slow response");

        let mut fast_line = String::new();
        reader
            .read_line(&mut fast_line)
            .await
            .expect("read fast call");
        let fast_request: Value = serde_json::from_str(&fast_line).expect("fast call JSON");
        assert_eq!(fast_request["id"], "sidecar-fast");
        // Emit another late response to the abandoned slow call, then keep
        // the connection open and answer the fast call with its own result.
        // Skipping stale lines must end in a successful round-trip, not a
        // transport error or a dead host.
        write_half
            .write_all(
                br#"{"jsonrpc":"2.0","id":"sidecar-slow","result":{"marker":"ALPHA"}}
"#,
            )
            .await
            .expect("write stale response");
        write_half
            .write_all(
                br#"{"jsonrpc":"2.0","id":"sidecar-fast","result":{"marker":"BRAVO"}}
"#,
            )
            .await
            .expect("write matching fast response");
        write_half.flush().await.expect("flush responses");
        // Hold the socket open until the sidecar has consumed both lines.
        tokio::time::sleep(Duration::from_millis(200)).await;
    });

    let mut qt_client = QtServerClient::new();
    qt_client
        .connect(
            &format!("qtserver://127.0.0.1:{qt_port}"),
            Duration::from_secs(1),
        )
        .await
        .expect("connect sidecar to fake Qt server");
    let sidecar = spawn_listener(
        SidecarMcpState::new(Box::new(qt_client), "test-0.0.0"),
        "127.0.0.1",
        0,
    )
    .await
    .expect("spawn sidecar MCP listener");
    let client = reqwest::Client::new();

    let slow_client = client.clone();
    let slow_mcp_url = sidecar.mcp_url.clone();
    let slow_request = tokio::spawn(async move {
        slow_client
            .post(slow_mcp_url)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": "sidecar-slow",
                "method": "tools/call",
                "params": {
                    "name": "3dsmax_scripting__execute_maxscript",
                    "arguments": {"script": "\"ALPHA\"", "confirm_execution": true}
                }
            }))
            .timeout(Duration::from_secs(1))
            .send()
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), slow_frame_rx)
        .await
        .expect("slow request must reach the fake Qt host before its timeout")
        .expect("slow frame signal");
    let slow = slow_request
        .await
        .expect("slow HTTP request task")
        .expect_err("slow sidecar call must exceed the client timeout");
    assert!(slow.is_timeout(), "expected client timeout, got {slow}");
    let _ = slow_response_release_tx.send(());

    let fast: Value = client
        .post(&sidecar.mcp_url)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": "sidecar-fast",
            "method": "tools/call",
            "params": {
                "name": "3dsmax_scripting__execute_maxscript",
                "arguments": {"script": "\"BRAVO\"", "confirm_execution": true}
            }
        }))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("fast sidecar response")
        .json()
        .await
        .expect("fast sidecar response JSON");

    assert_eq!(fast["id"], "sidecar-fast");
    assert!(
        fast.get("error").is_none(),
        "fast call must receive its own result, got error: {fast}"
    );
    let fast_payload = assert_call_tool_result_payload(&fast, false);
    assert_eq!(fast_payload["marker"], "BRAVO", "{fast}");

    fake_host.await.expect("fake Qt host task");
    sidecar.shutdown().await;
}

#[derive(Clone)]
enum FeedbackGatewayMode {
    Echo,
    Stale,
    InvalidReceipt,
    Rejected,
}

#[derive(Clone)]
struct FeedbackGatewayState {
    received: Arc<StdMutex<Vec<Value>>>,
    mode: FeedbackGatewayMode,
}

struct FeedbackGatewayFixture {
    endpoint: String,
    received: Arc<StdMutex<Vec<Value>>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for FeedbackGatewayFixture {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn feedback_gateway_handler(
    State(state): State<FeedbackGatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    state.received.lock().expect("feedback capture").push(body);
    let request_id = match state.mode {
        FeedbackGatewayMode::Echo
        | FeedbackGatewayMode::InvalidReceipt
        | FeedbackGatewayMode::Rejected => headers
            .get("x-request-id")
            .cloned()
            .expect("forwarder must send X-Request-ID"),
        FeedbackGatewayMode::Stale => HeaderValue::from_static("previous-request"),
    };
    let (status, ok, success, feedback_id, error) = match state.mode {
        FeedbackGatewayMode::InvalidReceipt => (
            StatusCode::CREATED,
            false,
            true,
            "not-a-feedback-uuid",
            Value::Null,
        ),
        FeedbackGatewayMode::Rejected => (
            StatusCode::BAD_REQUEST,
            false,
            false,
            "",
            json!({"kind": "invalid-feedback", "message": "intent must not be empty"}),
        ),
        FeedbackGatewayMode::Echo | FeedbackGatewayMode::Stale => (
            StatusCode::CREATED,
            true,
            true,
            "11111111-1111-4111-8111-111111111111",
            Value::Null,
        ),
    };
    let mut response = (
        status,
        Json(json!({
            "ok": ok,
            "success": success,
            "feedback_id": feedback_id,
            "recorded_at": "2026-08-24T00:00:00.000Z",
            "event_resource_uri": "resources://gateway/events",
            "error": error,
        })),
    )
        .into_response();
    response.headers_mut().insert("x-request-id", request_id);
    response
}

async fn spawn_feedback_gateway(mode: FeedbackGatewayMode) -> FeedbackGatewayFixture {
    let received = Arc::new(StdMutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/feedback", post(feedback_gateway_handler))
        .with_state(FeedbackGatewayState {
            received: received.clone(),
            mode,
        });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind feedback fixture");
    let address = listener.local_addr().expect("feedback fixture address");
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
            .expect("serve feedback fixture");
    });
    FeedbackGatewayFixture {
        endpoint: format!("http://{address}/v1/feedback"),
        received,
        shutdown: Some(shutdown_tx),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn healthz_responds_ok() {
    let handle = fresh_listener().await;
    let response = reqwest::Client::new()
        .get(format!("http://{}/healthz", handle.bind_addr))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("GET /healthz");
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "ok");
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_aliases_support_gateway_probes() {
    let handle = fresh_listener().await;
    let client = reqwest::Client::new();

    let health: Value = client
        .get(format!("http://{}/health", handle.bind_addr))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("GET /health")
        .json()
        .await
        .expect("parse /health");
    assert_eq!(health["ok"], true);

    let healthz: Value = client
        .get(format!("http://{}/v1/healthz", handle.bind_addr))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("GET /v1/healthz")
        .json()
        .await
        .expect("parse /v1/healthz");
    assert_eq!(healthz["ok"], true);

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readyz_reports_fully_ready() {
    let handle = fresh_listener().await;
    let response = reqwest::Client::new()
        .get(format!("http://{}/v1/readyz", handle.bind_addr))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("GET /v1/readyz");
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.expect("parse /v1/readyz");

    assert_eq!(body["process"], true);
    assert_eq!(body["dispatcher"], true);
    assert_eq!(body["dcc"], true);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readyz_reports_dispatcher_unavailable() {
    let client: Box<dyn HostRpcClient> = Box::new(UnavailableHostRpcClient::new(
        "host-rpc connect to `qtserver://127.0.0.1:1` failed",
    ));
    let state = SidecarMcpState::new(client, "test-0.0.0");
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let response = reqwest::Client::new()
        .get(format!("http://{}/v1/readyz", handle.bind_addr))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("GET /v1/readyz");
    assert_eq!(response.status().as_u16(), 503);
    let body: Value = response.json().await.expect("parse /v1/readyz");

    assert_eq!(body["process"], true);
    assert_eq!(body["dispatcher"], false);
    assert_eq!(body["dcc"], false);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn initialize_returns_negotiated_protocol_version() {
    let handle = fresh_listener().await;
    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-03-26"}
        }),
    )
    .await
    .json()
    .await
    .expect("parse JSON");

    assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(body["result"]["serverInfo"]["name"], SIDECAR_SERVER_NAME);
    assert_eq!(body["result"]["serverInfo"]["version"], "test-0.0.0");
    // tools.listChanged: false - we intentionally don't promise
    // discovery here; gateway is the discovery surface.
    assert_eq!(
        body["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn initialize_unknown_protocol_falls_back_to_latest_supported_version() {
    let handle = fresh_listener().await;
    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": 2,
            "method": "initialize",
            "params": {"protocolVersion": "2099-01-01"}
        }),
    )
    .await
    .json()
    .await
    .expect("parse JSON");

    assert_eq!(body["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ping_echoes_empty_result() {
    let handle = fresh_listener().await;
    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
    )
    .await
    .json()
    .await
    .expect("parse JSON");

    assert_eq!(body["id"], 2);
    assert!(body["result"].is_object());
    assert_eq!(body["result"].as_object().unwrap().len(), 0);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tools_call_routes_through_host_rpc_client() {
    // StubHostRpcClient::call always returns transport("stub client")
    // and records the action slug - so we can assert the listener
    // forwarded the right slug to the client.
    let stub = Arc::new(StubHostRpcClient::new());
    let stub_for_state: Box<dyn HostRpcClient> = Box::new(StubHostRpcClient::new());
    // We can't share Arc<StubHostRpcClient> directly because the
    // listener owns its own copy via Box<dyn>. So we make a
    // separate stub and verify via the response error instead -
    // the wire path is what we want to pin.
    drop(stub);

    let state = SidecarMcpState::new(stub_for_state, "test");
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": "req-1",
            "method": "tools/call",
            "params": {
                "name": "maya_primitives__create_sphere",
                "arguments": {"radius": 1.0}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse JSON");

    // Stub client returns TransportError("stub client") - that
    // travels through our error envelope into the JSON-RPC error
    // structure. Pin the wire shape.
    assert_eq!(body["id"], "req-1");
    assert!(
        body["error"].is_object(),
        "tools/call against stub must produce JSON-RPC error envelope: {body}"
    );
    assert_eq!(body["error"]["code"], -32000);
    assert_eq!(body["error"]["message"], "transport-error");
    assert_eq!(body["error"]["data"]["kind"], "transport-error");
    assert!(
        body["error"]["data"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("stub client"),
        "data.message should propagate the transport error: {body}"
    );

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feedback_tool_forwards_through_gateway_without_host_rpc() {
    for (dcc_type, instance_id) in [
        ("maya", "aaaaaaaa-0000-0000-0000-000000000001"),
        ("3dsmax", "bbbbbbbb-0000-0000-0000-000000000002"),
    ] {
        let gateway = spawn_feedback_gateway(FeedbackGatewayMode::Echo).await;
        let state = SidecarMcpState::new(Box::new(StubHostRpcClient::new()), "test").with_feedback(
            SidecarFeedbackForwarder::new(dcc_type, instance_id, Some(gateway.endpoint.clone())),
        );
        let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

        let body: Value = post_mcp(
            &handle.mcp_url,
            json!({
                "jsonrpc": "2.0", "id": format!("feedback-{dcc_type}"),
                "method": "tools/call",
                "params": {
                    "name": "dcc_feedback__report",
                    "arguments": {
                        "tool_name": "scene.save",
                        "intent": "Save the scene",
                        "attempt": "Called the advertised tool",
                        "blocker": "The host dispatcher rejected the action",
                        "severity": "blocked",
                        "dcc_type": "caller-must-not-control-this",
                        "instance_id": "caller-must-not-control-this",
                        "request_id": "failed-request-42",
                        "job_id": "failed-job-42"
                    }
                }
            }),
        )
        .await
        .json()
        .await
        .expect("parse feedback response");

        let payload = assert_call_tool_result_payload(&body, false);
        assert_eq!(payload["success"], true, "{body}");
        assert_eq!(
            payload["context"]["feedback_id"],
            "11111111-1111-4111-8111-111111111111"
        );
        assert_eq!(
            payload["context"]["event_resource_uri"],
            "resources://gateway/events"
        );
        let reports = gateway.received.lock().expect("feedback capture");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["dcc_type"], dcc_type);
        assert_eq!(reports[0]["instance_id"], instance_id);
        assert_eq!(reports[0]["request_id"], "failed-request-42");
        assert_eq!(reports[0]["job_id"], "failed-job-42");
        drop(reports);
        handle.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feedback_tool_fails_closed_when_gateway_is_not_configured() {
    let state = SidecarMcpState::new(Box::new(StubHostRpcClient::new()), "test").with_feedback(
        SidecarFeedbackForwarder::new("maya", "aaaaaaaa-0000-0000-0000-000000000001", None),
    );
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": "feedback-disabled",
            "method": "tools/call",
            "params": {
                "name": "dcc_feedback__report",
                "arguments": {
                    "tool_name": "scene.save",
                    "intent": "Save the scene",
                    "blocker": "Gateway is disabled",
                    "severity": "blocked"
                }
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse feedback response");

    let payload = assert_call_tool_result_payload(&body, true);
    assert_eq!(payload["success"], false, "{body}");
    assert_eq!(
        payload["error"], "gateway_feedback_unavailable",
        "the feedback tool must not fall through to the host RPC stub: {body}"
    );
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feedback_tool_rejects_a_stale_gateway_response() {
    let gateway = spawn_feedback_gateway(FeedbackGatewayMode::Stale).await;
    let state = SidecarMcpState::new(Box::new(StubHostRpcClient::new()), "test").with_feedback(
        SidecarFeedbackForwarder::new(
            "3dsmax",
            "bbbbbbbb-0000-0000-0000-000000000002",
            Some(gateway.endpoint.clone()),
        ),
    );
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": "feedback-stale",
            "method": "tools/call",
            "params": {
                "name": "dcc_feedback__report",
                "arguments": {
                    "tool_name": "scene.save",
                    "intent": "Save the scene",
                    "blocker": "The response belongs to another request",
                    "severity": "blocked"
                }
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse feedback response");

    let payload = assert_call_tool_result_payload(&body, true);
    assert_eq!(payload["success"], false, "{body}");
    assert_eq!(payload["error"], "transport_desync");
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feedback_tool_rejects_an_invalid_gateway_receipt() {
    let gateway = spawn_feedback_gateway(FeedbackGatewayMode::InvalidReceipt).await;
    let state = SidecarMcpState::new(Box::new(StubHostRpcClient::new()), "test").with_feedback(
        SidecarFeedbackForwarder::new(
            "maya",
            "aaaaaaaa-0000-0000-0000-000000000001",
            Some(gateway.endpoint.clone()),
        ),
    );
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": "feedback-invalid-receipt",
            "method": "tools/call",
            "params": {
                "name": "dcc_feedback__report",
                "arguments": {
                    "tool_name": "scene.save",
                    "intent": "Save the scene",
                    "blocker": "The receipt violated the gateway contract",
                    "severity": "blocked"
                }
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse feedback response");

    let payload = assert_call_tool_result_payload(&body, true);
    assert_eq!(payload["success"], false, "{body}");
    assert_eq!(payload["error"], "gateway_feedback_invalid_receipt");
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feedback_tool_surfaces_a_correlated_gateway_rejection() {
    let gateway = spawn_feedback_gateway(FeedbackGatewayMode::Rejected).await;
    let state = SidecarMcpState::new(Box::new(StubHostRpcClient::new()), "test").with_feedback(
        SidecarFeedbackForwarder::new(
            "maya",
            "aaaaaaaa-0000-0000-0000-000000000001",
            Some(gateway.endpoint.clone()),
        ),
    );
    let handle = spawn_listener(state, "127.0.0.1", 0).await.expect("spawn");

    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0", "id": "feedback-rejected",
            "method": "tools/call",
            "params": {
                "name": "dcc_feedback__report",
                "arguments": {
                    "tool_name": "scene.save",
                    "intent": "",
                    "blocker": "The report is invalid",
                    "severity": "blocked"
                }
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse feedback response");

    let payload = assert_call_tool_result_payload(&body, true);
    assert_eq!(payload["success"], false, "{body}");
    assert_eq!(payload["error"], "gateway_feedback_rejected");
    assert_eq!(payload["message"], "intent must not be empty");
    assert_eq!(payload["context"]["status_code"], 400);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_method_returns_method_not_found() {
    let handle = fresh_listener().await;
    let body: Value = post_mcp(
        &handle.mcp_url,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
    )
    .await
    .json()
    .await
    .expect("parse JSON");

    assert_eq!(body["error"]["code"], -32601);
    // Hint to the agent that this is not a generic MCP server.
    assert!(body["error"]["data"]["note"].is_string());
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn notification_is_accepted_without_response_body() {
    let handle = fresh_listener().await;
    let response = post_mcp(
        &handle.mcp_url,
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
    )
    .await;
    // Notifications: 202 Accepted, empty body (RFC 8259 §4 / MCP
    // Streamable HTTP). Distinguishes from request responses
    // which always carry id + result|error.
    assert_eq!(response.status(), 202);
    let body = response.text().await.unwrap();
    assert!(
        body.is_empty(),
        "notification body should be empty, got: {body:?}"
    );
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parse_error_carries_jsonrpc_minus_32700() {
    let handle = fresh_listener().await;
    let response = reqwest::Client::new()
        .post(&handle.mcp_url)
        .body("{ not even json")
        .header("content-type", "application/json")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("POST malformed");
    // Servers SHOULD return 200 with a JSON-RPC error envelope
    // for parse errors (per JSON-RPC 2.0 §5.1). Some hosts treat
    // 4xx as transport failure so the envelope path is more
    // diagnosable.
    let body: Value = response.json().await.expect("parse JSON");
    assert_eq!(body["error"]["code"], -32700);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_id_is_echoed_back_in_header() {
    let handle = fresh_listener().await;
    let response = reqwest::Client::new()
        .post(&handle.mcp_url)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
        .header("Mcp-Session-Id", "pinned-session-42")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .expect("POST");
    let echoed = response
        .headers()
        .get("Mcp-Session-Id")
        .expect("server must echo Mcp-Session-Id")
        .to_str()
        .unwrap();
    assert_eq!(echoed, "pinned-session-42");
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_initialize_requests_all_succeed() {
    // Pins the contract from #1009: multiple concurrent MCP
    // clients attaching to the same listener must each get a
    // negotiated `initialize` response without serialization-
    // induced timeouts. The HostRpcClient mutex only matters for
    // `tools/call`; `initialize` should be lock-free.
    let handle = fresh_listener().await;
    let mut handles = Vec::new();
    for client_idx in 0..8 {
        let url = handle.mcp_url.clone();
        handles.push(tokio::spawn(async move {
            post_mcp(
                &url,
                json!({
                    "jsonrpc": "2.0",
                    "id": client_idx,
                    "method": "initialize",
                    "params": {"protocolVersion": MCP_PROTOCOL_VERSION}
                }),
            )
            .await
            .json::<Value>()
            .await
            .expect("parse")
        }));
    }
    for h in handles {
        let body = tokio::time::timeout(Duration::from_secs(2), h)
            .await
            .expect("each initialize must complete within 2s")
            .expect("task did not panic");
        assert_eq!(body["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    }
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_stops_listener_quickly() {
    let handle = fresh_listener().await;
    let addr = handle.bind_addr;
    let start = std::time::Instant::now();
    handle.shutdown().await;
    // Graceful shutdown should be well under the 5s hard cap.
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "shutdown took {:?} - should be sub-second on the happy path",
        start.elapsed()
    );
    // After shutdown the listener should refuse new connections.
    let result = tokio::time::timeout(
        Duration::from_millis(500),
        reqwest::Client::new()
            .get(format!("http://{}/healthz", addr))
            .send(),
    )
    .await;
    match result {
        Ok(Err(_)) => {} // connection refused / closed - expected
        Err(_) => {}     // request timed out - also acceptable
        Ok(Ok(_)) => panic!("listener should not accept after shutdown"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tools_call_wraps_host_rpc_envelopes_as_mcp_call_tool_result() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let qt_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake host RPC");
    let qt_port = qt_listener.local_addr().expect("host RPC addr").port();

    let fake_host = tokio::spawn(async move {
        let (stream, _) = qt_listener.accept().await.expect("accept sidecar");
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        // 1) Maya success bare envelope
        let mut line = String::new();
        reader.read_line(&mut line).await.expect("read maya call");
        let req: Value = serde_json::from_str(&line).expect("maya JSON");
        assert_eq!(req["params"]["action"], "maya_scripting__execute_python");
        let resp = json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "result": {
                "success": true,
                "message": "Executed python",
                "context": {"stdout": "maya-2025"},
                "action": "maya_scripting__execute_python",
                "request_id": req["id"]
            }
        });
        write_half
            .write_all(format!("{resp}\n").as_bytes())
            .await
            .expect("write maya resp");
        write_half.flush().await.expect("flush maya resp");

        // 2) Photoshop business-error bare envelope
        line.clear();
        reader.read_line(&mut line).await.expect("read ps call");
        let req: Value = serde_json::from_str(&line).expect("ps JSON");
        assert_eq!(req["params"]["action"], "photoshop_layers__export_layer");
        let resp = json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "result": {
                "success": false,
                "error": "layer_not_found",
                "message": "Layer 'Hero' does not exist",
                "action": "photoshop_layers__export_layer",
                "request_id": req["id"]
            }
        });
        write_half
            .write_all(format!("{resp}\n").as_bytes())
            .await
            .expect("write ps resp");
        write_half.flush().await.expect("flush ps resp");
    });

    let mut qt_client = QtServerClient::new();
    qt_client
        .connect(
            &format!("qtserver://127.0.0.1:{qt_port}"),
            Duration::from_secs(1),
        )
        .await
        .expect("connect sidecar to fake host");
    let sidecar = spawn_listener(
        SidecarMcpState::new(Box::new(qt_client), "test-0.22.3"),
        "127.0.0.1",
        0,
    )
    .await
    .expect("spawn sidecar");

    let maya_body: Value = post_mcp(
        &sidecar.mcp_url,
        json!({
            "jsonrpc": "2.0",
            "id": "maya-1",
            "method": "tools/call",
            "params": {
                "name": "maya_scripting__execute_python",
                "arguments": {"code": "print('maya-2025')"}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("maya JSON");
    let maya_payload = assert_call_tool_result_payload(&maya_body, false);
    assert_eq!(maya_payload["success"], true);
    assert_eq!(maya_payload["context"]["stdout"], "maya-2025");

    let ps_body: Value = post_mcp(
        &sidecar.mcp_url,
        json!({
            "jsonrpc": "2.0",
            "id": "ps-1",
            "method": "tools/call",
            "params": {
                "name": "photoshop_layers__export_layer",
                "arguments": {"layer": "Hero"}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("ps JSON");
    let ps_payload = assert_call_tool_result_payload(&ps_body, true);
    assert_eq!(ps_payload["success"], false);
    assert_eq!(ps_payload["error"], "layer_not_found");

    fake_host.await.expect("fake host finished");
    sidecar.shutdown().await;
}
