//! Shared MCP Streamable HTTP client for DCCMCP products.
//!
//! The client owns MCP wire concerns so the CLI, desktop integration, and
//! other agent-facing entry points use the same handshake and session logic.

use std::time::Duration;

use dcc_mcp_jsonrpc::{
    COMPLETION_COMPLETE_METHOD, CallToolResult, CompleteParams, CompleteResult, CompletionArgument,
    CompletionContext, CompletionRef, GetPromptResult, InitializeResult, JsonRpcNotification,
    JsonRpcRequest, JsonRpcResponse, ListPromptsResult, ListResourceTemplatesResult,
    ListResourcesResult, ListToolsResult, MCP_LEGACY_PROTOCOL_VERSION, MCP_SESSION_HEADER,
    McpPrompt, McpResource, McpResourceTemplate, McpTool, ReadResourceResult,
    SUPPORTED_PROTOCOL_VERSIONS,
};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap};
use serde_json::{Value, json};
use thiserror::Error;

pub const STREAMABLE_HTTP_ACCEPT: &str = "application/json, text/event-stream";
pub const DEFAULT_CLIENT_NAME: &str = "dccmcp";

#[derive(Debug, Error)]
pub enum McpClientError {
    #[error("invalid MCP endpoint: {0}")]
    InvalidEndpoint(String),
    #[error("MCP HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("MCP server returned HTTP {status}: {body}")]
    HttpStatus {
        status: reqwest::StatusCode,
        body: String,
    },
    #[error("MCP response could not be decoded: {0}")]
    Json(#[from] serde_json::Error),
    #[error("MCP protocol error {code}: {message}")]
    JsonRpc {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    #[error("MCP protocol error: {0}")]
    Protocol(String),
}

#[derive(Clone)]
pub struct McpHttpClient {
    client: reqwest::Client,
    endpoint: reqwest::Url,
    timeout: Duration,
    client_name: String,
    client_version: String,
    protocol_version: String,
    session_id: Option<String>,
    initialized: bool,
    next_request_id: u64,
    extra_headers: HeaderMap,
}

impl McpHttpClient {
    pub fn new(endpoint: impl AsRef<str>) -> Result<Self, McpClientError> {
        Self::with_timeout(endpoint, Duration::from_secs(30))
    }

    pub fn with_timeout(
        endpoint: impl AsRef<str>,
        timeout: Duration,
    ) -> Result<Self, McpClientError> {
        let endpoint = reqwest::Url::parse(endpoint.as_ref())
            .map_err(|error| McpClientError::InvalidEndpoint(error.to_string()))?;
        let client = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            client,
            endpoint,
            timeout,
            client_name: DEFAULT_CLIENT_NAME.to_string(),
            client_version: env!("CARGO_PKG_VERSION").to_string(),
            // The CLI is the compatibility control plane. Keep it on the
            // initialize/session lifecycle while servers may serve modern
            // 2026-07-28 clients on the same endpoint.
            protocol_version: MCP_LEGACY_PROTOCOL_VERSION.to_string(),
            session_id: None,
            initialized: false,
            next_request_id: 1,
            extra_headers: HeaderMap::new(),
        })
    }

    #[must_use]
    pub fn with_client_info(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.client_name = name.into();
        self.client_version = version.into();
        self
    }

    /// Attach headers sent with every request (for example `Authorization`
    /// for servers that require a bearer token). Protocol headers owned by
    /// the client (`Content-Type`, `Accept`, `MCP-Protocol-Version`,
    /// `Mcp-Session-Id`) always take precedence over these values.
    #[must_use]
    pub fn with_headers(mut self, mut headers: HeaderMap) -> Self {
        for reserved in [
            CONTENT_TYPE.as_str(),
            ACCEPT.as_str(),
            "mcp-protocol-version",
            "mcp-session-id",
        ] {
            headers.remove(reserved);
        }
        self.extra_headers = headers;
        self
    }

    /// Request a specific protocol version during `initialize`. Versions this
    /// client cannot speak are rejected so the handshake never advertises an
    /// unsupported revision.
    pub fn with_protocol_version(
        mut self,
        protocol_version: impl Into<String>,
    ) -> Result<Self, McpClientError> {
        let protocol_version = protocol_version.into();
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&protocol_version.as_str()) {
            return Err(McpClientError::Protocol(format!(
                "unsupported protocol version {protocol_version}"
            )));
        }
        self.protocol_version = protocol_version;
        Ok(self)
    }

    #[must_use]
    pub fn endpoint(&self) -> &reqwest::Url {
        &self.endpoint
    }

    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    #[must_use]
    pub fn protocol_version(&self) -> &str {
        &self.protocol_version
    }

    /// Whether the `initialize` handshake has completed on this client.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub async fn initialize(&mut self) -> Result<InitializeResult, McpClientError> {
        let protocol_version = self.protocol_version.clone();
        let client_name = self.client_name.clone();
        let client_version = self.client_version.clone();
        let result = self
            .send_request(
                "initialize",
                Some(json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {},
                    "clientInfo": {
                        "name": client_name,
                        "version": client_version,
                    }
                })),
            )
            .await?;
        let initialized: InitializeResult = serde_json::from_value(result)?;
        if !SUPPORTED_PROTOCOL_VERSIONS
            .iter()
            .any(|version| *version == initialized.protocol_version)
        {
            return Err(McpClientError::Protocol(format!(
                "server selected unsupported protocol version {}",
                initialized.protocol_version
            )));
        }
        self.protocol_version = initialized.protocol_version.clone();
        self.initialized = true;
        self.send_notification("notifications/initialized", None)
            .await?;
        Ok(initialized)
    }

    /// Terminate the active MCP session on the server (`DELETE` with
    /// `Mcp-Session-Id`), if the server issued one.
    ///
    /// Per the MCP Streamable HTTP specification, servers that do not support
    /// client-initiated session termination may respond with `405 Method Not
    /// Allowed` (or `404 Not Found` if already expired); both are treated as
    /// cleanly closed. When no `Mcp-Session-Id` was issued (stateless servers),
    /// this is a no-op.
    pub async fn close(&mut self) -> Result<(), McpClientError> {
        self.initialized = false;
        let Some(session_id) = self.session_id.take() else {
            return Ok(());
        };
        let response = self
            .client
            .delete(self.endpoint.clone())
            .headers(self.extra_headers.clone())
            .header("Mcp-Protocol-Version", self.protocol_version.as_str())
            .header(MCP_SESSION_HEADER, session_id)
            .send()
            .await?;
        let status = response.status();
        if status.is_success()
            || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
            || status == reqwest::StatusCode::NOT_FOUND
        {
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        Err(McpClientError::HttpStatus { status, body })
    }

    pub async fn request(
        &mut self,
        method: impl Into<String>,
        params: Option<Value>,
    ) -> Result<Value, McpClientError> {
        self.ensure_initialized().await?;
        self.send_request(&method.into(), params).await
    }

    pub async fn tools_list(&mut self) -> Result<ListToolsResult, McpClientError> {
        let result = self.request("tools/list", Some(json!({}))).await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn tools_list_all(&mut self) -> Result<Vec<McpTool>, McpClientError> {
        let mut cursor = None;
        let mut tools = Vec::new();
        loop {
            let mut params = serde_json::Map::new();
            if let Some(cursor) = cursor.take() {
                params.insert("cursor".to_string(), Value::String(cursor));
            }
            let page: ListToolsResult = serde_json::from_value(
                self.request("tools/list", Some(Value::Object(params)))
                    .await?,
            )?;
            tools.extend(page.tools);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(tools);
            }
        }
    }

    pub async fn tools_call(
        &mut self,
        name: impl Into<String>,
        arguments: Value,
        meta: Option<Value>,
    ) -> Result<CallToolResult, McpClientError> {
        let mut params = json!({
            "name": name.into(),
            "arguments": arguments,
        });
        if let Some(meta) = meta {
            params["_meta"] = meta;
        }
        let result = self.request("tools/call", Some(params)).await?;
        decode_call_tool_result(result)
    }

    pub async fn resources_list(&mut self) -> Result<ListResourcesResult, McpClientError> {
        let result = self.request("resources/list", Some(json!({}))).await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn resources_list_all(&mut self) -> Result<Vec<McpResource>, McpClientError> {
        let mut cursor = None;
        let mut resources = Vec::new();
        loop {
            let mut params = serde_json::Map::new();
            if let Some(cursor) = cursor.take() {
                params.insert("cursor".to_string(), Value::String(cursor));
            }
            let page: ListResourcesResult = serde_json::from_value(
                self.request("resources/list", Some(Value::Object(params)))
                    .await?,
            )?;
            resources.extend(page.resources);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(resources);
            }
        }
    }

    pub async fn resources_templates_list(
        &mut self,
    ) -> Result<ListResourceTemplatesResult, McpClientError> {
        let result = self
            .request("resources/templates/list", Some(json!({})))
            .await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn resources_templates_list_all(
        &mut self,
    ) -> Result<Vec<McpResourceTemplate>, McpClientError> {
        let mut cursor = None;
        let mut templates = Vec::new();
        loop {
            let mut params = serde_json::Map::new();
            if let Some(cursor) = cursor.take() {
                params.insert("cursor".to_string(), Value::String(cursor));
            }
            let page: ListResourceTemplatesResult = serde_json::from_value(
                self.request("resources/templates/list", Some(Value::Object(params)))
                    .await?,
            )?;
            templates.extend(page.resource_templates);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(templates);
            }
        }
    }

    pub async fn resources_read(
        &mut self,
        uri: impl Into<String>,
    ) -> Result<ReadResourceResult, McpClientError> {
        let result = self
            .request("resources/read", Some(json!({ "uri": uri.into() })))
            .await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn prompts_list(&mut self) -> Result<ListPromptsResult, McpClientError> {
        let result = self.request("prompts/list", Some(json!({}))).await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn prompts_list_all(&mut self) -> Result<Vec<McpPrompt>, McpClientError> {
        let mut cursor = None;
        let mut prompts = Vec::new();
        loop {
            let mut params = serde_json::Map::new();
            if let Some(cursor) = cursor.take() {
                params.insert("cursor".to_string(), Value::String(cursor));
            }
            let page: ListPromptsResult = serde_json::from_value(
                self.request("prompts/list", Some(Value::Object(params)))
                    .await?,
            )?;
            prompts.extend(page.prompts);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(prompts);
            }
        }
    }

    pub async fn prompts_get(
        &mut self,
        name: impl Into<String>,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<GetPromptResult, McpClientError> {
        let result = self
            .request(
                "prompts/get",
                Some(json!({ "name": name.into(), "arguments": arguments })),
            )
            .await?;
        Ok(serde_json::from_value(result)?)
    }

    pub async fn completion_complete(
        &mut self,
        reference: CompletionRef,
        argument: CompletionArgument,
        context: Option<CompletionContext>,
    ) -> Result<CompleteResult, McpClientError> {
        let params = CompleteParams {
            r#ref: reference,
            argument,
            context,
        };
        let result = self
            .request(
                COMPLETION_COMPLETE_METHOD,
                Some(serde_json::to_value(params)?),
            )
            .await?;
        Ok(serde_json::from_value(result)?)
    }

    async fn ensure_initialized(&mut self) -> Result<(), McpClientError> {
        if !self.initialized {
            self.initialize().await?;
        }
        Ok(())
    }

    async fn send_request(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, McpClientError> {
        let id = Value::from(self.next_request_id);
        self.next_request_id += 1;
        let request = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(id.clone()),
            method: method.to_string(),
            params,
        };
        let response = self.send_body(serde_json::to_value(request)?).await?;
        let response = parse_response(&response, &id)?;
        self.update_session(&response.headers);
        match response.message.error {
            Some(error) => Err(McpClientError::JsonRpc {
                code: error.code,
                message: error.message,
                data: error.data,
            }),
            None => response.message.result.ok_or_else(|| {
                McpClientError::Protocol(format!("MCP {method} response had no result"))
            }),
        }
    }

    async fn send_notification(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), McpClientError> {
        let notification = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: method.to_string(),
            params,
        };
        let response = self.send_body(serde_json::to_value(notification)?).await?;
        self.update_session(&response.headers);
        Ok(())
    }

    async fn send_body(&mut self, body: Value) -> Result<RawResponse, McpClientError> {
        let mut request = self
            .client
            .post(self.endpoint.clone())
            .headers(self.extra_headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, STREAMABLE_HTTP_ACCEPT)
            .header("Mcp-Protocol-Version", self.protocol_version.as_str())
            .json(&body);
        if let Some(session_id) = &self.session_id {
            request = request.header(MCP_SESSION_HEADER, session_id);
        }
        let response = request.send().await?;
        let status = response.status();
        let headers = response.headers().clone();
        // Record session/protocol headers as soon as a 2xx response arrives,
        // before awaiting the body, so a timeout while reading the body still
        // knows which session ID to terminate.
        if status.is_success() {
            self.update_session(&headers);
        }
        let body = response.text().await?;
        if !status.is_success() {
            return Err(McpClientError::HttpStatus { status, body });
        }
        Ok(RawResponse { headers, body })
    }

    fn update_session(&mut self, headers: &reqwest::header::HeaderMap) {
        if let Some(session_id) = headers
            .get(MCP_SESSION_HEADER)
            .and_then(|value| value.to_str().ok())
        {
            self.session_id = Some(session_id.to_string());
        }
        if let Some(protocol_version) = headers
            .get("Mcp-Protocol-Version")
            .and_then(|value| value.to_str().ok())
            && SUPPORTED_PROTOCOL_VERSIONS.contains(&protocol_version)
        {
            self.protocol_version = protocol_version.to_string();
        }
    }
}

struct RawResponse {
    headers: reqwest::header::HeaderMap,
    body: String,
}

struct ParsedResponse {
    headers: reqwest::header::HeaderMap,
    message: JsonRpcResponse,
}

fn parse_response(
    raw: &RawResponse,
    expected_id: &Value,
) -> Result<ParsedResponse, McpClientError> {
    if raw.body.trim().is_empty() {
        return Err(McpClientError::Protocol(
            "MCP response body was empty".to_string(),
        ));
    }

    if let Ok(message) = serde_json::from_str::<JsonRpcResponse>(&raw.body) {
        return Ok(ParsedResponse {
            headers: raw.headers.clone(),
            message,
        });
    }

    let mut event_data = Vec::new();
    let mut current = Vec::new();
    for line in raw.body.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            current.push(data.trim_start().to_string());
        } else if line.trim().is_empty() && !current.is_empty() {
            event_data.push(current.join("\n"));
            current.clear();
        }
    }
    if !current.is_empty() {
        event_data.push(current.join("\n"));
    }

    for data in event_data {
        if data == "[DONE]" {
            continue;
        }
        let value: Value = serde_json::from_str(&data)?;
        let message: JsonRpcResponse = serde_json::from_value(value)?;
        if message.id.as_ref() == Some(expected_id)
            || message.result.is_some()
            || message.error.is_some()
        {
            return Ok(ParsedResponse {
                headers: raw.headers.clone(),
                message,
            });
        }
    }

    Err(McpClientError::Protocol(
        "MCP response was neither JSON nor a JSON-RPC SSE event".to_string(),
    ))
}

fn decode_call_tool_result(result: Value) -> Result<CallToolResult, McpClientError> {
    match serde_json::from_value::<CallToolResult>(result.clone()) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            if is_legacy_bare_tool_envelope(&result) {
                Ok(CallToolResult::from_tool_payload(result))
            } else {
                Err(McpClientError::Json(err))
            }
        }
    }
}

fn is_legacy_bare_tool_envelope(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj.contains_key("content") {
        return false;
    }
    const ENVELOPE_KEYS: &[&str] = &[
        "success",
        "ok",
        "error",
        "message",
        "action",
        "request_id",
        "context",
        "tools",
        "skill_candidates",
    ];
    ENVELOPE_KEYS.iter().any(|key| obj.contains_key(*key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::Response;
    use axum::routing::post;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::sync::oneshot;

    #[derive(Clone, Default)]
    struct FixtureState {
        requests: Arc<Mutex<Vec<Value>>>,
    }

    struct Fixture {
        url: String,
        state: FixtureState,
        shutdown: Option<oneshot::Sender<()>>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
        }
    }

    async fn mcp_handler(
        State(state): State<FixtureState>,
        headers: HeaderMap,
        body: String,
    ) -> Response<String> {
        let request: Value = serde_json::from_str(&body).unwrap();
        state.requests.lock().unwrap().push(request.clone());
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request["method"].as_str().unwrap();
        let mut response = Response::new(match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "fixture", "version": "1"}
                }
            })
            .to_string(),
            "notifications/initialized" => String::new(),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [{"name": "create_sphere", "description": "Create a sphere", "inputSchema": {"type": "object"}}]}
            })
            .to_string(),
            "tools/call" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"content": [{"type": "text", "text": "ok"}], "isError": false}
            })
            .to_string(),
            "resources/list" => {
                let first_page = request.pointer("/params/cursor").is_none();
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": if first_page {
                        json!({
                            "resources": [{"uri": "scene://active", "name": "Active Scene", "mimeType": "application/json"}],
                            "nextCursor": "resource-page-2"
                        })
                    } else {
                        json!({
                            "resources": [{"uri": "scene://selection", "name": "Selection", "mimeType": "application/json"}]
                        })
                    }
                })
                .to_string()
            }
            "resources/templates/list" => {
                let first_page = request.pointer("/params/cursor").is_none();
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": if first_page {
                        json!({
                            "resourceTemplates": [{"uriTemplate": "audit://recent{?limit}", "name": "Recent Audit Entries", "mimeType": "application/json"}],
                            "nextCursor": "template-page-2"
                        })
                    } else {
                        json!({
                            "resourceTemplates": [{"uriTemplate": "artefact://sha256/{sha256}", "name": "Artefact by SHA-256"}]
                        })
                    }
                })
                .to_string()
            }
            "resources/read" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"contents": [{"uri": "scene://active", "mimeType": "application/json", "text": "{\"frame\":1001}"}]}
            })
            .to_string(),
            "prompts/list" => {
                let first_page = request.pointer("/params/cursor").is_none();
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": if first_page {
                        json!({
                            "prompts": [{"name": "review_scene", "description": "Review the active scene"}],
                            "nextCursor": "prompt-page-2"
                        })
                    } else {
                        json!({
                            "prompts": [{"name": "render_review"}]
                        })
                    }
                })
                .to_string()
            }
            "prompts/get" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"description": "Rendered scene review", "messages": [{"role": "user", "content": {"type": "text", "text": "Review frame 1001"}}]}
            })
            .to_string(),
            "completion/complete" => {
                let ref_type = request.pointer("/params/ref/type").and_then(Value::as_str);
                let arg_val = request
                    .pointer("/params/argument/value")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let ctx_dcc = request
                    .pointer("/params/context/arguments/dcc")
                    .and_then(Value::as_str);
                let completion = match (ref_type, ctx_dcc) {
                    (Some("ref/prompt"), Some("maya")) => json!({
                        "values": ["maya-anim", "maya-rig"],
                        "total": 2,
                        "hasMore": false
                    }),
                    (Some("ref/resource"), _) => json!({
                        "values": [format!("{arg_val}-001")],
                        "total": 105,
                        "hasMore": true
                    }),
                    _ => json!({"values": [], "total": 0, "hasMore": false}),
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"completion": completion}
                })
                .to_string()
            }
            _ => panic!("unexpected method {method}"),
        });
        if method == "notifications/initialized" {
            *response.status_mut() = StatusCode::ACCEPTED;
        } else {
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            response
                .headers_mut()
                .insert(MCP_SESSION_HEADER, "fixture-session".parse().unwrap());
        }
        if headers.get(MCP_SESSION_HEADER).is_some() && method == "tools/list" {
            assert_eq!(headers[MCP_SESSION_HEADER], "fixture-session");
        }
        response
    }

    async fn fixture() -> Fixture {
        let state = FixtureState::default();
        let app = Router::new()
            .route("/mcp", post(mcp_handler))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Fixture {
            url: format!("http://{addr}/mcp"),
            state,
            shutdown: Some(shutdown_tx),
        }
    }

    #[tokio::test]
    async fn initializes_once_and_reuses_the_session_for_tools() {
        let fixture = fixture().await;
        let mut client = McpHttpClient::new(&fixture.url).unwrap();
        let page = client.tools_list().await.unwrap();
        assert_eq!(page.tools[0].name, "create_sphere");
        let result = client
            .tools_call("create_sphere", json!({"radius": 2}), None)
            .await
            .unwrap();
        assert!(!result.is_error);
        assert_eq!(client.session_id(), Some("fixture-session"));
        let requests = fixture.state.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0]["method"], "initialize");
        assert_eq!(requests[1]["method"], "notifications/initialized");
        assert_eq!(requests[2]["method"], "tools/list");
        assert_eq!(requests[3]["method"], "tools/call");
    }

    #[tokio::test]
    async fn lists_and_reads_resources_and_prompts_with_pagination() {
        let fixture = fixture().await;
        let mut client = McpHttpClient::new(&fixture.url).unwrap();

        let resources = client.resources_list_all().await.unwrap();
        assert_eq!(resources.len(), 2);
        assert_eq!(resources[1].uri, "scene://selection");
        let first_template_page = client.resources_templates_list().await.unwrap();
        assert_eq!(first_template_page.resource_templates.len(), 1);
        assert_eq!(
            first_template_page.resource_templates[0].uri_template,
            "audit://recent{?limit}"
        );
        assert_eq!(
            first_template_page.next_cursor.as_deref(),
            Some("template-page-2")
        );
        let templates = client.resources_templates_list_all().await.unwrap();
        assert_eq!(templates.len(), 2);
        assert_eq!(templates[0].uri_template, "audit://recent{?limit}");
        assert_eq!(templates[1].uri_template, "artefact://sha256/{sha256}");
        let resource = client.resources_read("scene://active").await.unwrap();
        assert_eq!(
            resource.contents[0].text.as_deref(),
            Some("{\"frame\":1001}")
        );

        let prompts = client.prompts_list_all().await.unwrap();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].name, "review_scene");
        let mut arguments = serde_json::Map::new();
        arguments.insert("frame".to_string(), json!("1001"));
        let prompt = client.prompts_get("review_scene", arguments).await.unwrap();
        assert_eq!(prompt.messages[0].role, "user");
    }

    #[tokio::test]
    async fn completion_complete_round_trips_prompt_and_resource_refs() {
        let fixture = fixture().await;
        let mut client = McpHttpClient::new(&fixture.url).unwrap();

        let mut ctx_args = std::collections::BTreeMap::new();
        ctx_args.insert("dcc".to_string(), "maya".to_string());
        let prompt_res = client
            .completion_complete(
                CompletionRef::prompt("review_scene"),
                CompletionArgument::new("skill", "ma"),
                Some(CompletionContext {
                    arguments: Some(ctx_args),
                }),
            )
            .await
            .unwrap();
        assert_eq!(prompt_res.completion.values, vec!["maya-anim", "maya-rig"]);
        assert_eq!(prompt_res.completion.total, Some(2));
        assert_eq!(prompt_res.completion.has_more, Some(false));

        let resource_res = client
            .completion_complete(
                CompletionRef::resource("gateway://instances/{instance_id}"),
                CompletionArgument::new("instance_id", "inst"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(resource_res.completion.values, vec!["inst-001"]);
        assert_eq!(resource_res.completion.total, Some(105));
        assert_eq!(resource_res.completion.has_more, Some(true));
    }

    #[test]
    fn parses_json_rpc_error_details() {
        let raw = RawResponse {
            headers: HeaderMap::new(),
            body: json!({
                "jsonrpc": "2.0",
                "id": 1,
                "error": {"code": -32601, "message": "missing", "data": {"tool": "x"}}
            })
            .to_string(),
        };
        let response = parse_response(&raw, &json!(1)).unwrap();
        let error = response.message.error.unwrap();
        assert_eq!(error.code, -32601);
        assert_eq!(error.message, "missing");
        assert_eq!(error.data, Some(json!({"tool": "x"})));
    }

    #[test]
    fn extra_headers_cannot_override_protocol_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            "Bearer secret".parse().expect("header value"),
        );
        headers.insert("content-type", "text/plain".parse().unwrap());
        headers.insert("mcp-session-id", "stale".parse().unwrap());
        headers.insert("origin", "https://example.invalid".parse().unwrap());
        let client = McpHttpClient::new("http://127.0.0.1:27210/mcp")
            .unwrap()
            .with_headers(headers);
        assert_eq!(
            client.extra_headers.get("authorization").unwrap(),
            "Bearer secret"
        );
        assert!(client.extra_headers.get("content-type").is_none());
        assert!(client.extra_headers.get("mcp-session-id").is_none());
        // Origin is caller-controlled and preserved; the client never adds one.
        assert_eq!(
            client.extra_headers.get("origin").unwrap(),
            "https://example.invalid"
        );
    }

    #[test]
    fn protocol_version_override_rejects_unsupported_versions() {
        let client = McpHttpClient::new("http://127.0.0.1:27210/mcp")
            .unwrap()
            .with_protocol_version("2025-03-26")
            .unwrap();
        assert_eq!(client.protocol_version(), "2025-03-26");
        let err = match client.with_protocol_version("1999-01-01") {
            Ok(_) => panic!("unsupported protocol version must be rejected"),
            Err(err) => err,
        };
        match err {
            McpClientError::Protocol(message) => assert!(message.contains("unsupported")),
            other => panic!("unexpected error: {other}"),
        }
    }

    #[tokio::test]
    async fn initialize_is_idempotent_and_reports_initialized() {
        let fixture = fixture().await;
        let mut client = McpHttpClient::new(&fixture.url).unwrap();
        assert!(!client.is_initialized());
        client.initialize().await.unwrap();
        assert!(client.is_initialized());
        // A second initialize restarts the handshake; the client stays usable.
        client.initialize().await.unwrap();
        client.tools_list().await.unwrap();
    }

    #[test]
    fn parses_streamable_http_sse_response() {
        let raw = RawResponse {
            headers: HeaderMap::new(),
            body:
                "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"ok\":true}}\n\n"
                    .to_string(),
        };
        let response = parse_response(&raw, &json!(7)).unwrap();
        assert_eq!(response.message.result, Some(json!({"ok": true})));
    }

    #[test]
    fn decodes_legacy_bare_sidecar_envelopes_for_backwards_compatibility() {
        let bare_ok = json!({
            "success": true,
            "message": "Executed python",
            "context": {"stdout": "ok"},
            "action": "maya_scripting__execute_python",
            "request_id": "1"
        });
        let decoded = decode_call_tool_result(bare_ok.clone()).unwrap();
        assert!(!decoded.is_error);
        assert_eq!(decoded.structured_content, Some(bare_ok));
        assert_eq!(decoded.content.len(), 1);

        let bare_err = json!({
            "success": false,
            "error": "invalid_layer",
            "message": "Layer missing"
        });
        let decoded_err = decode_call_tool_result(bare_err.clone()).unwrap();
        assert!(decoded_err.is_error);
        assert_eq!(decoded_err.structured_content, Some(bare_err));

        // Malformed `content` must still fail decoding instead of being silently wrapped.
        let malformed = json!({
            "content": "not-an-array",
            "success": true
        });
        assert!(decode_call_tool_result(malformed).is_err());

        // Non-envelope JSON must still fail decoding.
        assert!(decode_call_tool_result(json!({"unexpected": 123})).is_err());
    }

    #[tokio::test]
    async fn close_sends_delete_with_session_id_and_is_idempotent() {
        let seen_deletes = Arc::new(tokio::sync::Mutex::new(Vec::<Option<String>>::new()));
        let seen_ref = Arc::clone(&seen_deletes);
        let app = Router::new().route(
            "/mcp",
            post(|| async {
                let mut response = axum::response::IntoResponse::into_response(axum::Json(json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "serverInfo": {"name": "stateful", "version": "1.0"}
                    }
                })));
                response
                    .headers_mut()
                    .insert(MCP_SESSION_HEADER, "sess-42".parse().unwrap());
                response
            })
            .delete(move |headers: HeaderMap| {
                let seen_ref = Arc::clone(&seen_ref);
                async move {
                    let sid = headers
                        .get(MCP_SESSION_HEADER)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    seen_ref.lock().await.push(sid);
                    StatusCode::NO_CONTENT
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut client = McpHttpClient::new(format!("http://{addr}/mcp")).unwrap();
        // Stateless / pre-init close is a no-op.
        client.close().await.unwrap();
        assert!(seen_deletes.lock().await.is_empty());

        client.initialize().await.unwrap();
        assert_eq!(client.session_id(), Some("sess-42"));
        client.close().await.unwrap();
        assert_eq!(client.session_id(), None);
        assert!(!client.is_initialized());
        // Second close is a no-op.
        client.close().await.unwrap();
        assert_eq!(
            *seen_deletes.lock().await,
            vec![Some("sess-42".to_string())]
        );
    }

    #[tokio::test]
    async fn close_treats_405_and_404_as_ok() {
        for status in [StatusCode::METHOD_NOT_ALLOWED, StatusCode::NOT_FOUND] {
            let app = Router::new().route(
                "/mcp",
                post(|| async {
                    let mut response =
                        axum::response::IntoResponse::into_response(axum::Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "protocolVersion": "2025-11-25",
                                "capabilities": {},
                                "serverInfo": {"name": "s", "version": "1.0"}
                            }
                        })));
                    response
                        .headers_mut()
                        .insert(MCP_SESSION_HEADER, "sess-99".parse().unwrap());
                    response
                })
                .delete(move || async move { status }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });

            let mut client = McpHttpClient::new(format!("http://{addr}/mcp")).unwrap();
            client.initialize().await.unwrap();
            client.close().await.unwrap();
        }
    }

    #[tokio::test]
    async fn send_body_records_session_id_before_body_completes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_deletes = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_ref = Arc::clone(&seen_deletes);
        let release = Arc::new(tokio::sync::Notify::new());
        let release_ref = Arc::clone(&release);

        tokio::spawn(async move {
            // Connection 1: POST /mcp -> send 200 OK headers with Mcp-Session-Id, stall body.
            let (mut post_stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = post_stream.read(&mut buf).await;
            post_stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-early\r\nTransfer-Encoding: chunked\r\n\r\n",
                )
                .await
                .unwrap();

            // Connection 2: DELETE /mcp -> record header and return 204 No Content.
            let (mut del_stream, _) = listener.accept().await.unwrap();
            let n = del_stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            seen_ref.lock().await.push(req);
            del_stream
                .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            release_ref.notified().await;
            drop(post_stream);
        });

        let mut client = McpHttpClient::new(format!("http://{addr}/mcp")).unwrap();
        let res = tokio::time::timeout(Duration::from_millis(80), client.initialize()).await;
        assert!(res.is_err(), "initialize should time out while body stalls");
        assert_eq!(client.session_id(), Some("sess-early"));
        client.close().await.unwrap();
        release.notify_waiters();
        let deletes = seen_deletes.lock().await;
        assert_eq!(deletes.len(), 1);
        assert!(deletes[0].starts_with("DELETE /mcp "), "{}", deletes[0]);
        assert!(
            deletes[0]
                .to_ascii_lowercase()
                .contains("mcp-session-id: sess-early"),
            "{}",
            deletes[0]
        );
    }
}
