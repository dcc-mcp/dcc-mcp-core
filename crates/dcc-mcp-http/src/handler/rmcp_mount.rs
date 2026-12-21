//! Mounts the rmcp-backed MCP endpoint.
//!
//! This module creates a [`StreamableHttpService`] backed by our
//! [`DccMcpHandler`] and attaches it to the axum router as a nested service.
//!
//! # Usage (called from `server/mod.rs` behind `#[cfg(feature = "rmcp-transport")]`)
//!
//! ```ignore
//! router = rmcp_mount::attach_rmcp_endpoint(router, app_state, max_request_body_bytes);
//! ```

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use dcc_mcp_http_server::rmcp_handler::{DccMcpHandler, RegistryContext};
use dcc_mcp_jsonrpc::NotificationBuilder;
#[cfg(feature = "mcp-2026-07-28")]
use http::header::HeaderValue;
use http::{Request, Response, StatusCode};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::Value;
use tower::ServiceExt;
use tracing::info;

use super::rmcp_providers_impl::{PromptRegistryProvider, ResourceRegistryProvider};
use crate::handler::AppState;
use dcc_mcp_http_server::skill_catalog_provider::SkillCatalogProvider;

/// Attach the rmcp endpoint at `/mcp`.
///
/// The endpoint handles all MCP methods (`initialize`, `tools/list`,
/// `tools/call`, `resources/*`, `prompts/*`, `logging/setLevel`) via the
/// [`DccMcpHandler`] adapter. Sessions are managed by rmcp's
/// [`LocalSessionManager`].
///
/// The router passed in is already state-erased (`Router<()>`) because
/// `.with_state()` was called earlier in the builder chain.
pub fn attach_rmcp_endpoint(
    router: Router,
    app_state: &AppState,
    max_request_body_bytes: usize,
) -> Router {
    let registry_context = build_registry_context(app_state);
    let service = build_service(app_state, registry_context.clone(), max_request_body_bytes);
    let server_state = Arc::new(app_state.server.clone());
    let mount = tower::service_fn(move |request| {
        dispatch_request(
            request,
            service.clone(),
            server_state.clone(),
            registry_context.clone(),
            max_request_body_bytes,
        )
    });
    info!("rmcp MCP endpoint mounted at /mcp");
    router.nest_service("/mcp", mount)
}

/// Build the provider and readiness context shared by legacy and stateless
/// protocol handlers.
pub(crate) fn build_registry_context(app_state: &AppState) -> Arc<RegistryContext> {
    // Build provider trait objects that bridge registries into the handler.
    let resource_provider: Option<Arc<dyn dcc_mcp_http_server::rmcp_providers::ResourceProvider>> =
        if app_state.server.features.enable_resources {
            Some(Arc::new(ResourceRegistryProvider {
                registry: app_state.resources.clone(),
            }))
        } else {
            None
        };

    let skill_provider: Option<Arc<dyn dcc_mcp_http_server::rmcp_providers::SkillProvider>> =
        if app_state.server.features.enable_resources
            && app_state.server.features.enable_skills_extension
        {
            Some(Arc::new(SkillCatalogProvider))
        } else {
            None
        };

    let prompt_provider: Option<Arc<dyn dcc_mcp_http_server::rmcp_providers::PromptProvider>> =
        if app_state.server.features.enable_prompts {
            Some(Arc::new(PromptRegistryProvider {
                registry: app_state.prompts.clone(),
            }))
        } else {
            None
        };

    let prompts = app_state.prompts.clone();
    let server_hook = app_state.server.clone();
    let enable_prompt_broadcast = app_state.server.features.enable_prompts;

    let on_skill_catalog_mutated: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        server_hook.bump_catalog_generation();
        prompts.invalidate();
        if !enable_prompt_broadcast {
            return;
        }
        let event = NotificationBuilder::new("notifications/prompts/list_changed")
            .with_empty_params()
            .as_sse_event();
        for sid in server_hook.sessions.all_ids() {
            server_hook.sessions.push_event(&sid, event.clone());
        }
    });

    Arc::new(RegistryContext {
        resource_provider,
        skill_provider,
        prompt_provider,
        readiness: app_state.readiness.clone(),
        on_skill_catalog_mutated,
    })
}

/// Configure the single RMCP transport for both protocol lifecycles.
fn build_service(
    app_state: &AppState,
    registry_context: Arc<RegistryContext>,
    max_request_body_bytes: usize,
) -> StreamableHttpService<DccMcpHandler, LocalSessionManager> {
    let server_state = app_state.server.clone();

    let session_manager = Arc::new(LocalSessionManager::default());

    let mut config = StreamableHttpServerConfig::default();
    // Keep the established JSON request/response lifecycle for legacy clients.
    // rmcp routes 2026-07-28 requests statelessly on the same endpoint, while
    // legacy requests remain compatible with the pre-extension transport.
    config.legacy_session_mode = false;
    config.json_response = true;
    config.max_request_body_bytes = max_request_body_bytes;
    // Allow any host (production should restrict via reverse proxy).
    config.allowed_hosts = vec![];

    let legacy_session_mode = config.legacy_session_mode;
    StreamableHttpService::new(
        move || {
            Ok(
                DccMcpHandler::new(server_state.clone(), registry_context.clone())
                    .with_stateful_sessions(legacy_session_mode),
            )
        },
        session_manager,
        config,
    )
}

async fn dispatch_request(
    request: Request<Body>,
    service: StreamableHttpService<DccMcpHandler, LocalSessionManager>,
    server_state: Arc<dcc_mcp_http_server::ServerState>,
    registry_context: Arc<RegistryContext>,
    max_request_body_bytes: usize,
) -> Result<Response<Body>, std::convert::Infallible> {
    if request.method() != http::Method::POST {
        return service
            .oneshot(request)
            .await
            .map(|response| response.map(Body::new));
    }
    let (mut parts, body) = request.into_parts();
    let body = match read_bounded_body(body, max_request_body_bytes).await {
        Ok(body) => body,
        Err(response) => return Ok(response),
    };
    let parsed = serde_json::from_slice::<Value>(&body).ok();

    #[cfg(feature = "mcp-2026-07-28")]
    {
        use dcc_mcp_jsonrpc::{
            InboundRoute, JsonRpcResponse, MCP_PROTOCOL_VERSION_HEADER, ProtocolRequestHints,
            SUPPORTED_MODERN_PROTOCOL_VERSIONS, classify_protocol_request,
        };
        let header = |name: &str| {
            let values: Vec<_> = parts
                .headers
                .get_all(name)
                .iter()
                .map(|value| value.to_str().unwrap_or("\0").trim_matches([' ', '\t']))
                .collect();
            (!values.is_empty()).then(|| values.join(", "))
        };
        let version = header(MCP_PROTOCOL_VERSION_HEADER);
        let method = header("Mcp-Method");
        let name = header("Mcp-Name");
        if let Some(parsed) = parsed.as_ref() {
            let hints = ProtocolRequestHints {
                protocol_version: version.as_deref(),
                method: method.as_deref(),
                name: name.as_deref(),
                ..Default::default()
            };
            match classify_protocol_request(
                "POST",
                hints,
                parsed,
                SUPPORTED_MODERN_PROTOCOL_VERSIONS,
            ) {
                Ok(InboundRoute::Modern(request)) => {
                    if request.id.is_none() {
                        return Ok(empty_response(StatusCode::ACCEPTED));
                    }
                    if request.method == "initialize" {
                        return Ok(json_response(
                            JsonRpcResponse::method_not_found(request.id, "initialize"),
                            StatusCode::NOT_FOUND,
                        ));
                    }
                    let handler = DccMcpHandler::new((*server_state).clone(), registry_context);
                    if let Some(error) = handler.modern_parameter_error(&request) {
                        return Ok(json_response(error, StatusCode::OK));
                    }
                    let preflight = dcc_mcp_http_server::stateless::parameter_header_error(
                        &server_state,
                        &request,
                        header,
                    );
                    if let Some((error, bad_request)) = preflight {
                        return Ok(json_response(
                            error,
                            if bad_request {
                                StatusCode::BAD_REQUEST
                            } else {
                                StatusCode::OK
                            },
                        ));
                    }
                    parts.headers.remove(dcc_mcp_jsonrpc::MCP_SESSION_HEADER);
                    let mut response = service
                        .oneshot(Request::from_parts(parts, Body::from(body)))
                        .await?
                        .map(Body::new);
                    response
                        .headers_mut()
                        .entry(MCP_PROTOCOL_VERSION_HEADER)
                        .or_insert(HeaderValue::from_static("2026-07-28"));
                    return Ok(response);
                }
                Ok(InboundRoute::Legacy)
                    if parsed.is_array()
                        && version.as_deref().is_some_and(|rev| rev >= "2026-07-28") =>
                {
                    return Ok(json_response(
                        JsonRpcResponse::invalid_request(),
                        StatusCode::BAD_REQUEST,
                    ));
                }
                Ok(InboundRoute::Legacy) => {}
                Err(error) => return Ok(json_response(*error, StatusCode::BAD_REQUEST)),
            }
        } else if version
            .as_deref()
            .is_some_and(|value| value >= "2026-07-28")
        {
            return Ok(json_response(
                JsonRpcResponse::parse_error(),
                StatusCode::BAD_REQUEST,
            ));
        }
    }

    if let Some(message) = &parsed {
        // The previous RMCP mount acknowledged legacy client replies without
        // dispatch and rejected legacy batches with HTTP 415.
        if message.get("method").is_none()
            && (message.get("result").is_some() || message.get("error").is_some())
        {
            return Ok(empty_response(StatusCode::ACCEPTED));
        }
        if message.is_array() {
            return Ok(empty_response(StatusCode::UNSUPPORTED_MEDIA_TYPE));
        }
    }

    if let Some(message) = parsed.as_ref()
        && message.get("method").and_then(Value::as_str)
            == Some(dcc_mcp_jsonrpc::COMPLETION_COMPLETE_METHOD)
    {
        let completions_enabled = (server_state.features.enable_resources
            && registry_context.resource_provider.is_some())
            || (server_state.features.enable_prompts && registry_context.prompt_provider.is_some());
        if completions_enabled
            && let Err(reason) = dcc_mcp_jsonrpc::validate_complete_params(message.get("params"))
        {
            let id = message.get("id").cloned();
            if id.is_some() {
                let error = dcc_mcp_jsonrpc::JsonRpcResponse::invalid_params(id, reason);
                return Ok(legacy_json_response(error, StatusCode::OK));
            }
            return Ok(empty_response(StatusCode::ACCEPTED));
        }
    }

    let is_initialize = parsed
        .as_ref()
        .and_then(|value| value.get("method"))
        .and_then(Value::as_str)
        == Some("initialize");
    if is_initialize {
        parts
            .headers
            .remove(dcc_mcp_jsonrpc::MCP_PROTOCOL_VERSION_HEADER);
    }
    let response = service
        .oneshot(Request::from_parts(parts, Body::from(body)))
        .await?
        .map(Body::new);
    if let Some(parsed) = parsed.as_ref().filter(|_| is_initialize) {
        return Ok(
            normalize_legacy_initialize_response(response, parsed, max_request_body_bytes).await,
        );
    }
    Ok(response)
}

fn empty_response(status: StatusCode) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::empty())
        .expect("valid empty MCP HTTP response")
}

async fn normalize_legacy_initialize_response(
    response: Response<Body>,
    request: &Value,
    max_request_body_bytes: usize,
) -> Response<Body> {
    let requested = request
        .pointer("/params/protocolVersion")
        .and_then(Value::as_str);
    let negotiated = dcc_mcp_jsonrpc::negotiate_protocol_version(requested);
    let (parts, body) = response.into_parts();
    let body = match to_bytes(body, max_request_body_bytes).await {
        Ok(body) => body,
        Err(_) => return Response::from_parts(parts, Body::empty()),
    };
    let mut payload = match serde_json::from_slice::<Value>(&body) {
        Ok(payload) => payload,
        Err(_) => return Response::from_parts(parts, Body::from(body)),
    };
    if payload.pointer("/result/protocolVersion").is_some() {
        payload["result"]["protocolVersion"] = Value::String(negotiated.to_string());
    }
    Response::from_parts(parts, Body::from(payload.to_string()))
}

/// The same bounded stream read protects both feature configurations. In
/// particular rmcp must not turn an unknown-length overflow into HTTP 500.
async fn read_bounded_body(body: Body, limit: usize) -> Result<Bytes, Response<Body>> {
    to_bytes(body, limit).await.map_err(|error| {
        Response::builder()
            .status(if body_limit_exceeded(&error) {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            })
            .body(Body::empty())
            .expect("valid body-read response")
    })
}

fn body_limit_exceeded(error: &(dyn std::error::Error + 'static)) -> bool {
    // The router's RequestBodyLimitLayer and axum Body each wrap the stream
    // error. Follow its typed source chain rather than matching one wrapper
    // depth or depending on an unstable diagnostic string.
    let mut current = Some(error);
    while let Some(error) = current {
        if error.is::<http_body_util::LengthLimitError>() {
            return true;
        }
        current = error.source();
    }
    false
}

fn legacy_json_response(response: impl serde::Serialize, status: StatusCode) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&response).expect("JSON-RPC error serializes"),
        ))
        .expect("valid response")
}

#[cfg(feature = "mcp-2026-07-28")]
fn json_response(response: impl serde::Serialize, status: StatusCode) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "application/json")
        .header(dcc_mcp_jsonrpc::MCP_PROTOCOL_VERSION_HEADER, "2026-07-28")
        .body(Body::from(
            serde_json::to_vec(&response).expect("JSON-RPC error serializes"),
        ))
        .expect("valid response")
}

#[cfg(all(test, feature = "mcp-2026-07-28"))]
mod tests {
    use dcc_mcp_jsonrpc::{ProtocolMode, ProtocolRequestHints, select_protocol_mode_from_headers};

    #[test]
    fn explicit_2026_header_uses_stateless_dispatch() {
        assert_eq!(
            select_protocol_mode_from_headers(ProtocolRequestHints {
                protocol_version: Some("2026-07-28"),
                ..Default::default()
            }),
            ProtocolMode::Stateless
        );
    }

    #[test]
    fn absent_or_legacy_header_uses_legacy_dispatch() {
        for protocol_version in [None, Some("2025-06-18"), Some("2025-03-26")] {
            assert_eq!(
                select_protocol_mode_from_headers(ProtocolRequestHints {
                    protocol_version,
                    ..Default::default()
                }),
                ProtocolMode::Session
            );
        }
    }
}
