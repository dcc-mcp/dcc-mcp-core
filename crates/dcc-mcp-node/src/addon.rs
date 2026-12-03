//! N-API (`#[napi]`) exports for Node.js 18+ and Electron.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction};
use napi_derive::napi;
use serde_json::{Value, json};

use crate::core_bridge::{NodeControlPlaneBridge, NodeGatewaySessionBridge, NodeRuntimeBridge};

fn to_napi_err(err: impl std::fmt::Display) -> Error {
    Error::from_reason(err.to_string())
}

fn tsfn_driver_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .thread_name("dcc-mcp-node-tsfn")
            .build()
            .expect("failed to initialize dcc-mcp-node tsfn driver runtime")
    })
}

/// Return version metadata for the loaded native `dcc-mcp-node` addon.
#[napi]
pub fn sdk_version() -> Value {
    json!({
        "package": "dcc-mcp-node",
        "version": env!("CARGO_PKG_VERSION"),
        "napi": 8,
    })
}

/// In-process DCC MCP runtime for Node.js, Electron, and JS-scripted DCC hosts.
#[napi]
pub struct JsDccRuntime {
    inner: Arc<NodeRuntimeBridge>,
}

#[napi]
impl JsDccRuntime {
    /// Construct an in-process DCC runtime from an `EmbeddedDccConfig` JSON object or string.
    #[napi(constructor)]
    pub fn new(options_json: String) -> Result<Self> {
        let bridge = NodeRuntimeBridge::from_json(&options_json).map_err(to_napi_err)?;
        Ok(Self {
            inner: Arc::new(bridge),
        })
    }

    #[napi(getter)]
    pub fn dcc_type(&self) -> String {
        self.inner.dcc_type()
    }

    /// Register a JavaScript tool handler executed on Node's V8 event loop via `ThreadsafeFunction`.
    ///
    /// The JS callback follows Node error-first convention `(err, paramsJson) => resultJsonString`
    /// (wrapped ergonomically by `@dcc-mcp/node`'s `DccRuntime.registerTool`).
    #[napi]
    pub fn register_tool(
        &self,
        env: Env,
        spec_json: String,
        mut callback: ThreadsafeFunction<String, ErrorStrategy::CalleeHandled>,
    ) -> Result<()> {
        let _ = callback.unref(&env);
        let tsfn = Arc::new(callback);
        self.inner
            .register_handler(&spec_json, Some("any"), move |params: Value| {
                let payload = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                let tsfn_clone = tsfn.clone();
                let (tx, rx) =
                    std::sync::mpsc::sync_channel::<std::result::Result<String, String>>(1);

                tsfn_driver_runtime().spawn(async move {
                    let outcome = async {
                        let promise = tsfn_clone
                            .call_async::<Promise<String>>(Ok(payload))
                            .await
                            .map_err(|e| e.to_string())?;
                        promise.await.map_err(|e| e.to_string())
                    }
                    .await;
                    let _ = tx.send(outcome);
                });

                let recv_res = match tokio::runtime::Handle::try_current() {
                    Ok(handle)
                        if handle.runtime_flavor()
                            == tokio::runtime::RuntimeFlavor::MultiThread =>
                    {
                        tokio::task::block_in_place(|| rx.recv_timeout(Duration::from_secs(120)))
                    }
                    _ => rx.recv_timeout(Duration::from_secs(120)),
                };
                let raw = recv_res
                    .map_err(|e| format!("JS tool callback timed out or dropped: {e}"))??;
                if raw.trim().is_empty() {
                    Ok(json!({ "ok": true }))
                } else {
                    serde_json::from_str::<Value>(&raw)
                        .map_err(|e| format!("JS tool callback must return valid JSON: {e}"))
                }
            })
            .map_err(to_napi_err)
    }

    /// Discover declarative `SKILL.md` packages in configured `skill_paths`.
    #[napi]
    pub fn discover_skills(&self) -> u32 {
        self.inner.discover_skills() as u32
    }

    /// Drain up to `max_jobs` queued main-thread tasks and return the executed count.
    #[napi]
    pub fn pump_main_thread(&self, max_jobs: Option<u32>) -> u32 {
        self.inner.pump_main_thread(max_jobs.unwrap_or(16) as usize) as u32
    }

    /// Update live `scene`, `version`, and `display_name` metadata reflected in `FileRegistry`.
    #[napi]
    pub fn update_scene(
        &self,
        scene: Option<String>,
        version: Option<String>,
        display_name: Option<String>,
    ) {
        self.inner.update_scene(scene, version, display_name);
    }

    /// Start the embedded MCP Streamable HTTP + REST server and return `RuntimeEndpointInfo`.
    #[napi]
    pub async fn start(&self) -> Result<Value> {
        let inner = self.inner.clone();
        inner.start().await.map_err(to_napi_err)
    }

    /// Dispatch a registered tool in-process without going through an external socket.
    #[napi]
    pub async fn dispatch(&self, tool_name: String, params: Value) -> Result<Value> {
        let inner = self.inner.clone();
        inner
            .dispatch(&tool_name, params)
            .await
            .map_err(to_napi_err)
    }

    /// Gracefully stop the HTTP listener and deregister from `FileRegistry`.
    #[napi]
    pub async fn shutdown(&self) -> Result<()> {
        let inner = self.inner.clone();
        inner.shutdown().await.map_err(to_napi_err)
    }
}

/// In-process DCC-MCP control plane for Node.js and Electron hosts.
#[napi]
pub struct JsDccControlPlane {
    inner: NodeControlPlaneBridge,
}

#[napi]
impl JsDccControlPlane {
    #[napi(constructor)]
    pub fn new(options_json: Option<String>) -> Result<Self> {
        let inner =
            NodeControlPlaneBridge::from_json(options_json.as_deref()).map_err(to_napi_err)?;
        Ok(Self { inner })
    }

    #[napi]
    pub async fn list_instances(&self) -> Result<Value> {
        let inner = self.inner.clone();
        inner.list_instances().await.map_err(to_napi_err)
    }

    #[napi]
    pub async fn search(&self, request_json: Option<String>) -> Result<Value> {
        let inner = self.inner.clone();
        inner
            .search(request_json.as_deref())
            .await
            .map_err(to_napi_err)
    }

    #[napi]
    pub async fn describe(&self, tool_slug: String) -> Result<Value> {
        let inner = self.inner.clone();
        inner.describe(tool_slug).await.map_err(to_napi_err)
    }

    #[napi]
    pub async fn load_skill(&self, body: Value) -> Result<Value> {
        let inner = self.inner.clone();
        inner.load_skill(body).await.map_err(to_napi_err)
    }

    #[napi]
    pub async fn call(&self, request_json: String) -> Result<Value> {
        let inner = self.inner.clone();
        inner.call(&request_json).await.map_err(to_napi_err)
    }

    #[napi]
    pub async fn call_batch(&self, request_json: String) -> Result<Value> {
        let inner = self.inner.clone();
        inner.call_batch(&request_json).await.map_err(to_napi_err)
    }

    #[napi]
    pub async fn reload_skills(
        &self,
        dcc_type: Option<String>,
        instance_id: Option<String>,
    ) -> Result<Value> {
        let inner = self.inner.clone();
        inner
            .reload_skills(dcc_type, instance_id)
            .await
            .map_err(to_napi_err)
    }

    #[napi]
    pub async fn stop_instance(&self, request_json: String) -> Result<Value> {
        let inner = self.inner.clone();
        inner
            .stop_instance(&request_json)
            .await
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn list_profiles(profile_path: Option<String>) -> Result<Value> {
        NodeControlPlaneBridge::list_gateway_profiles(profile_path.map(PathBuf::from))
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn register_profile(
        name: String,
        url: String,
        profile_path: Option<String>,
    ) -> Result<Value> {
        NodeControlPlaneBridge::register_gateway_profile(name, url, profile_path.map(PathBuf::from))
            .map_err(to_napi_err)
    }

    #[napi]
    pub fn select_profile(name: String, profile_path: Option<String>) -> Result<Value> {
        NodeControlPlaneBridge::select_gateway_profile(name, profile_path.map(PathBuf::from))
            .map_err(to_napi_err)
    }
}

/// Active in-process or attached Gateway session for Electron / Node hosts.
#[napi]
pub struct JsGatewaySession {
    inner: Arc<NodeGatewaySessionBridge>,
}

#[napi]
impl JsGatewaySession {
    #[napi]
    pub fn info(&self) -> Value {
        self.inner.info()
    }

    #[napi]
    pub async fn shutdown(&self) -> Result<()> {
        let inner = self.inner.clone();
        inner.shutdown().await;
        Ok(())
    }
}

/// Host a multi-DCC gateway in-process inside Node/Electron, or attach if one already owns the port.
#[napi]
pub async fn ensure_gateway_session(options_json: Option<String>) -> Result<JsGatewaySession> {
    let inner = NodeGatewaySessionBridge::ensure_from_json(options_json.as_deref())
        .await
        .map_err(to_napi_err)?;
    Ok(JsGatewaySession {
        inner: Arc::new(inner),
    })
}
