//! The stateless MCP boundary for the gateway's own discovery facade.

use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::{
    Json,
    body::{Body, Bytes},
};
use dcc_mcp_jsonrpc::{
    InboundRoute, JsonRpcResponse, MCP_PROTOCOL_VERSION_2026, MCP_PROTOCOL_VERSION_HEADER,
    MCP_SESSION_HEADER, ProtocolRequestHints, classify_protocol_request, has_modern_envelope_claim,
    strip_request_envelope,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use rmcp::{ErrorData, RoleServer, ServerHandler, model::*, service::RequestContext};
use serde_json::{Value, json};
use std::{borrow::Cow, sync::Arc};
use tower::ServiceExt;

use super::GatewayState;
use super::mcp_impl::{JsonRpcRequest, dispatch_registered_request};

pub(crate) type GatewayMcpService = StreamableHttpService<GatewayMcpHandler, LocalSessionManager>;

pub(crate) fn service(state: GatewayState) -> GatewayMcpService {
    let max_body_bytes = state.ingress.limits().body_max_bytes;
    StreamableHttpService::new(
        move || Ok(GatewayMcpHandler(state.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(max_body_bytes)
            .with_allowed_hosts(std::iter::empty::<String>()),
    )
}

pub(crate) struct GatewayMcpHandler(GatewayState);

impl GatewayMcpHandler {
    async fn dispatch<P: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: P,
        context: RequestContext<RoleServer>,
    ) -> Result<T, ErrorData> {
        let mut params = serde_json::to_value(params).map_err(conversion_error)?;
        if params.is_null() {
            params = json!({});
        }
        params["_meta"] = serde_json::to_value(&context.meta).map_err(conversion_error)?;
        strip_request_envelope(&mut params);
        let mut headers = context
            .extensions
            .get::<Parts>()
            .map(|parts| parts.headers.clone())
            .unwrap_or_default();
        headers.remove(MCP_SESSION_HEADER);
        // Client request IDs are only unique within each client.
        let correlation = uuid::Uuid::new_v4().to_string();
        let request = JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(correlation)),
            method: method.into(),
            params: Some(params),
        };
        let reply = dispatch_registered_request(&self.0, &request, &correlation, &headers)
            .await
            .ok_or_else(|| ErrorData::internal_error("Gateway returned no response", None))?;
        if let Some(error) = reply.get("error") {
            return Err(serde_json::from_value(error.clone()).map_err(conversion_error)?);
        }
        let mut result = reply
            .get("result")
            .cloned()
            .ok_or_else(|| ErrorData::internal_error("Gateway returned no result", None))?;
        let mut meta = result
            .get_mut("_meta")
            .and_then(|meta| meta.as_object_mut())
            .map(std::mem::take)
            .unwrap_or_default();
        meta.insert(
            dcc_mcp_jsonrpc::SERVER_INFO_META_KEY.into(),
            json!({"name": self.0.server_name, "version": self.0.server_version}),
        );
        result["_meta"] = Value::Object(meta);
        // Gateway business handlers also serve the legacy wire. Mark their
        // successful reply before decoding it into the SDK's modern type.
        result["resultType"] = json!("complete");
        serde_json::from_value(result).map_err(conversion_error)
    }
}

fn conversion_error(error: serde_json::Error) -> ErrorData {
    tracing::debug!(%error, "MCP gateway result conversion");
    ErrorData::internal_error("Gateway MCP result could not be encoded", None)
}

impl ServerHandler for GatewayMcpHandler {
    fn get_info(&self) -> ServerConfig {
        let mut caps = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_prompts()
            .build();
        caps.completions = Some(Default::default());
        let mut config = ServerConfig::new(caps);
        config.server_info =
            Implementation::new(self.0.server_name.clone(), self.0.server_version.clone());
        config.instructions = Some("Use resources/read with gateway://docs/agent-workflows for gateway discovery and per-DCC execution.".into());
        config
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&[ProtocolVersion::V_2026_07_28])
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        self.dispatch("tools/list", request, context).await
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.dispatch::<_, CallToolResult>("tools/call", request, context)
            .await
            .map(Into::into)
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        self.dispatch("resources/list", request, context).await
    }

    async fn list_resource_templates(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        self.dispatch("resources/templates/list", request, context)
            .await
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        self.dispatch::<_, ReadResourceResult>("resources/read", request, context)
            .await
            .map(Into::into)
    }

    async fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        self.dispatch("prompts/list", request, context).await
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        self.dispatch::<_, GetPromptResult>("prompts/get", request, context)
            .await
            .map(Into::into)
    }

    async fn complete(
        &self,
        request: CompleteRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        self.dispatch("completion/complete", request, context).await
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        if request.method == dcc_mcp_jsonrpc::COMPLETION_COMPLETE_METHOD {
            let message = dcc_mcp_jsonrpc::validate_complete_params(request.params.as_ref())
                .err()
                .unwrap_or("Invalid completion/complete parameters");
            return Err(ErrorData::invalid_params(message, None));
        }
        Err(ErrorData::new(
            ErrorCode::METHOD_NOT_FOUND,
            request.method,
            None,
        ))
    }
}

pub(super) fn uses_modern_header(headers: &HeaderMap) -> bool {
    headers
        .get_all(MCP_PROTOCOL_VERSION_HEADER)
        .iter()
        .any(|value| {
            value
                .to_str()
                .is_ok_and(|version| version.trim() >= MCP_PROTOCOL_VERSION_2026)
        })
}

pub(super) async fn dispatch(
    gs: &GatewayState,
    service: GatewayMcpService,
    headers: &HeaderMap,
    body: &Value,
    bytes: Bytes,
) -> Option<Response> {
    // Keep legacy batch handling and its existing error semantics.
    if !uses_modern_header(headers)
        && !has_modern_envelope_claim(body)
        && !body
            .as_array()
            .is_some_and(|rows| rows.iter().any(has_modern_envelope_claim))
    {
        return None;
    }
    if body.is_array() {
        return Some(response(
            StatusCode::BAD_REQUEST,
            JsonRpcResponse::invalid_request(),
        ));
    }
    let version = header(headers, MCP_PROTOCOL_VERSION_HEADER);
    let method = header(headers, "Mcp-Method");
    let name = header(headers, "Mcp-Name");
    let hints = ProtocolRequestHints {
        protocol_version: version.as_deref(),
        method: method.as_deref(),
        name: name.as_deref(),
        ..Default::default()
    };
    match classify_protocol_request("POST", hints, body, &[MCP_PROTOCOL_VERSION_2026]) {
        Ok(InboundRoute::Modern(request)) => {
            if request.id.is_some() && request.method == "initialize" {
                return Some(response(
                    StatusCode::NOT_FOUND,
                    JsonRpcResponse::method_not_found(request.id, "initialize"),
                ));
            }
            if request.id.is_some()
                && request.method == "resources/templates/list"
                && let Some(params) = request.params.as_ref()
                && (!params.is_object()
                    || params
                        .get("cursor")
                        .is_some_and(|cursor| !cursor.is_string()))
            {
                return Some(response(
                    StatusCode::OK,
                    JsonRpcResponse::invalid_params(
                        request.id,
                        "Invalid or missing pagination parameters",
                    ),
                ));
            }
            if let Some(error) = dcc_mcp_jsonrpc::modern_completion_parameter_error(&request) {
                return Some(response(StatusCode::OK, error));
            }
            if let Some(error) = dcc_mcp_jsonrpc::modern_tool_call_parameter_error(&request) {
                // The stateless route returns before handle_tools_call, where
                // the legacy path emits its terminal buddy failure. Mirror that
                // event here so invalid parameters do not leave the companion
                // stuck in a non-terminal state. Details are deliberately
                // omitted: the rejected arguments have not been redacted.
                let tool = request
                    .params
                    .as_ref()
                    .and_then(|params| params.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_search = matches!(tool, "search" | "search_tools");
                if is_search || matches!(tool, "call" | "call_tool" | "call_tools") {
                    // Resolve the session exactly as accepted stateless
                    // requests do: the stateless route drops the legacy
                    // `Mcp-Session-Id` header, so a conflicting value in that
                    // header must never steal ownership from the caller's
                    // AgentContext session id. The rejected arguments are left
                    // untouched (only their detail is omitted), so `_meta`
                    // remains safe to parse here.
                    let mut stateless_headers = headers.clone();
                    stateless_headers.remove(MCP_SESSION_HEADER);
                    let meta = request
                        .params
                        .as_ref()
                        .and_then(|params| params.get("_meta"))
                        .cloned();
                    let agent_context =
                        crate::gateway::admin::trace::AgentContext::from_request_parts_with_server_network(
                            &stateless_headers,
                            request.params.as_ref(),
                            meta.as_ref(),
                        );
                    let session = super::rest_support::session_id_from_headers(&stateless_headers)
                        .or_else(|| {
                            agent_context
                                .as_ref()
                                .and_then(|ctx| ctx.session_id.clone())
                        });
                    crate::gateway::buddy::emit_failed_without_detail(
                        &gs.buddy,
                        session.as_deref(),
                        is_search,
                    );
                }
                return Some(response(StatusCode::OK, error));
            }
        }
        Ok(InboundRoute::Legacy) if !uses_modern_header(headers) => return None,
        Ok(InboundRoute::Legacy) => {
            return Some(response(
                StatusCode::BAD_REQUEST,
                JsonRpcResponse::invalid_request(),
            ));
        }
        Err(error) => return Some(response(StatusCode::BAD_REQUEST, *error)),
    }
    let mut request = Request::post("/mcp")
        .body(Body::from(bytes))
        .expect("valid MCP request");
    *request.headers_mut() = headers.clone();
    request.headers_mut().remove(MCP_SESSION_HEADER);
    let response = service
        .oneshot(request)
        .await
        .expect("RMCP transport is infallible");
    Some(with_version(response.map(Body::new)))
}

pub(super) fn parse_error() -> Response {
    response(StatusCode::BAD_REQUEST, JsonRpcResponse::parse_error())
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    let values: Vec<_> = headers
        .get_all(name)
        .iter()
        .map(|value| value.to_str().unwrap_or("\0").trim_matches([' ', '\t']))
        .collect();
    (!values.is_empty()).then(|| values.join(", "))
}

fn response(status: StatusCode, body: impl serde::Serialize) -> Response {
    with_version((status, Json(body)).into_response())
}

fn with_version(mut response: Response) -> Response {
    response.headers_mut().insert(
        MCP_PROTOCOL_VERSION_HEADER,
        HeaderValue::from_static(MCP_PROTOCOL_VERSION_2026),
    );
    response
}
