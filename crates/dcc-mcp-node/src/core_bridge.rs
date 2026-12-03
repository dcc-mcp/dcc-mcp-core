//! Pure-Rust bridge backing the Node-API classes in `dcc-mcp-node`.

use std::path::PathBuf;
use std::sync::Arc;

use dcc_mcp_sdk::control_plane::{
    BatchCallRequest, DccControlPlane, Endpoint, GatewayProfileStore, GatewayTarget,
    LoadSkillRequest, ReloadSkillsRequest, SearchRequest, StopInstanceRequest, list_profiles,
    register_profile, set_current_profile,
};
use dcc_mcp_sdk::gateway_host::{
    GatewaySession, InProcessGatewayConfig, ensure_inproc_gateway_or_attach,
};
use dcc_mcp_sdk::models::ThreadAffinity;
use dcc_mcp_sdk::runtime::{
    EmbeddedDccConfig, EmbeddedDccRuntime, RuntimeEndpointInfo, StartedDccRuntime,
    ToolRegistrationSpec,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug, Default, Deserialize)]
pub struct JsControlPlaneOptions {
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub registry_dir: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
pub struct JsCallEnvelope {
    pub tool_slug: String,
    #[serde(default)]
    pub dcc_type: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default = "empty_object")]
    pub arguments: Value,
    #[serde(default)]
    pub meta: Option<Value>,
}

fn empty_object() -> Value {
    json!({})
}

/// Pure-Rust backing state for `JsDccRuntime`.
pub struct NodeRuntimeBridge {
    runtime: Arc<EmbeddedDccRuntime>,
    started: AsyncMutex<Option<StartedDccRuntime>>,
    last_info: Mutex<Option<RuntimeEndpointInfo>>,
}

impl NodeRuntimeBridge {
    pub fn from_json(options_json: &str) -> anyhow::Result<Self> {
        let config: EmbeddedDccConfig = serde_json::from_str(options_json)
            .map_err(|e| anyhow::anyhow!("invalid EmbeddedDccConfig JSON: {e}"))?;
        let runtime = Arc::new(EmbeddedDccRuntime::new(config)?);
        Ok(Self {
            runtime,
            started: AsyncMutex::new(None),
            last_info: Mutex::new(None),
        })
    }

    #[must_use]
    pub fn dcc_type(&self) -> String {
        self.runtime.dcc_type().to_string()
    }

    pub fn register_handler<F>(
        &self,
        spec_json: &str,
        affinity: Option<&str>,
        handler: F,
    ) -> anyhow::Result<()>
    where
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        let mut spec: ToolRegistrationSpec = serde_json::from_str(spec_json)
            .map_err(|e| anyhow::anyhow!("invalid ToolRegistrationSpec JSON: {e}"))?;
        if let Some(aff) = affinity {
            spec.thread_affinity = match aff.trim().to_ascii_lowercase().as_str() {
                "main" => ThreadAffinity::Main,
                "any" | "" => ThreadAffinity::Any,
                other => anyhow::bail!("unsupported affinity '{other}'; expected 'any' or 'main'"),
            };
        }
        if matches!(spec.thread_affinity, ThreadAffinity::Main)
            && spec.enforce_thread_affinity.is_none()
        {
            spec.enforce_thread_affinity = Some(true);
        }
        self.runtime.register_tool(spec, handler)?;
        Ok(())
    }

    pub fn discover_skills(&self) -> usize {
        self.runtime.discover_skills()
    }

    pub fn pump_main_thread(&self, max_jobs: usize) -> usize {
        let limit = if max_jobs == 0 { 16 } else { max_jobs };
        self.runtime.pump_main_thread(limit).jobs_executed
    }

    pub fn pending_main_thread_jobs(&self) -> usize {
        self.runtime.pending_main_thread_jobs()
    }

    pub fn update_scene(
        &self,
        scene: Option<String>,
        version: Option<String>,
        display_name: Option<String>,
    ) {
        self.runtime.update_live_scene(scene, version, display_name);
    }

    pub async fn start(&self) -> anyhow::Result<Value> {
        let mut guard = self.started.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(serde_json::to_value(existing.info())?);
        }
        let started = self.runtime.start().await?;
        let info = started.info().clone();
        *self.last_info.lock() = Some(info.clone());
        *guard = Some(started);
        Ok(serde_json::to_value(info)?)
    }

    pub async fn dispatch(&self, tool_name: &str, params: Value) -> anyhow::Result<Value> {
        let res = self.runtime.dispatch_async(tool_name, params).await?;
        Ok(json!({
            "action": res.action,
            "output": res.output,
            "validation_skipped": res.validation_skipped,
        }))
    }

    pub async fn shutdown(&self) -> anyhow::Result<()> {
        let started = self.started.lock().await.take();
        *self.last_info.lock() = None;
        if let Some(s) = started {
            s.shutdown().await;
        }
        Ok(())
    }
}

/// Pure-Rust backing state for `JsDccControlPlane`.
#[derive(Clone)]
pub struct NodeControlPlaneBridge {
    control_plane: DccControlPlane,
}

impl NodeControlPlaneBridge {
    pub fn from_json(options_json: Option<&str>) -> anyhow::Result<Self> {
        let opts: JsControlPlaneOptions = match options_json.map(str::trim) {
            None | Some("") => JsControlPlaneOptions::default(),
            Some(raw) => serde_json::from_str(raw)
                .map_err(|e| anyhow::anyhow!("invalid JsControlPlaneOptions JSON: {e}"))?,
        };
        let registry_dir = match opts.registry_dir {
            Some(dir) => dir,
            None => dcc_mcp_sdk::gateway_ensure::default_registry_dir()?,
        };
        let mode = opts.mode.as_deref().unwrap_or(if opts.base_url.is_some() {
            "remote"
        } else {
            "local"
        });

        let control_plane = match mode {
            "local" => DccControlPlane::new(
                GatewayTarget::Local,
                Endpoint::new(
                    opts.base_url
                        .unwrap_or_else(|| "http://127.0.0.1:9765".to_string()),
                ),
                registry_dir,
            ),
            "remote" => {
                let Some(url) = opts.base_url.filter(|u| !u.trim().is_empty()) else {
                    anyhow::bail!("remote control-plane mode requires non-empty base_url");
                };
                let endpoint = Endpoint::new(url);
                let name = opts.name.unwrap_or_else(|| "remote".to_string());
                DccControlPlane::new(
                    GatewayTarget::Remote {
                        name,
                        endpoint: endpoint.clone(),
                    },
                    endpoint,
                    registry_dir,
                )
            }
            other => anyhow::bail!(
                "unsupported control-plane mode '{other}'; expected 'local' or 'remote'"
            ),
        };

        Ok(Self { control_plane })
    }

    pub async fn list_instances(&self) -> anyhow::Result<Value> {
        self.control_plane.list_instances().await
    }

    pub async fn search(&self, request_json: Option<&str>) -> anyhow::Result<Value> {
        let req: SearchRequest = match request_json.map(str::trim) {
            None | Some("") => SearchRequest::default(),
            Some(raw) => serde_json::from_str(raw)
                .map_err(|e| anyhow::anyhow!("invalid SearchRequest JSON: {e}"))?,
        };
        self.control_plane.search(req).await
    }

    pub async fn describe(&self, tool_slug: String) -> anyhow::Result<Value> {
        self.control_plane.describe(tool_slug).await
    }

    pub async fn load_skill(&self, body: Value) -> anyhow::Result<Value> {
        self.control_plane
            .load_skill(LoadSkillRequest { body })
            .await
    }

    pub async fn call(&self, request_json: &str) -> anyhow::Result<Value> {
        let req: JsCallEnvelope = serde_json::from_str(request_json)
            .map_err(|e| anyhow::anyhow!("invalid call request JSON: {e}"))?;
        self.control_plane
            .call(
                req.tool_slug,
                req.dcc_type,
                req.instance_id,
                req.arguments,
                req.meta,
            )
            .await
    }

    pub async fn call_batch(&self, request_json: &str) -> anyhow::Result<Value> {
        let req: BatchCallRequest = serde_json::from_str(request_json)
            .map_err(|e| anyhow::anyhow!("invalid BatchCallRequest JSON: {e}"))?;
        self.control_plane
            .gateway_client()
            .call_batch(req)
            .await
            .map_err(Into::into)
    }

    pub async fn reload_skills(
        &self,
        dcc_type: Option<String>,
        instance_id: Option<String>,
    ) -> anyhow::Result<Value> {
        self.control_plane
            .reload_skills(ReloadSkillsRequest {
                dcc_type,
                instance_id,
            })
            .await
    }

    pub async fn stop_instance(&self, request_json: &str) -> anyhow::Result<Value> {
        let req: StopInstanceRequest = serde_json::from_str(request_json)
            .map_err(|e| anyhow::anyhow!("invalid StopInstanceRequest JSON: {e}"))?;
        self.control_plane.stop_instance(req).await
    }

    pub fn list_gateway_profiles(profile_path: Option<PathBuf>) -> anyhow::Result<Value> {
        let path = profile_path.unwrap_or_else(dcc_mcp_sdk::control_plane::default_profile_path);
        list_profiles(&path)
    }

    pub fn register_gateway_profile(
        name: String,
        url: String,
        profile_path: Option<PathBuf>,
    ) -> anyhow::Result<Value> {
        let path = profile_path.unwrap_or_else(dcc_mcp_sdk::control_plane::default_profile_path);
        register_profile(&path, name, url)
    }

    pub fn select_gateway_profile(
        name: String,
        profile_path: Option<PathBuf>,
    ) -> anyhow::Result<Value> {
        let path = profile_path.unwrap_or_else(dcc_mcp_sdk::control_plane::default_profile_path);
        let _ = GatewayProfileStore::load(&path)?;
        set_current_profile(&path, name)
    }
}

/// Pure-Rust backing state for `JsGatewaySession`.
pub struct NodeGatewaySessionBridge {
    session: AsyncMutex<Option<GatewaySession>>,
    base_url: String,
    hosted_in_process: bool,
}

impl NodeGatewaySessionBridge {
    pub async fn ensure_from_json(options_json: Option<&str>) -> anyhow::Result<Self> {
        let cfg: InProcessGatewayConfig = match options_json.map(str::trim) {
            None | Some("") => InProcessGatewayConfig::default(),
            Some(raw) => serde_json::from_str(raw)
                .map_err(|e| anyhow::anyhow!("invalid InProcessGatewayConfig JSON: {e}"))?,
        };
        let session = ensure_inproc_gateway_or_attach(cfg).await?;
        let base_url = session.base_url().to_string();
        let hosted_in_process = session.is_hosted_in_process();
        Ok(Self {
            session: AsyncMutex::new(Some(session)),
            base_url,
            hosted_in_process,
        })
    }

    #[must_use]
    pub fn info(&self) -> Value {
        json!({
            "base_url": self.base_url,
            "hosted_in_process": self.hosted_in_process,
        })
    }

    pub async fn shutdown(&self) {
        if let Some(session) = self.session.lock().await.take() {
            session.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("unreal", "unreal_scene__get_actors")]
    #[case("maya", "maya_scene__list_cameras")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn node_bridge_round_trips_multi_dcc_runtime_and_control_plane(
        #[case] dcc_type: &str,
        #[case] tool_name: &str,
    ) {
        let reg_dir = tempfile::tempdir().unwrap();
        let rt_opts = json!({
            "dcc_type": dcc_type,
            "registry_dir": reg_dir.path(),
            "scene": "level_01",
        })
        .to_string();

        let bridge = NodeRuntimeBridge::from_json(&rt_opts).unwrap();
        assert_eq!(bridge.dcc_type(), dcc_type);

        let spec = json!({
            "name": tool_name,
            "description": "List scene items",
            "input_schema": {
                "type": "object",
                "properties": {
                    "filter": { "type": "string" }
                }
            }
        })
        .to_string();
        let dcc_owned = dcc_type.to_string();
        bridge
            .register_handler(&spec, Some("any"), move |params| {
                Ok(json!({
                    "dcc": dcc_owned,
                    "filter": params.get("filter").cloned().unwrap_or(Value::Null),
                }))
            })
            .unwrap();

        let started_info = bridge.start().await.unwrap();
        assert_eq!(started_info["dcc_type"], dcc_type);

        let cp_opts = json!({
            "mode": "local",
            "registry_dir": reg_dir.path(),
        })
        .to_string();
        let cp = NodeControlPlaneBridge::from_json(Some(&cp_opts)).unwrap();
        let instances = cp.list_instances().await.unwrap();
        assert_eq!(instances["total"], 1);

        let search = cp
            .search(Some(
                &json!({ "dcc_type": dcc_type, "query": tool_name }).to_string(),
            ))
            .await
            .unwrap();
        let slug = search["hits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|hit| hit["backend_tool"] == tool_name)
            .unwrap_or_else(|| panic!("expected hit for {tool_name} in {search}"))["slug"]
            .as_str()
            .unwrap()
            .to_string();

        let call = cp
            .call(
                &json!({
                    "tool_slug": slug,
                    "arguments": { "filter": "cameras" },
                })
                .to_string(),
            )
            .await
            .unwrap();
        assert_eq!(call["success"], true);

        bridge.shutdown().await.unwrap();
    }
}
