//! Unified local/remote DCC control-plane router.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::control_plane::client::DccMcpClient;
use crate::control_plane::instance_selection::{
    InstanceSelectionError, instance_field, select_instances,
};
use crate::control_plane::profile::GatewayTarget;
use crate::control_plane::types::{
    CallRequest, DescribeRequest, DirectCallRequest, Endpoint, LoadSkillRequest,
    ReloadSkillsRequest, SearchRequest, StopInstanceRequest, WaitReadyRequest,
};
use crate::control_plane::{local_control, local_registry};

const RELOAD_SKILLS_TOOL: &str = "dcc_admin__reload_skills";

#[derive(Debug, Clone)]
pub struct DccControlPlane {
    target: GatewayTarget,
    endpoint: Endpoint,
    registry_dir: PathBuf,
}

impl DccControlPlane {
    #[must_use]
    pub fn new(target: GatewayTarget, endpoint: Endpoint, registry_dir: PathBuf) -> Self {
        Self {
            target,
            endpoint,
            registry_dir,
        }
    }

    /// Construct a local control plane backed by the default `FileRegistry` directory.
    pub fn local_default() -> anyhow::Result<Self> {
        Ok(Self::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:9765"),
            dcc_mcp_gateway_ensure::default_registry_dir()?,
        ))
    }

    /// Construct a remote control plane targeting an explicit gateway URL.
    pub fn remote(name: impl Into<String>, base_url: impl Into<String>) -> anyhow::Result<Self> {
        let endpoint = Endpoint::new(base_url);
        Ok(Self::new(
            GatewayTarget::Remote {
                name: name.into(),
                endpoint: endpoint.clone(),
            },
            endpoint,
            dcc_mcp_gateway_ensure::default_registry_dir()?,
        ))
    }

    #[must_use]
    pub fn target(&self) -> &GatewayTarget {
        &self.target
    }

    #[must_use]
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    #[must_use]
    pub fn registry_dir(&self) -> &PathBuf {
        &self.registry_dir
    }

    pub async fn list_instances(&self) -> anyhow::Result<Value> {
        if self.target.is_local() {
            local_registry::list_local_instances(self.registry_dir.clone())
        } else {
            self.gateway_client()
                .list_instances()
                .await
                .map_err(Into::into)
        }
    }

    pub async fn search(&self, request: SearchRequest) -> anyhow::Result<Value> {
        if self.target.is_local() {
            match local_control::search_local(self.registry_dir.clone(), request.clone()).await {
                Ok(value) => Ok(value),
                Err(local_err) if local_control::is_direct_discovery_unsupported(&local_err) => {
                    match self.gateway_client().search(request).await {
                        Ok(value) => Ok(value),
                        Err(_) => Err(local_err),
                    }
                }
                Err(local_err) => Err(local_err),
            }
        } else {
            self.gateway_client()
                .search(request)
                .await
                .map_err(Into::into)
        }
    }

    pub async fn describe(&self, tool_slug: String) -> anyhow::Result<Value> {
        if self.target.is_local() {
            match local_control::describe_local(self.registry_dir.clone(), tool_slug.clone()).await
            {
                Ok(value) => Ok(value),
                Err(local_err) if local_control::is_direct_discovery_unsupported(&local_err) => {
                    match self
                        .gateway_client()
                        .describe(DescribeRequest { tool_slug })
                        .await
                    {
                        Ok(value) => Ok(value),
                        Err(_) => Err(local_err),
                    }
                }
                Err(local_err) => Err(local_err),
            }
        } else {
            self.gateway_client()
                .describe(DescribeRequest { tool_slug })
                .await
                .map_err(Into::into)
        }
    }

    pub async fn load_skill(&self, request: LoadSkillRequest) -> anyhow::Result<Value> {
        if self.target.is_local() {
            local_control::load_skill_local(self.registry_dir.clone(), request.body).await
        } else {
            self.gateway_client()
                .load_skill(request)
                .await
                .map_err(Into::into)
        }
    }

    pub async fn call(
        &self,
        tool_slug: String,
        dcc_type: Option<String>,
        instance_id: Option<String>,
        arguments: Value,
        meta: Option<Value>,
    ) -> anyhow::Result<Value> {
        if self.target.is_local() {
            return local_control::call_local(
                self.registry_dir.clone(),
                tool_slug,
                dcc_type,
                instance_id,
                arguments,
                meta,
            )
            .await;
        }

        let client = self.gateway_client();
        match (dcc_type, instance_id) {
            (Some(dcc_type), Some(instance_id)) => client
                .direct_call(DirectCallRequest {
                    dcc_type,
                    instance_id,
                    backend_tool: tool_slug,
                    arguments,
                    meta,
                })
                .await
                .map_err(Into::into),
            (None, None) => client
                .call(CallRequest {
                    tool_slug,
                    arguments,
                    meta,
                })
                .await
                .map_err(Into::into),
            _ => anyhow::bail!(
                "call requires both --dcc-type and --instance-id for direct backend-tool calls"
            ),
        }
    }

    pub async fn wait_ready(&self, request: WaitReadyRequest) -> anyhow::Result<Value> {
        if self.target.is_local() {
            local_control::wait_ready_local(self.registry_dir.clone(), request).await
        } else {
            self.gateway_client()
                .wait_ready(request)
                .await
                .map_err(Into::into)
        }
    }

    pub async fn reload_skills(&self, request: ReloadSkillsRequest) -> anyhow::Result<Value> {
        if self.target.is_local() {
            local_control::reload_skills_local(self.registry_dir.clone(), request).await
        } else {
            self.reload_skills_remote(request).await
        }
    }

    pub async fn stop_instance(&self, request: StopInstanceRequest) -> anyhow::Result<Value> {
        if self.target.is_local() {
            local_control::stop_instance_local(self.registry_dir.clone(), request).await
        } else {
            self.gateway_client()
                .stop_instance(request)
                .await
                .map_err(Into::into)
        }
    }

    async fn reload_skills_remote(&self, request: ReloadSkillsRequest) -> anyhow::Result<Value> {
        let client = self.gateway_client();
        let inventory = client.list_instances().await?;
        let targets = select_remote_instances(
            &inventory,
            request.dcc_type.as_deref(),
            request.instance_id.as_deref(),
        )?;
        let mut results = Vec::new();

        for instance in targets {
            let dcc_type = instance_field(&instance, "dcc_type")
                .or_else(|| instance_field(&instance, "dcc"))
                .ok_or_else(|| anyhow::anyhow!("gateway instance row is missing dcc_type"))?
                .to_string();
            let instance_id = instance_field(&instance, "instance_id")
                .ok_or_else(|| anyhow::anyhow!("gateway instance row is missing instance_id"))?
                .to_string();
            let result = client
                .direct_call(DirectCallRequest {
                    dcc_type: dcc_type.clone(),
                    instance_id: instance_id.clone(),
                    backend_tool: RELOAD_SKILLS_TOOL.to_string(),
                    arguments: json!({}),
                    meta: None,
                })
                .await?;
            results.push(json!({
                "dcc_type": dcc_type,
                "instance_id": instance_id,
                "instance_short": instance.get("instance_short").cloned().unwrap_or(Value::Null),
                "backend_tool": RELOAD_SKILLS_TOOL,
                "result": result,
                "source": "gateway",
            }));
        }

        Ok(json!({
            "ok": true,
            "reloaded": true,
            "count": results.len(),
            "results": results,
            "source": "gateway",
        }))
    }

    #[must_use]
    pub fn gateway_client(&self) -> DccMcpClient {
        DccMcpClient::new(self.endpoint.clone())
    }
}

fn select_remote_instances(
    inventory: &Value,
    dcc_type: Option<&str>,
    instance_hint: Option<&str>,
) -> anyhow::Result<Vec<Value>> {
    let matches = select_instances(inventory, dcc_type, instance_hint)?;
    if matches.is_empty() {
        anyhow::bail!("no remote DCC instance matched the request");
    }
    if instance_hint
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
        && matches.len() > 1
    {
        return Err(InstanceSelectionError::Ambiguous {
            candidates: matches,
        }
        .into());
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;
    use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
    use tokio::net::TcpListener;

    async fn spawn_axum(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), handle)
    }

    fn dispatch_only_sidecar_app(tool_name: &'static str) -> axum::routing::MethodRouter {
        post(move |Json(req): Json<Value>| async move {
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-03-26",
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "dcc-mcp-sidecar", "version": "0.22.5" }
                    }
                })),
                "tools/call" => {
                    let name = req
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name == tool_name {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": "{\"created\":true}" }],
                                "isError": false
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": format!("Unknown tool: {name}") }],
                                "isError": true
                            }
                        }))
                    }
                }
                other => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32601,
                        "message": format!("method not found: {other:?}")
                    }
                })),
            }
        })
    }

    fn discovery_mcp_app(
        tool_name: &'static str,
        description: &'static str,
    ) -> axum::routing::MethodRouter {
        post(move |Json(req): Json<Value>| async move {
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-03-26",
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "dcc-mcp-discovery", "version": "0.22.5" }
                    }
                })),
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [{
                            "name": tool_name,
                            "description": description,
                            "inputSchema": { "type": "object", "properties": {} }
                        }]
                    }
                })),
                "tools/call" => {
                    let name = req
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name == "search_tools" {
                        let payload = json!({
                            "tools": [{
                                "name": tool_name,
                                "description": description
                            }]
                        });
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": payload.to_string() }],
                                "isError": false
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "not found" }
                        }))
                    }
                }
                _ => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": "not found" }
                })),
            }
        })
    }

    fn register_sidecar(
        registry_dir: &std::path::Path,
        dcc_type: &str,
        sidecar_base: &str,
        discovery_base: Option<&str>,
    ) -> (FileRegistry, ServiceEntry) {
        let registry = FileRegistry::new(registry_dir).unwrap();
        let port = sidecar_base
            .rsplit(':')
            .next()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(18080);
        let mut entry = ServiceEntry::new(dcc_type, "127.0.0.1", port);
        entry.status = ServiceStatus::Available;
        entry
            .metadata
            .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
        entry
            .metadata
            .insert("dispatch_status".into(), "ready".into());
        entry
            .metadata
            .insert("mcp_url".into(), format!("{sidecar_base}/mcp"));
        if let Some(disc) = discovery_base {
            entry
                .metadata
                .insert("discovery_mcp_url".into(), format!("{disc}/mcp"));
        }
        registry.register(entry.clone()).unwrap();
        (registry, entry)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_sidecar_uses_discovery_mcp_url_for_search_and_describe_and_mcp_url_for_call() {
        let dir = tempfile::tempdir().unwrap();
        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            dispatch_only_sidecar_app("maya_primitives__create_sphere"),
        ))
        .await;
        let (discovery_base, _h2) = spawn_axum(Router::new().route(
            "/mcp",
            discovery_mcp_app("maya_primitives__create_sphere", "Create a polygon sphere"),
        ))
        .await;
        let (_reg, entry) =
            register_sidecar(dir.path(), "maya", &sidecar_base, Some(&discovery_base));

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        // 1. search with query
        let hits = cp
            .search(SearchRequest {
                query: Some("sphere".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(hits["total"], 1);
        assert_eq!(hits["source"], "local_mcp");
        let slug = hits["hits"][0]["slug"].as_str().unwrap().to_string();

        // 2. search without query (uses tools/list on discovery_mcp_url)
        let listed = cp
            .search(SearchRequest {
                query: None,
                dcc_type: Some("maya".into()),
                instance_id: Some(crate::control_plane::local_instance::instance_short(&entry)),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(listed["total"], 1);

        // 3. describe (uses tools/list on discovery_mcp_url, returns sidecar mcp_url)
        let described = cp.describe(slug.clone()).await.unwrap();
        assert_eq!(described["tool"]["name"], "maya_primitives__create_sphere");
        assert_eq!(
            described["record"]["mcp_url"],
            format!("{sidecar_base}/mcp")
        );

        // 4. call still routes to sidecar mcp_url
        let called = cp.call(slug, None, None, json!({}), None).await.unwrap();
        assert_eq!(called["success"], true);
    }

    fn recording_mcp_app(
        server_name: &'static str,
        allowed_tools: &'static [&'static str],
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) -> axum::routing::MethodRouter {
        post(move |Json(req): Json<Value>| {
            let calls = calls.clone();
            async move {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": { "listChanged": false } },
                            "serverInfo": { "name": server_name, "version": "0.22.5" }
                        }
                    })),
                    "tools/call" => {
                        let name = req
                            .pointer("/params/name")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        calls.lock().unwrap().push(name.to_string());
                        if allowed_tools.contains(&name) {
                            let body = json!({ "endpoint": server_name, "tool": name });
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [{ "type": "text", "text": body.to_string() }],
                                    "isError": false
                                }
                            }))
                        } else {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {
                                    "code": -32601,
                                    "message": format!("Unknown tool on {server_name}: {name}")
                                }
                            }))
                        }
                    }
                    other => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32601,
                            "message": format!("method not found: {other:?}")
                        }
                    })),
                }
            }
        })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_split_endpoint_routes_only_exact_skill_discovery_tools_to_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let dispatch_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let discovery_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            recording_mcp_app(
                "dispatch",
                &[
                    "load_skill",
                    "get_skill_info",
                    "maya_primitives__create_sphere",
                    "maya_utils__list_skills",
                ],
                dispatch_calls.clone(),
            ),
        ))
        .await;
        let (discovery_base, _h2) = spawn_axum(Router::new().route(
            "/mcp",
            recording_mcp_app(
                "discovery",
                &["list_skills", "search_skills"],
                discovery_calls.clone(),
            ),
        ))
        .await;
        let (_reg, entry) =
            register_sidecar(dir.path(), "maya", &sidecar_base, Some(&discovery_base));
        let short = crate::control_plane::local_instance::instance_short(&entry);

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        // Exact skill discovery tools route to discovery_mcp_url (slug and direct forms).
        let list_res = cp
            .call(
                format!("maya.{short}.list_skills"),
                None,
                None,
                json!({}),
                None,
            )
            .await
            .unwrap();
        assert_eq!(list_res["success"], true);
        let search_res = cp
            .call(
                "search_skills".into(),
                Some("maya".into()),
                Some(short.clone()),
                json!({ "query": "sphere" }),
                None,
            )
            .await
            .unwrap();
        assert_eq!(search_res["success"], true);

        // Non-discovery tools stay on dispatch mcp_url.
        for tool in [
            "load_skill",
            "get_skill_info",
            "maya_primitives__create_sphere",
            "maya_utils__list_skills",
        ] {
            let res = cp
                .call(format!("maya.{short}.{tool}"), None, None, json!({}), None)
                .await
                .unwrap();
            assert_eq!(res["success"], true, "{tool} should succeed on dispatch");
        }

        assert_eq!(
            *discovery_calls.lock().unwrap(),
            vec!["list_skills", "search_skills"]
        );
        assert_eq!(
            *dispatch_calls.lock().unwrap(),
            vec![
                "load_skill",
                "get_skill_info",
                "maya_primitives__create_sphere",
                "maya_utils__list_skills",
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_skill_discovery_call_does_not_retry_dispatch_when_discovery_errors() {
        let dir = tempfile::tempdir().unwrap();
        let dispatch_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let discovery_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            recording_mcp_app("dispatch", &["list_skills"], dispatch_calls.clone()),
        ))
        .await;
        let (discovery_base, _h2) = spawn_axum(Router::new().route(
            "/mcp",
            recording_mcp_app("discovery", &[], discovery_calls.clone()),
        ))
        .await;
        let (_reg, entry) =
            register_sidecar(dir.path(), "maya", &sidecar_base, Some(&discovery_base));
        let short = crate::control_plane::local_instance::instance_short(&entry);

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        let err = cp
            .call(
                format!("maya.{short}.list_skills"),
                None,
                None,
                json!({}),
                None,
            )
            .await;
        assert!(err.is_err(), "discovery error must not retry on dispatch");
        assert_eq!(*discovery_calls.lock().unwrap(), vec!["list_skills"]);
        assert!(dispatch_calls.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_single_endpoint_falls_back_to_mcp_url_for_skill_discovery_tools() {
        let dir = tempfile::tempdir().unwrap();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let (base, _h) = spawn_axum(Router::new().route(
            "/mcp",
            recording_mcp_app("single", &["list_skills", "search_skills"], calls.clone()),
        ))
        .await;
        let (_reg, entry) = register_sidecar(dir.path(), "blender", &base, None);
        let short = crate::control_plane::local_instance::instance_short(&entry);

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        let list_res = cp
            .call(
                format!("blender.{short}.list_skills"),
                None,
                None,
                json!({}),
                None,
            )
            .await
            .unwrap();
        assert_eq!(list_res["success"], true);
        let search_res = cp
            .call(
                "search_skills".into(),
                Some("blender".into()),
                Some(short),
                json!({ "query": "mesh" }),
                None,
            )
            .await
            .unwrap();
        assert_eq!(search_res["success"], true);
        assert_eq!(*calls.lock().unwrap(), vec!["list_skills", "search_skills"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dispatch_only_sidecar_without_gateway_errors_instead_of_returning_zero_hits() {
        let dir = tempfile::tempdir().unwrap();
        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            dispatch_only_sidecar_app("photoshop_layers__flatten"),
        ))
        .await;
        let (_reg, entry) = register_sidecar(dir.path(), "photoshop", &sidecar_base, None);
        let short = crate::control_plane::local_instance::instance_short(&entry);

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        let search_with_query = cp
            .search(SearchRequest {
                query: Some("flatten".into()),
                dcc_type: Some("photoshop".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await;
        assert!(
            search_with_query.is_err(),
            "direct search on dispatch-only sidecar must error instead of returning total: 0"
        );

        let search_without_query = cp
            .search(SearchRequest {
                query: None,
                dcc_type: Some("photoshop".into()),
                instance_id: Some(short.clone()),
                limit: Some(5),
            })
            .await;
        assert!(search_without_query.is_err());

        let describe = cp
            .describe(format!("photoshop.{short}.photoshop_layers__flatten"))
            .await;
        assert!(describe.is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dispatch_only_sidecar_falls_back_to_gateway_when_available() {
        let dir = tempfile::tempdir().unwrap();
        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            dispatch_only_sidecar_app("maya_primitives__create_sphere"),
        ))
        .await;
        let (_reg, entry) = register_sidecar(dir.path(), "maya", &sidecar_base, None);
        let short = crate::control_plane::local_instance::instance_short(&entry);

        let gw_app = Router::new()
            .route(
                "/v1/search",
                post(|| async {
                    Json(json!({
                        "total": 1,
                        "hits": [{ "slug": "maya.gw.maya_primitives__create_sphere" }],
                        "source": "gateway"
                    }))
                }),
            )
            .route(
                "/v1/describe",
                post(|| async {
                    Json(json!({
                        "tool": { "name": "maya_primitives__create_sphere" },
                        "source": "gateway"
                    }))
                }),
            );
        let (gw_base, _h2) = spawn_axum(gw_app).await;

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new(&gw_base),
            dir.path().to_path_buf(),
        );

        let hits = cp
            .search(SearchRequest {
                query: Some("sphere".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(hits["total"], 1);
        assert_eq!(hits["source"], "gateway");

        let listed = cp
            .search(SearchRequest {
                query: None,
                dcc_type: Some("maya".into()),
                instance_id: Some(short.clone()),
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["source"], "gateway");

        let described = cp
            .describe(format!("maya.{short}.maya_primitives__create_sphere"))
            .await
            .unwrap();
        assert_eq!(described["source"], "gateway");
        assert_eq!(described["tool"]["name"], "maya_primitives__create_sphere");

        // GatewayTarget::Remote continues to route directly to gateway without regression.
        let remote_cp = DccControlPlane::new(
            GatewayTarget::Remote {
                name: "gw".into(),
                endpoint: Endpoint::new(&gw_base),
            },
            Endpoint::new(&gw_base),
            dir.path().to_path_buf(),
        );
        let remote_hits = remote_cp
            .search(SearchRequest {
                query: Some("sphere".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(remote_hits["source"], "gateway");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_search_finds_untyped_loaded_skills_via_tools_list_fallback_on_legacy_server() {
        let dir = tempfile::tempdir().unwrap();

        let app = Router::new().route(
            "/mcp",
            post(|Json(req): Json<Value>| async move {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": { "listChanged": true } },
                            "serverInfo": { "name": "mock-dcc", "version": "0.22.3" }
                        }
                    })),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [{
                                "name": "shared_asset__publish",
                                "description": "Publish asset across hosts",
                                "inputSchema": { "type": "object" }
                            }]
                        }
                    })),
                    "tools/call" => {
                        let args = req
                            .pointer("/params/arguments")
                            .cloned()
                            .unwrap_or(json!({}));
                        // Simulate legacy server ToolRegistry::list_actions(dcc):
                        // untyped/cross-DCC skills are dropped when `dcc` filter is passed.
                        let has_dcc = args
                            .get("dcc")
                            .and_then(Value::as_str)
                            .is_some_and(|d| !d.is_empty());
                        let tools = if has_dcc {
                            vec![]
                        } else {
                            vec![json!({
                                "name": "shared_asset__publish",
                                "description": "Publish asset across hosts"
                            })]
                        };
                        let payload = json!({ "tools": tools, "skill_candidates": [] });
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": payload.to_string() }],
                                "isError": false
                            }
                        }))
                    }
                    _ => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "not found" }
                    })),
                }
            }),
        );

        let (base, _h) = spawn_axum(app).await;
        let (_reg, _entry) = register_sidecar(dir.path(), "maya", &base, Some(&base));

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );
        let hits = cp
            .search(SearchRequest {
                query: Some("publish".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();

        assert_eq!(hits["total"], 1);
        assert_eq!(hits["hits"][0]["backend_tool"], "shared_asset__publish");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_search_falls_back_to_tools_list_when_search_tools_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let app = Router::new().route(
            "/mcp",
            post(|Json(req): Json<Value>| async move {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": { "listChanged": true } },
                            "serverInfo": { "name": "minimal-mcp", "version": "0.22.5" }
                        }
                    })),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [
                                {
                                    "name": "load_skill",
                                    "description": "Load a skill",
                                    "inputSchema": { "type": "object" }
                                },
                                {
                                    "name": "__skill__hidden",
                                    "description": "Stub",
                                    "inputSchema": { "type": "object" }
                                },
                                {
                                    "name": "houdini_sop__scatter_points",
                                    "description": "Scatter points on geometry",
                                    "inputSchema": { "type": "object", "properties": { "count": { "type": "integer" } } }
                                }
                            ]
                        }
                    })),
                    "tools/call" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "search_tools not supported" }
                    })),
                    _ => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "not found" }
                    })),
                }
            }),
        );

        let (base, _h) = spawn_axum(app).await;
        let (_reg, _entry) = register_sidecar(dir.path(), "houdini", &base, Some(&base));

        // No gateway running; must succeed via tools/list fallback.
        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );
        let hits = cp
            .search(SearchRequest {
                query: Some("scatter".into()),
                dcc_type: Some("houdini".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(hits["total"], 1);
        assert_eq!(
            hits["hits"][0]["backend_tool"],
            "houdini_sop__scatter_points"
        );

        // Core meta-tools must be excluded from tools/list fallback matches.
        let meta_hits = cp
            .search(SearchRequest {
                query: Some("load_skill".into()),
                dcc_type: Some("houdini".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(meta_hits["total"], 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_search_filters_incompatible_unloaded_skill_candidates_while_keeping_loaded_tools()
     {
        let dir = tempfile::tempdir().unwrap();
        let app = Router::new().route(
            "/mcp",
            post(|Json(req): Json<Value>| async move {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": { "listChanged": true } },
                            "serverInfo": { "name": "mock-maya", "version": "0.22.5" }
                        }
                    })),
                    "tools/call" => {
                        let args = req
                            .pointer("/params/arguments")
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        let dcc_filter = args.get("dcc").and_then(Value::as_str);
                        let req_limit =
                            args.get("limit").and_then(Value::as_u64).unwrap_or(25) as usize;
                        let query_str = args.get("query").and_then(Value::as_str).unwrap_or("");
                        let mut tools = Vec::new();
                        if query_str == "publish" {
                            tools.push(json!({
                                "name": "shared_asset__publish",
                                "description": "Publish asset across hosts"
                            }));
                        }
                        let all_candidates = if query_str == "render" {
                            vec![
                                json!({
                                    "skill_name": "blender-cycles",
                                    "dcc": "blender",
                                    "description": "Blender Cycles render",
                                    "matching_tools": ["blender_cycles__render"]
                                }),
                                json!({
                                    "skill_name": "maya-arnold",
                                    "dcc": "maya",
                                    "description": "Maya Arnold render",
                                    "matching_tools": ["maya_arnold__render"]
                                }),
                                json!({
                                    "skill_name": "usd-export",
                                    "dcc": "any",
                                    "description": "Generic USD export",
                                    "matching_tools": ["usd_export__stage"]
                                }),
                            ]
                        } else {
                            vec![]
                        };
                        let mut skill_candidates: Vec<Value> = all_candidates
                            .into_iter()
                            .filter(|c| {
                                let cdcc = c.get("dcc").and_then(Value::as_str).unwrap_or("");
                                dcc_filter.is_none_or(|f| {
                                    cdcc.is_empty()
                                        || cdcc.eq_ignore_ascii_case("any")
                                        || cdcc.eq_ignore_ascii_case(f)
                                })
                            })
                            .collect();
                        tools.truncate(req_limit);
                        skill_candidates.truncate(req_limit.saturating_sub(tools.len()));
                        let payload = json!({
                            "tools": tools,
                            "skill_candidates": skill_candidates
                        });
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": payload.to_string() }],
                                "isError": false
                            }
                        }))
                    }
                    _ => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "not found" }
                    })),
                }
            }),
        );

        let (base, _h) = spawn_axum(app).await;
        let (_reg, _entry) = register_sidecar(dir.path(), "maya", &base, Some(&base));

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );
        let loaded_hits = cp
            .search(SearchRequest {
                query: Some("publish".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(loaded_hits["total"], 1);
        assert_eq!(
            loaded_hits["hits"][0]["backend_tool"],
            "shared_asset__publish"
        );

        let hits = cp
            .search(SearchRequest {
                query: Some("render".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(10),
            })
            .await
            .unwrap();

        let hit_arr = hits["hits"].as_array().unwrap();
        assert_eq!(hits["total"], 2);
        assert!(hit_arr.iter().any(|h| h["skill_name"] == "maya-arnold"));
        assert!(hit_arr.iter().any(|h| h["skill_name"] == "usd-export"));
        assert!(
            !hit_arr.iter().any(|h| h["skill_name"] == "blender-cycles"),
            "Blender-only unloaded skill candidate must not surface for Maya: {hit_arr:?}"
        );

        // With limit=1, server must filter out blender-cycles BEFORE truncating,
        // so maya-arnold is returned rather than 0 hits.
        let limit_one = cp
            .search(SearchRequest {
                query: Some("render".into()),
                dcc_type: Some("maya".into()),
                instance_id: None,
                limit: Some(1),
            })
            .await
            .unwrap();
        assert_eq!(limit_one["total"], 1);
        assert_eq!(limit_one["hits"][0]["skill_name"], "maya-arnold");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn direct_cli_search_and_describe_include_default_python_scope_tool() {
        let dir = tempfile::tempdir().unwrap();
        let (sidecar_base, _h1) = spawn_axum(Router::new().route(
            "/mcp",
            dispatch_only_sidecar_app("preflight__list_scene_objects"),
        ))
        .await;
        // The discovery endpoint advertises a Skill with no declared DCC; the
        // server emits the default `python` scope for its tool.
        let (discovery_base, _h2) = spawn_axum(Router::new().route(
            "/mcp",
            post(|Json(req): Json<Value>| async move {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": { "listChanged": false } },
                            "serverInfo": { "name": "blender-discovery", "version": "0.22.5" }
                        }
                    })),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": [{
                            "name": "preflight__list_scene_objects",
                            "description": "Read objects in the scene",
                            "inputSchema": { "type": "object", "properties": {} },
                            "_meta": { "dcc": { "scope": "python" } }
                        }] }
                    })),
                    "tools/call" => {
                        let payload = json!({
                            "tools": [{
                                "name": "preflight__list_scene_objects",
                                "description": "Read objects in the scene",
                                "dcc": "python"
                            }]
                        });
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": payload.to_string() }],
                                "isError": false
                            }
                        }))
                    }
                    _ => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "not found" }
                    })),
                }
            }),
        ))
        .await;
        let (_reg, entry) =
            register_sidecar(dir.path(), "blender", &sidecar_base, Some(&discovery_base));

        let cp = DccControlPlane::new(
            GatewayTarget::Local,
            Endpoint::new("http://127.0.0.1:1"),
            dir.path().to_path_buf(),
        );

        let hits = cp
            .search(SearchRequest {
                query: Some("scene".into()),
                dcc_type: Some("blender".into()),
                instance_id: None,
                limit: Some(5),
            })
            .await
            .expect("CLI keyword search finds default-scope tool");
        assert_eq!(hits["total"], 1, "python-scope tool must not be filtered");
        let slug = hits["hits"][0]["slug"].as_str().unwrap().to_string();

        let described = cp
            .describe(slug)
            .await
            .expect("CLI describe resolves default-scope tool on a Blender host");
        assert_eq!(described["tool"]["name"], "preflight__list_scene_objects");
        let _ = entry;
    }
}
