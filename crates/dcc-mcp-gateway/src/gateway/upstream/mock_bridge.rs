//! Mock of the Maya 2027 native MCP bridge, used by unit and integration tests.
//!
//! It reproduces the documented behaviours the federation code must survive:
//!
//! * loopback endpoint at `/mcp`, `Content-Type: application/json` only;
//! * `Authorization: Bearer <token>` required, `401` plus
//!   `WWW-Authenticate: Bearer realm="Maya MCP"` on mismatch;
//! * browser-style `Origin` headers rejected;
//! * `MCP-Protocol-Version` required and restricted to the three supported
//!   revisions;
//! * stateless: no `Mcp-Session-Id` is issued, `initialize`/`tools/list`/
//!   `tools/call` are all plain POSTs;
//! * no SSE stream (`GET /mcp` returns 405), so no `listChanged` notifications;
//! * tool-level read-only vs read-write split, and a script tool that demands a
//!   user-approved `consent_token`, echoing vendor error text verbatim.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::sync::oneshot;

/// Protocol revisions the real bridge accepts.
pub const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2025-06-18", "2025-11-25"];

/// Which tool level the mock is configured with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockToolLevel {
    /// Read-only tools plus the script tool marked not callable.
    ReadOnly,
    /// Read-only tools plus a callable read-write tool.
    ReadWrite,
}

#[derive(Debug, Clone)]
struct MockState {
    token: String,
    level: MockToolLevel,
    tools_calls: Arc<parking_lot::Mutex<Vec<Value>>>,
    initialize_count: Arc<std::sync::atomic::AtomicUsize>,
    tools_list_count: Arc<std::sync::atomic::AtomicUsize>,
    /// Every POST, including ones rejected by the auth/Origin/version guard.
    request_count: Arc<std::sync::atomic::AtomicUsize>,
    /// `readOnlyHint` advertised for `list_scene_objects`.
    scene_list_read_only: Arc<std::sync::atomic::AtomicBool>,
    /// When set, the next `tools/list` builds its response, signals
    /// `tools_list_started`, and waits for `tools_list_release`.
    hold_next_tools_list: Arc<std::sync::atomic::AtomicBool>,
    tools_list_started: Arc<tokio::sync::Notify>,
    tools_list_release: Arc<tokio::sync::Notify>,
    /// When set, every request is answered with HTTP 503.
    reject_all: Arc<std::sync::atomic::AtomicBool>,
    /// When true, `initialize` issues `Mcp-Session-Id`, non-init requests require
    /// it, and `DELETE /mcp` terminates the session.
    stateful: bool,
    active_sessions: Arc<parking_lot::Mutex<std::collections::HashSet<String>>>,
    next_session_seq: Arc<std::sync::atomic::AtomicUsize>,
    delete_count: Arc<std::sync::atomic::AtomicUsize>,
    hold_next_delete: Arc<std::sync::atomic::AtomicBool>,
    delete_started: Arc<tokio::sync::Notify>,
    delete_release: Arc<tokio::sync::Notify>,
    hold_next_init_body: Arc<std::sync::atomic::AtomicBool>,
    init_body_release: Arc<tokio::sync::Notify>,
}

/// Running mock bridge.
pub struct MockBridge {
    /// Full `http://127.0.0.1:<port>/mcp` URL.
    pub url: String,
    /// Bearer token the mock accepts.
    pub token: String,
    shutdown: Option<oneshot::Sender<()>>,
    state: MockState,
}

impl MockBridge {
    /// `Authorization` header value a client should send.
    #[must_use]
    pub fn authorization(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Number of `initialize` requests observed.
    #[must_use]
    pub fn initialize_count(&self) -> usize {
        self.state
            .initialize_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Number of `tools/list` requests observed.
    #[must_use]
    pub fn tools_list_count(&self) -> usize {
        self.state
            .tools_list_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Number of POSTs received, including rejected ones.
    #[must_use]
    pub fn request_count(&self) -> usize {
        self.state
            .request_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Raw `tools/call` params captured by the mock.
    #[must_use]
    pub fn calls(&self) -> Vec<Value> {
        self.state.tools_calls.lock().clone()
    }

    /// Change the `readOnlyHint` the bridge advertises for `list_scene_objects`,
    /// as a vendor update or a user tool-level change would.
    pub fn set_scene_list_read_only(&self, read_only: bool) {
        self.state
            .scene_list_read_only
            .store(read_only, std::sync::atomic::Ordering::SeqCst);
    }

    /// Hold the next `tools/list` response (built from the state at request
    /// time) until [`Self::release_tools_list`].
    pub fn hold_next_tools_list(&self) {
        self.state
            .hold_next_tools_list
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Wait until a held `tools/list` request has been received.
    pub async fn tools_list_held(&self) {
        self.state.tools_list_started.notified().await;
    }

    /// Release the held `tools/list` response.
    pub fn release_tools_list(&self) {
        self.state.tools_list_release.notify_one();
    }

    /// Make every request fail with HTTP 503 (a bridge that is shutting down).
    pub fn set_reject_all(&self, reject: bool) {
        self.state
            .reject_all
            .store(reject, std::sync::atomic::Ordering::SeqCst);
    }

    /// Number of currently active stateful sessions on this mock bridge.
    #[must_use]
    pub fn active_session_count(&self) -> usize {
        self.state.active_sessions.lock().len()
    }

    /// Number of `DELETE /mcp` session-termination requests observed.
    #[must_use]
    pub fn delete_count(&self) -> usize {
        self.state
            .delete_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold the next `DELETE /mcp` response until [`Self::release_delete`].
    pub fn hold_next_delete(&self) {
        self.state
            .hold_next_delete
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Wait until a held `DELETE /mcp` request has been received.
    pub async fn delete_held(&self) {
        self.state.delete_started.notified().await;
    }

    /// Release the held `DELETE /mcp` response.
    pub fn release_delete(&self) {
        self.state.delete_release.notify_one();
    }

    /// Hold the next `initialize` response body (after sending headers, including
    /// `Mcp-Session-Id`) until [`Self::release_initialize_body`].
    pub fn hold_next_initialize_body(&self) {
        self.state
            .hold_next_init_body
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Release the held `initialize` response body.
    pub fn release_initialize_body(&self) {
        self.state.init_body_release.notify_waiters();
    }
}

impl Drop for MockBridge {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

/// Spawn a stateless mock bridge on an ephemeral loopback port.
pub async fn spawn_mock_bridge(token: &str, level: MockToolLevel) -> MockBridge {
    spawn_mock_bridge_inner(token, level, false).await
}

/// Spawn a stateful mock bridge that issues `Mcp-Session-Id` on `initialize`,
/// requires it on subsequent requests, and deletes it on `DELETE /mcp`.
pub async fn spawn_stateful_mock_bridge(token: &str, level: MockToolLevel) -> MockBridge {
    spawn_mock_bridge_inner(token, level, true).await
}

async fn spawn_mock_bridge_inner(token: &str, level: MockToolLevel, stateful: bool) -> MockBridge {
    let state = MockState {
        token: token.to_string(),
        level,
        tools_calls: Arc::new(parking_lot::Mutex::new(Vec::new())),
        initialize_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        tools_list_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        request_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        scene_list_read_only: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        hold_next_tools_list: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        tools_list_started: Arc::new(tokio::sync::Notify::new()),
        tools_list_release: Arc::new(tokio::sync::Notify::new()),
        reject_all: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        stateful,
        active_sessions: Arc::new(parking_lot::Mutex::new(std::collections::HashSet::new())),
        next_session_seq: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
        delete_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        hold_next_delete: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        delete_started: Arc::new(tokio::sync::Notify::new()),
        delete_release: Arc::new(tokio::sync::Notify::new()),
        hold_next_init_body: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        init_body_release: Arc::new(tokio::sync::Notify::new()),
    };
    let app = Router::new()
        .route(
            "/mcp",
            post(handle_post).get(handle_get).delete(handle_delete),
        )
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock bridge");
    let addr = listener.local_addr().expect("mock bridge addr");
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });
    MockBridge {
        url: format!("http://{addr}/mcp"),
        token: token.to_string(),
        shutdown: Some(shutdown_tx),
        state,
    }
}

/// `GET /mcp` — the real bridge offers no SSE stream.
async fn handle_get() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/plain"),
        )],
        "This endpoint offers no SSE stream",
    )
        .into_response()
}

async fn handle_delete(State(state): State<MockState>, headers: HeaderMap) -> Response {
    if !state.stateful {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if let Err(response) = guard_common(&state, &headers) {
        return response;
    }
    state
        .delete_count
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if state
        .hold_next_delete
        .swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        state.delete_started.notify_one();
        state.delete_release.notified().await;
    }
    let Some(sid) = headers
        .get("Mcp-Session-Id")
        .and_then(|value| value.to_str().ok())
    else {
        return (StatusCode::BAD_REQUEST, "missing Mcp-Session-Id").into_response();
    };
    if state.active_sessions.lock().remove(sid) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn handle_post(State(state): State<MockState>, headers: HeaderMap, body: String) -> Response {
    state
        .request_count
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if state.reject_all.load(std::sync::atomic::Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, "bridge is shutting down").into_response();
    }
    if let Err(response) = guard(&state, &headers) {
        return response;
    }
    let request: Value = match serde_json::from_str(&body) {
        Ok(request) => request,
        Err(err) => return json_rpc_error(Value::Null, -32700, &format!("parse error: {err}")),
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if state.stateful && method != "initialize" {
        let valid = headers
            .get("Mcp-Session-Id")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|sid| state.active_sessions.lock().contains(sid));
        if !valid {
            return (StatusCode::NOT_FOUND, "unknown or expired Mcp-Session-Id").into_response();
        }
    }
    match method {
        "initialize" => {
            state
                .initialize_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let requested = request
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            let version = if SUPPORTED_VERSIONS.contains(&requested) {
                requested
            } else {
                "2025-03-26"
            };
            let payload = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {"listChanged": false},
                        "experimental": {"io.modelcontextprotocol/ui": {}}
                    },
                    "serverInfo": {"name": "Maya MCP", "version": "2027.3"}
                }
            });
            let mut response = if state
                .hold_next_init_body
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                let release = Arc::clone(&state.init_body_release);
                let bytes = serde_json::to_vec(&payload).expect("serialize init payload");
                let stream = futures::stream::once(async move {
                    release.notified().await;
                    Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(bytes))
                });
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    axum::body::Body::from_stream(stream),
                )
                    .into_response()
            } else {
                ([(header::CONTENT_TYPE, "application/json")], Json(payload)).into_response()
            };
            if state.stateful {
                let seq = state
                    .next_session_seq
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let sid = format!("mock-session-{seq}");
                state.active_sessions.lock().insert(sid.clone());
                response
                    .headers_mut()
                    .insert("Mcp-Session-Id", sid.parse().expect("valid session header"));
            }
            response
        }
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            state
                .tools_list_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let scene_list_read_only = state
                .scene_list_read_only
                .load(std::sync::atomic::Ordering::SeqCst);
            let response = json_rpc_result(
                id,
                json!({ "tools": tool_definitions(state.level, scene_list_read_only) }),
            );
            if state
                .hold_next_tools_list
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                state.tools_list_started.notify_one();
                state.tools_list_release.notified().await;
            }
            response
        }
        "tools/call" => handle_tool_call(&state, id, &request),
        other => json_rpc_error(id, -32601, &format!("Method not found: {other}")),
    }
}

#[allow(clippy::result_large_err)]
fn guard(state: &MockState, headers: &HeaderMap) -> Result<(), Response> {
    guard_common(state, headers)?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !content_type.starts_with("application/json") {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        )
            .into_response());
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
fn guard_common(state: &MockState, headers: &HeaderMap) -> Result<(), Response> {
    if headers.contains_key(header::ORIGIN) {
        return Err((StatusCode::FORBIDDEN, "Origin not allowed").into_response());
    }
    let version = headers
        .get("mcp-protocol-version")
        .and_then(|value| value.to_str().ok());
    match version {
        Some(version) if SUPPORTED_VERSIONS.contains(&version) => {}
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!(
                    "Unsupported MCP-Protocol-Version: {}",
                    version.unwrap_or("<missing>")
                ),
            )
                .into_response());
        }
    }
    let expected = format!("Bearer {}", state.token);
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if presented != expected {
        // Some bridges echo the rejected credential; the gateway must mask it.
        let api_key = headers
            .get("x-api-key")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let mut response = (
            StatusCode::UNAUTHORIZED,
            format!("Unauthorized: rejected '{presented}' x-api-key={api_key}"),
        )
            .into_response();
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Bearer realm=\"Maya MCP\""),
        );
        return Err(response);
    }
    Ok(())
}

fn tool_definitions(level: MockToolLevel, scene_list_read_only: bool) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "list_scene_objects",
            "description": "List transform nodes in the current Maya scene.",
            "inputSchema": {
                "type": "object",
                "properties": {"filter": {"type": "string"}},
                "additionalProperties": false
            },
            "annotations": {"title": "List Scene Objects", "readOnlyHint": scene_list_read_only},
            "_meta": {"io.modelcontextprotocol/ui": {"resourceUri": "ui://maya/scene-list"}}
        }),
        json!({
            "name": "get_frame_range",
            "description": "Read the playback range.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true}
        }),
    ];
    match level {
        MockToolLevel::ReadOnly => {
            tools.push(json!({
                "name": "execute_mel_script_maya",
                "description": "Propose a MEL script; the user must approve it before it runs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "script": {"type": "string"},
                        "consent_token": {"type": "string"}
                    },
                    "required": ["script"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": true}
            }));
        }
        MockToolLevel::ReadWrite => {
            tools.push(json!({
                "name": "set_frame_range",
                "description": "Set the playback range.",
                "inputSchema": {
                    "type": "object",
                    "properties": {"start": {"type": "number"}, "end": {"type": "number"}},
                    "required": ["start", "end"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false}
            }));
            tools.push(json!({
                "name": "execute_mel_script_maya",
                "description": "Propose a MEL script; the user must approve it before it runs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "script": {"type": "string"},
                        "consent_token": {"type": "string"}
                    },
                    "required": ["script"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": true}
            }));
        }
    }
    tools
}

fn handle_tool_call(state: &MockState, id: Value, request: &Value) -> Response {
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    state.tools_calls.lock().push(params.clone());
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    match name {
        "list_scene_objects" => json_rpc_result(
            id,
            json!({
                "content": [{"type": "text", "text": "persp, pCube1, pSphere1"}],
                "structuredContent": {"objects": ["persp", "pCube1", "pSphere1"]},
                "_meta": {"maya": {"scene": "untitled.ma"}}
            }),
        ),
        "get_frame_range" => {
            json_rpc_result(id, json!({"content": [{"type": "text", "text": "1-120"}]}))
        }
        "set_frame_range" => {
            if state.level == MockToolLevel::ReadOnly {
                return tool_error(
                    id,
                    "tool 'set_frame_range' is disabled: this bridge is configured read-only",
                );
            }
            json_rpc_result(
                id,
                json!({"content": [{"type": "text", "text": format!("range {}", arguments)}]}),
            )
        }
        "execute_mel_script_maya" => {
            let script = arguments
                .get("script")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match arguments.get("consent_token").and_then(Value::as_str) {
                None => tool_error(
                    id,
                    "the script must be proposed and approved by the user first",
                ),
                Some("unknown-consent") => tool_error(id, "consent_token is unknown"),
                Some("used-consent") => tool_error(id, "consent_token has already been used"),
                Some("expired-consent") => tool_error(id, "consent_token has expired"),
                Some("approved-consent") => json_rpc_result(
                    id,
                    json!({"content": [{"type": "text", "text": format!("executed: {script}")}]}),
                ),
                Some(other) => tool_error(
                    id,
                    &format!("approved script does not match consent_token {other}"),
                ),
            }
        }
        other => tool_error(id, &format!("unknown tool: {other}")),
    }
}

fn tool_error(id: Value, message: &str) -> Response {
    json_rpc_result(
        id,
        json!({
            "content": [{"type": "text", "text": message}],
            "isError": true
        }),
    )
}

fn json_rpc_result(id: Value, result: Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        Json(json!({"jsonrpc": "2.0", "id": id, "result": result})),
    )
        .into_response()
}

fn json_rpc_error(id: Value, code: i64, message: &str) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message}
        })),
    )
        .into_response()
}
