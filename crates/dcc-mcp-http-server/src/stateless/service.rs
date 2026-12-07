//! Tests through the production RMCP handler and SDK HTTP transport.

use crate::{
    rmcp_handler::{DccMcpHandler, RegistryContext},
    server_state::ServerState,
    skill_catalog_provider::SkillCatalogProvider,
};
use dcc_mcp_jsonrpc::JsonRpcRequest;
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

pub(super) struct StatelessMcpService {
    state: ServerState,
    registry_context: Arc<RegistryContext>,
}

#[derive(Debug)]
pub(super) enum StatelessDispatchOutcome {
    Notification,
    Response(Value),
    InvalidEnvelope(Value),
    MethodNotFound(Value),
}

impl StatelessDispatchOutcome {
    pub(super) fn into_response(self) -> Option<Value> {
        match self {
            Self::Notification => None,
            Self::Response(value) | Self::InvalidEnvelope(value) | Self::MethodNotFound(value) => {
                Some(value)
            }
        }
    }
}

impl StatelessMcpService {
    pub(super) fn new(state: ServerState, registry_context: Arc<RegistryContext>) -> Self {
        Self {
            state,
            registry_context,
        }
    }

    pub(super) async fn handle_request(&self, request: &JsonRpcRequest) -> Option<Value> {
        self.handle_request_with_outcome(request)
            .await
            .into_response()
    }

    pub(super) async fn handle_request_with_outcome(
        &self,
        request: &JsonRpcRequest,
    ) -> StatelessDispatchOutcome {
        if request.id.is_none() {
            return StatelessDispatchOutcome::Notification;
        }
        let state = self.state.clone();
        let mut context = (*self.registry_context).clone();
        if state.features.enable_resources && state.features.enable_skills_extension {
            context
                .skill_provider
                .get_or_insert_with(|| Arc::new(SkillCatalogProvider));
        }
        let context = Arc::new(context);
        let handler = DccMcpHandler::new(state.clone(), context.clone());
        if let Some(error) = handler.modern_parameter_error(request) {
            return StatelessDispatchOutcome::Response(serde_json::to_value(error).unwrap());
        }
        let service = StreamableHttpService::new(
            move || Ok(DccMcpHandler::new(state.clone(), context.clone())),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .with_json_response(true),
        );
        let mut http = Request::post("/mcp")
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("Mcp-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", &request.method);
        if let Some(name) = request.params.as_ref().and_then(|params| {
            let field = match request.method.as_str() {
                "tools/call" | "prompts/get" => "name",
                "resources/read" => "uri",
                "tasks/get" | "tasks/update" | "tasks/cancel" => "taskId",
                _ => return None,
            };
            params.get(field).and_then(Value::as_str)
        }) {
            http = http.header("Mcp-Name", dcc_mcp_jsonrpc::encode_mcp_header_value(name));
        }
        let body = serde_json::to_vec(request).unwrap();
        let reply = service
            .oneshot(http.body(Full::new(bytes::Bytes::from(body))).unwrap())
            .await
            .unwrap();
        let status = reply.status();
        if status == StatusCode::ACCEPTED {
            return StatelessDispatchOutcome::Notification;
        }
        let body = reply.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&body).unwrap_or_else(
            |_| serde_json::json!({"transportError": String::from_utf8_lossy(&body)}),
        );
        match status {
            StatusCode::NOT_FOUND => StatelessDispatchOutcome::MethodNotFound(body),
            StatusCode::BAD_REQUEST => StatelessDispatchOutcome::InvalidEnvelope(body),
            _ => StatelessDispatchOutcome::Response(body),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rmcp_tool_call_dispatch::dispatch_rmcp_tool_call;

    use std::sync::Arc;

    use dcc_mcp_actions::{ToolDispatcher, ToolRegistry};
    use dcc_mcp_jsonrpc::{MCP_PROTOCOL_VERSION_2026_07_28, SERVER_INFO_META_KEY, error_codes};
    use dcc_mcp_skill_rest::StaticReadiness;
    use dcc_mcp_skills::SkillCatalog;
    use serde_json::json;

    fn make_service() -> StatelessMcpService {
        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(registry, dispatcher, catalog).build();
        let registry_context = Arc::new(RegistryContext {
            skill_provider: None,
            resource_provider: None,
            skill_provider: None,
            prompt_provider: None,
            readiness: Arc::new(StaticReadiness::fully_ready()),
            on_skill_catalog_mutated: Arc::new(|| {}),
        });
        StatelessMcpService::new(state, registry_context)
    }

    fn make_request(method: &str, id: Value, params: Option<Value>) -> JsonRpcRequest {
        let mut params = params.unwrap_or_else(|| json!({}));
        params["_meta"] = json!({
            dcc_mcp_jsonrpc::PROTOCOL_VERSION_META_KEY: "2026-07-28",
            dcc_mcp_jsonrpc::CLIENT_CAPABILITIES_META_KEY: {}
        });
        JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            method: method.to_string(),
            params: Some(params),
        }
    }

    #[tokio::test]
    async fn server_discover_returns_capabilities() {
        let svc = make_service();
        let req = make_request("server/discover", json!(1), None);
        let resp = svc.handle_request(&req).await.expect("has id");

        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], 1);
        let result = &resp["result"];
        assert_eq!(
            result["supportedVersions"],
            json!([MCP_PROTOCOL_VERSION_2026_07_28])
        );
        assert_eq!(
            result["_meta"][SERVER_INFO_META_KEY]["name"],
            "dcc-mcp-http"
        );
        assert!(result.get("protocolVersion").is_none());
        assert!(result.get("serverInfo").is_none());
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["ttlMs"], 0);
        assert_eq!(result["cacheScope"], "private");
        assert!(result["capabilities"]["tools"].is_object());
        assert!(result["capabilities"].get("tasks").is_none());
        assert!(result["instructions"].is_string());
    }

    #[tokio::test]
    async fn discovery_advertises_only_implemented_stateless_capabilities() {
        for enable_resources in [false, true] {
            for enable_prompts in [false, true] {
                let mut svc = make_service();
                // The skills extension is served through `resources/read`,
                // so switch it off to isolate the provider-driven surface.
                svc.state.features.enable_skills_extension = false;
                svc.state.features.enable_resources = enable_resources;
                svc.state.features.enable_prompts = enable_prompts;
                let req = make_request("server/discover", json!("capabilities"), None);
                let resp = svc.handle_request(&req).await.expect("has id");

                assert_eq!(
                    resp["result"]["capabilities"],
                    json!({"tools": {"listChanged": false}, "extensions": {"io.modelcontextprotocol/tasks": {}}}),
                    "resources={enable_resources}, prompts={enable_prompts}"
                );
            }
        }
    }

    /// Acceptance: `server/discover` carries both `resources` and the
    /// `io.modelcontextprotocol/skills` extension.
    #[tokio::test]
    async fn discovery_declares_resources_and_the_skills_extension_together() {
        let svc = make_service();
        let req = make_request("server/discover", json!("capabilities"), None);
        let resp = svc.handle_request(&req).await.expect("has id");
        let capabilities = &resp["result"]["capabilities"];

        assert!(capabilities["resources"].is_object(), "{capabilities}");
        let skills = &capabilities["extensions"]["io.modelcontextprotocol/skills"];
        assert_eq!(skills["directoryRead"], true, "{capabilities}");
    }

    /// A server must not declare an extension it does not serve.
    #[tokio::test]
    async fn discovery_omits_the_skills_extension_when_disabled() {
        let mut svc = make_service();
        svc.state.features.enable_skills_extension = false;
        let req = make_request("server/discover", json!("capabilities"), None);
        let resp = svc.handle_request(&req).await.expect("has id");
        let capabilities = &resp["result"]["capabilities"];

        assert!(
            capabilities["extensions"]
                .get("io.modelcontextprotocol/skills")
                .is_none(),
            "{capabilities}"
        );
        assert!(capabilities.get("resources").is_none(), "{capabilities}");
    }

    #[tokio::test]
    async fn unadvertised_stateless_methods_remain_unsupported() {
        let mut svc = make_service();
        // With the extension off, its methods are unknown methods and the
        // resources surface follows the provider (absent here).
        svc.state.features.enable_skills_extension = false;
        for method in [
            "resources/read",
            "resources/directory/read",
            "skills/list",
            "skills/get",
            "prompts/get",
            "subscriptions/listen",
        ] {
            let req = make_request(method, json!(method), Some(json!({})));
            let resp = svc.handle_request(&req).await.expect("has id");
            assert_eq!(
                resp["error"]["code"],
                error_codes::METHOD_NOT_FOUND,
                "{method}"
            );
            assert!(resp.get("result").is_none(), "{method}");
        }
    }

    /// With the extension declared, its three methods are recognized: a bad
    /// URI is an invalid-params error, never an unknown method.
    #[tokio::test]
    async fn declared_skills_methods_are_recognized() {
        let svc = make_service();
        let cases = [
            ("skills/list", json!({})),
            ("skills/get", json!({"uri": "skill://nope/SKILL.md"})),
            (
                "resources/directory/read",
                json!({"uri": "skill://nope/templates"}),
            ),
        ];
        for (method, params) in cases {
            let req = make_request(method, json!(method), Some(params));
            let resp = svc.handle_request(&req).await.expect("has id");
            assert_ne!(
                resp["error"]["code"],
                error_codes::METHOD_NOT_FOUND,
                "{method}: {resp}"
            );
        }
    }

    #[tokio::test]
    async fn server_discover_has_no_session_artifacts() {
        let svc = make_service();
        let req = make_request("server/discover", json!("disc"), None);
        let resp = svc.handle_request(&req).await.expect("has id");

        // Must not include session-scoped fields.
        let result = &resp["result"];
        assert!(result.get("sessionId").is_none());
        assert!(result["capabilities"].get("elicitation").is_none());
        assert!(result["capabilities"].get("logging").is_none());
    }

    #[tokio::test]
    async fn tools_list_returns_paginated_result() {
        let svc = make_service();
        let req = make_request("tools/list", json!(2), None);
        let resp = svc.handle_request(&req).await.expect("has id");

        let tools = resp["result"]["tools"].as_array().expect("tools array");
        // Core tools are always present (search_tools, load_skill, etc.)
        assert!(!tools.is_empty());
    }

    #[tokio::test]
    async fn unknown_method_returns_method_not_found() {
        let svc = make_service();
        let req = make_request("initialize", json!(3), None);
        let outcome = svc.handle_request_with_outcome(&req).await;
        assert!(matches!(
            outcome,
            StatelessDispatchOutcome::MethodNotFound(_)
        ));
        let resp = outcome.into_response().expect("has id");
        assert_eq!(resp["error"]["code"], error_codes::METHOD_NOT_FOUND);
    }

    #[tokio::test]
    async fn modern_ping_is_not_a_protocol_method() {
        let svc = make_service();
        let req = make_request("ping", json!(4), None);
        let resp = svc.handle_request(&req).await.expect("has id");
        assert_eq!(resp["error"]["code"], error_codes::METHOD_NOT_FOUND);
    }

    #[tokio::test]
    async fn notification_returns_none() {
        let svc = make_service();
        // Notifications have no id.
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: None,
            method: "notifications/initialized".to_string(),
            params: None,
        };
        let resp = svc.handle_request(&req).await;
        assert!(resp.is_none());
    }

    #[tokio::test]
    async fn tools_call_missing_name_returns_invalid_params() {
        let svc = make_service();
        let req = make_request("tools/call", json!(5), Some(json!({"arguments": {}})));
        let outcome = svc.handle_request_with_outcome(&req).await;
        assert!(matches!(outcome, StatelessDispatchOutcome::Response(_)));
        let resp = outcome.into_response().expect("has id");
        assert_eq!(resp["error"]["code"], error_codes::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn tools_call_unknown_tool_returns_error_result() {
        let svc = make_service();
        let req = make_request(
            "tools/call",
            json!(6),
            Some(json!({"name": "non_existent_tool_xyz", "arguments": {}})),
        );
        let resp = svc.handle_request(&req).await.expect("has id");
        // dispatch_rmcp_tool_call returns Ok(CallToolResult { is_error: true })
        // for unknown tools rather than Err.
        let result = &resp["result"];
        assert_eq!(result["isError"], true);
        assert_eq!(result["resultType"], "complete");
        assert!(result["_meta"][SERVER_INFO_META_KEY].is_object());
        assert!(result.get("ttlMs").is_none());
    }

    #[tokio::test]
    async fn modern_argument_shape_rejects_before_handler_without_changing_legacy_coercion() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let svc = make_service();
        let calls = Arc::new(AtomicUsize::new(0));
        svc.state
            .registry
            .register_action(dcc_mcp_actions::ToolMeta {
                name: "bounded_probe".into(),
                input_schema: json!({"type":"object","properties":{}}),
                ..Default::default()
            });
        let observed = calls.clone();
        svc.state
            .dispatcher
            .register_handler("bounded_probe", move |_| {
                observed.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"ok":true}))
            });
        for arguments in [json!(null), json!("{}"), json!([]), json!(false)] {
            let request = make_request(
                "tools/call",
                json!("invalid"),
                Some(json!({"name":"bounded_probe","arguments":arguments})),
            );
            let response = svc.handle_request(&request).await.unwrap();
            assert_eq!(response["error"]["code"], error_codes::INVALID_PARAMS);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for params in [
            json!({"name":"bounded_probe"}),
            json!({"name":"bounded_probe","arguments":{}}),
        ] {
            let request = make_request("tools/call", json!("valid"), Some(params));
            let response = svc.handle_request(&request).await.unwrap();
            assert_ne!(response["result"]["isError"], true, "{response}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let legacy = dispatch_rmcp_tool_call(
            &svc.state,
            &svc.registry_context,
            None,
            "bounded_probe",
            Some(json!("{}")),
            None,
        )
        .await
        .unwrap();
        assert!(!legacy.is_error);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}
