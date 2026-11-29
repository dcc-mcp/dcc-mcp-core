//! The stateless MCP boundary for the gateway's own discovery facade.

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use dcc_mcp_jsonrpc::{
    InboundRoute, JsonRpcResponse, MCP_PROTOCOL_VERSION_2026, MCP_PROTOCOL_VERSION_HEADER,
    MCP_SESSION_HEADER, ProtocolRequestHints, ServerInfo, classify_protocol_request,
    complete_modern_result, has_modern_envelope_claim, strip_request_envelope,
};
use serde_json::{Value, json};

use super::GatewayState;
use super::mcp_impl::{JsonRpcRequest, dispatch_registered_request};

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
    headers: &HeaderMap,
    body: &Value,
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
    let mut request =
        match classify_protocol_request("POST", hints, body, &[MCP_PROTOCOL_VERSION_2026]) {
            Ok(InboundRoute::Modern(request)) => request,
            Ok(InboundRoute::Legacy) if !uses_modern_header(headers) => return None,
            Ok(InboundRoute::Legacy) => {
                return Some(response(
                    StatusCode::BAD_REQUEST,
                    JsonRpcResponse::invalid_request(),
                ));
            }
            Err(error) => return Some(response(StatusCode::BAD_REQUEST, *error)),
        };
    let Some(id) = request.id else {
        return Some(with_version(StatusCode::ACCEPTED.into_response()));
    };

    let mut reply = match request.method.as_str() {
        "server/discover" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "supportedVersions": [MCP_PROTOCOL_VERSION_2026],
                "capabilities": { "tools": {}, "resources": {}, "prompts": {} },
                "instructions": "Use resources/read with gateway://docs/agent-workflows for gateway discovery and per-DCC execution.",
            }
        }),
        "ping" | "tools/list" | "tools/call" | "resources/list" | "resources/read"
        | "prompts/list" | "prompts/get" => {
            if let Some(params) = request.params.as_mut() {
                if request.method == "tools/call"
                    && params
                        .get("arguments")
                        .is_some_and(|args| !args.is_object())
                {
                    return Some(response(
                        StatusCode::OK,
                        JsonRpcResponse::invalid_params(
                            Some(id),
                            "arguments must be an object when present",
                        ),
                    ));
                }
                strip_request_envelope(params);
            }
            let mut headers = headers.clone();
            headers.remove(MCP_SESSION_HEADER);
            // Request IDs are only client-local. Use a unique internal ID for
            // gateway accounting and preserve the original ID on the wire.
            let correlation = uuid::Uuid::new_v4().to_string();
            let request = JsonRpcRequest {
                jsonrpc: Some(request.jsonrpc),
                id: Some(json!(correlation)),
                method: request.method.clone(),
                params: request.params,
            };
            let mut reply = dispatch_registered_request(gs, &request, &correlation, &headers)
                .await
                .expect("registered gateway request has a request ID");
            reply["id"] = id.clone();
            reply
        }
        _ => {
            return Some(response(
                StatusCode::NOT_FOUND,
                JsonRpcResponse::method_not_found(Some(id), &request.method),
            ));
        }
    };
    if let Some(result) = reply.get_mut("result").and_then(Value::as_object_mut) {
        let info = ServerInfo {
            name: gs.server_name.clone(),
            version: gs.server_version.clone(),
        };
        if let Err(message) = complete_modern_result(&request.method, result, &info) {
            return Some(response(
                StatusCode::OK,
                JsonRpcResponse::internal_error(Some(id), message),
            ));
        }
    }
    Some(response(StatusCode::OK, reply))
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
