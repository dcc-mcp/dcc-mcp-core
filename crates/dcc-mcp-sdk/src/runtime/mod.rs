//! In-process DCC MCP runtime for native plugins and embedded hosts.
//!
//! [`EmbeddedDccRuntime`] wires [`ToolRegistry`], [`ToolDispatcher`],
//! [`SkillCatalog`], [`QueueDispatcher`] (`dcc-mcp-host`), and
//! [`McpHttpServer`] (`dcc-mcp-http`) into a single cohesive builder so C++,
//! Rust, and Node.js hosts can serve MCP Streamable HTTP + REST `/v1/*` and
//! register in the local [`FileRegistry`] **without spawning `dcc-mcp-server`**.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_actions::dispatcher::{DispatchError, DispatchResult, ToolDispatcher};
use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_host::{DccDispatcher, QueueDispatcher, QueueStats, TickOutcome};
use dcc_mcp_http::config::{McpHttpConfig, ServerSpawnMode};
use dcc_mcp_http::host_bridge::{
    DEFAULT_BRIDGE_QUEUE_DEPTH, dispatcher_to_executor_handle_with_capacity,
};
use dcc_mcp_http::server::{LiveMeta, LiveMetaInner, McpHttpServer, McpServerHandle};
use dcc_mcp_models::{ExecutionMode, SkillToolAnnotations, ThreadAffinity};
use dcc_mcp_naming::{NamingError, validate_tool_name};
use dcc_mcp_skills::SkillCatalog;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceKey};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum EmbeddedRuntimeError {
    #[error("dcc_type must not be empty")]
    EmptyDccType,
    #[error("invalid host address '{host}': {source}")]
    InvalidHost {
        host: String,
        #[source]
        source: std::net::AddrParseError,
    },
    #[error("invalid tool name: {0}")]
    InvalidToolName(#[from] NamingError),
    #[error("http server error: {0}")]
    Http(#[from] dcc_mcp_http::HttpError),
    #[error("file registry error: {0}")]
    Registry(String),
    #[error("dispatch error: {0}")]
    Dispatch(#[from] DispatchError),
    #[error("main-thread host dispatch failed: {0}")]
    HostDispatch(#[from] dcc_mcp_host::DispatchError),
}

/// Declarative configuration for an in-process DCC runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbeddedDccConfig {
    /// Parameterized DCC identifier (`"unreal"`, `"maya"`, `"3dsmax"`, `"zbrush"`, `"custom"`, ...).
    pub dcc_type: String,
    /// Optional MCP server name advertised during `initialize`.
    pub server_name: Option<String>,
    /// Server version advertised during `initialize`.
    pub server_version: String,
    /// Local listener host (default `"127.0.0.1"`).
    pub host: String,
    /// Listener port (`0` selects an OS-assigned ephemeral port).
    pub port: u16,
    /// Optional gateway port (`0` disables embedded gateway election).
    pub gateway_port: u16,
    /// Shared `FileRegistry` directory. When `Some`, starting the runtime
    /// registers a live [`ServiceEntry`] with an OS-held sentinel lock.
    pub registry_dir: Option<PathBuf>,
    /// Register in `FileRegistry` when `registry_dir` is set (default `true`).
    pub register_in_file_registry: bool,
    /// Host application version (for example `"5.5.1"` for Unreal or `"2025.3"` for Maya).
    pub dcc_version: Option<String>,
    /// Active scene, level, or project path.
    pub scene: Option<String>,
    /// Human-readable instance display name for disambiguation.
    pub display_name: Option<String>,
    /// Extra directories scanned by [`EmbeddedDccRuntime::discover_skills`].
    pub skill_paths: Vec<PathBuf>,
    /// Bounded queue depth between HTTP workers and the main-thread dispatcher.
    pub bridge_queue_depth: usize,
    /// HTTP listener spawn strategy (`Dedicated` prevents accept-loop starvation in GUI hosts).
    pub spawn_mode: ServerSpawnMode,
    /// Arbitrary string metadata propagated to `FileRegistry`.
    pub metadata: HashMap<String, String>,
    /// Arbitrary JSON-typed extras propagated to `FileRegistry`.
    pub extras: HashMap<String, Value>,
}

impl Default for EmbeddedDccConfig {
    fn default() -> Self {
        Self {
            dcc_type: String::new(),
            server_name: None,
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            host: "127.0.0.1".to_string(),
            port: 0,
            gateway_port: 0,
            registry_dir: None,
            register_in_file_registry: true,
            dcc_version: None,
            scene: None,
            display_name: None,
            skill_paths: Vec::new(),
            bridge_queue_depth: DEFAULT_BRIDGE_QUEUE_DEPTH,
            spawn_mode: ServerSpawnMode::Dedicated,
            metadata: HashMap::new(),
            extras: HashMap::new(),
        }
    }
}

impl EmbeddedDccConfig {
    /// Construct configuration for a given DCC host (`"unreal"`, `"maya"`, `"zbrush"`, ...).
    #[must_use]
    pub fn new(dcc_type: impl Into<String>) -> Self {
        Self {
            dcc_type: dcc_type.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    #[must_use]
    pub fn with_registry_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.registry_dir = Some(dir.into());
        self
    }

    #[must_use]
    pub fn with_scene(mut self, scene: impl Into<String>) -> Self {
        self.scene = Some(scene.into());
        self
    }

    #[must_use]
    pub fn with_dcc_version(mut self, version: impl Into<String>) -> Self {
        self.dcc_version = Some(version.into());
        self
    }

    #[must_use]
    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }
}

/// Specification for registering a native in-process tool handler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolRegistrationSpec {
    pub name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub version: String,
    pub input_schema: Value,
    pub output_schema: Value,
    pub thread_affinity: ThreadAffinity,
    /// Defaults to `true` when `thread_affinity == ThreadAffinity::Main`.
    pub enforce_thread_affinity: Option<bool>,
    pub execution: ExecutionMode,
    pub timeout_hint_secs: Option<u32>,
    pub annotations: SkillToolAnnotations,
}

impl Default for ToolRegistrationSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            category: String::new(),
            tags: Vec::new(),
            version: "1.0.0".to_string(),
            input_schema: json!({"type": "object", "properties": {}}),
            output_schema: json!({"type": "object", "properties": {}}),
            thread_affinity: ThreadAffinity::Any,
            enforce_thread_affinity: None,
            execution: ExecutionMode::Sync,
            timeout_hint_secs: None,
            annotations: SkillToolAnnotations::default(),
        }
    }
}

impl ToolRegistrationSpec {
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn main_thread(mut self) -> Self {
        self.thread_affinity = ThreadAffinity::Main;
        self.enforce_thread_affinity = Some(true);
        self
    }

    #[must_use]
    pub fn with_input_schema(mut self, schema: Value) -> Self {
        self.input_schema = schema;
        self
    }

    #[must_use]
    pub fn with_annotations(mut self, annotations: SkillToolAnnotations) -> Self {
        self.annotations = annotations;
        self
    }
}

/// Snapshot returned when an [`EmbeddedDccRuntime`] starts serving HTTP/MCP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeEndpointInfo {
    pub dcc_type: String,
    pub instance_id: String,
    pub bind_addr: String,
    pub port: u16,
    pub base_url: String,
    pub mcp_url: String,
    pub is_gateway: bool,
    pub registered_in_file_registry: bool,
}

/// Pre-configured in-process DCC runtime.
pub struct EmbeddedDccRuntime {
    config: EmbeddedDccConfig,
    dcc_name: String,
    registry: Arc<ToolRegistry>,
    dispatcher: Arc<ToolDispatcher>,
    catalog: Arc<SkillCatalog>,
    host_dispatcher: RwLock<Arc<QueueDispatcher>>,
    live_meta: LiveMeta,
}

fn new_queue_dispatcher(depth: usize) -> Arc<QueueDispatcher> {
    if depth > 0 {
        Arc::new(QueueDispatcher::with_capacity(depth))
    } else {
        Arc::new(QueueDispatcher::new())
    }
}

impl EmbeddedDccRuntime {
    /// Construct a new in-process runtime for any parameterized DCC host.
    pub fn new(mut config: EmbeddedDccConfig) -> Result<Self, EmbeddedRuntimeError> {
        let trimmed = config.dcc_type.trim();
        if trimmed.is_empty() {
            return Err(EmbeddedRuntimeError::EmptyDccType);
        }
        let dcc_name = trimmed.to_ascii_lowercase();
        config.dcc_type = dcc_name.clone();

        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            registry.clone(),
            dispatcher.clone(),
        ));
        let host_dispatcher = RwLock::new(new_queue_dispatcher(config.bridge_queue_depth));
        let live_meta: LiveMeta = Arc::new(RwLock::new(LiveMetaInner {
            scene: config.scene.clone(),
            version: config.dcc_version.clone(),
            documents: Vec::new(),
            display_name: config.display_name.clone(),
            metadata: config.metadata.clone(),
            extras: config.extras.clone(),
        }));

        Ok(Self {
            config,
            dcc_name,
            registry,
            dispatcher,
            catalog,
            host_dispatcher,
            live_meta,
        })
    }

    #[must_use]
    pub fn dcc_type(&self) -> &str {
        &self.dcc_name
    }

    #[must_use]
    pub fn registry(&self) -> &Arc<ToolRegistry> {
        &self.registry
    }

    #[must_use]
    pub fn tool_dispatcher(&self) -> &Arc<ToolDispatcher> {
        &self.dispatcher
    }

    #[must_use]
    pub fn catalog(&self) -> &Arc<SkillCatalog> {
        &self.catalog
    }

    #[must_use]
    pub fn host_dispatcher(&self) -> Arc<QueueDispatcher> {
        self.host_dispatcher.read().clone()
    }

    /// Register a typed in-process tool handler with explicit thread affinity.
    pub fn register_tool<F>(
        &self,
        spec: ToolRegistrationSpec,
        handler: F,
    ) -> Result<(), EmbeddedRuntimeError>
    where
        F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
    {
        validate_tool_name(&spec.name)?;
        let enforce = spec
            .enforce_thread_affinity
            .unwrap_or(matches!(spec.thread_affinity, ThreadAffinity::Main));

        let meta = ToolMeta {
            name: spec.name.clone(),
            description: spec.description,
            category: spec.category,
            tags: spec.tags,
            dcc: self.dcc_name.clone(),
            version: if spec.version.is_empty() {
                "1.0.0".to_string()
            } else {
                spec.version
            },
            input_schema: spec.input_schema,
            output_schema: spec.output_schema,
            thread_affinity: spec.thread_affinity,
            enforce_thread_affinity: enforce,
            execution: spec.execution,
            timeout_hint_secs: spec.timeout_hint_secs,
            annotations: spec.annotations,
            ..ToolMeta::default()
        };

        self.registry.register_action(meta);
        // The metadata is registered under this runtime's DCC scope, so the
        // handler must be scoped the same way. A name-only handler would be
        // shared with other hosts and a scoped call could run the last
        // registered same-name tool from a different DCC.
        self.dispatcher
            .register_handler_for_dcc(&self.dcc_name, &spec.name, handler);
        Ok(())
    }

    /// Remove all registered tool handlers from the dispatcher.
    ///
    /// Called automatically when [`EmbeddedDccRuntime`] is dropped so foreign
    /// callbacks and `user_data` destructors (`dcc-mcp-ffi`) run deterministically
    /// on the caller thread before host plugin DLL unload.
    pub fn clear_handlers(&self) -> usize {
        let mut removed = 0;
        for name in self.dispatcher.handler_names() {
            // Drop every scoped binding for this name, not just this
            // runtime's DCC key: skills loaded into the shared dispatcher may
            // be untyped or `any`-scoped, and a stale binding there would keep
            // executing after a later name-only re-registration.
            self.dispatcher.remove_all_scoped_handlers_for(&name);
            if self.dispatcher.remove_handler(&name) {
                removed += 1;
            }
        }
        removed
    }

    /// Discover declarative `SKILL.md` packages in `config.skill_paths` and standard locations.
    pub fn discover_skills(&self) -> usize {
        let extra: Vec<String> = self
            .config
            .skill_paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let extra_ref = if extra.is_empty() {
            None
        } else {
            Some(extra.as_slice())
        };
        self.catalog.discover(extra_ref, Some(&self.dcc_name))
    }

    /// Drain up to `max_jobs` main-thread-affine tool invocations on the **current thread**.
    ///
    /// Call this periodically from the host's main/UI/game thread (for example
    /// Unreal `FTSTicker`, Maya `MTimerMessage`, 3ds Max `.NET Timer`, or Node's
    /// event loop). Non-blocking: returns immediately when the queue is empty.
    #[must_use]
    pub fn pump_main_thread(&self, max_jobs: usize) -> TickOutcome {
        self.host_dispatcher.read().tick(max_jobs)
    }

    /// Number of main-thread jobs currently queued.
    #[must_use]
    pub fn pending_main_thread_jobs(&self) -> usize {
        self.host_dispatcher.read().pending()
    }

    /// Queue observability stats for the main-thread dispatcher.
    #[must_use]
    pub fn main_thread_stats(&self) -> QueueStats {
        self.host_dispatcher.read().stats()
    }

    /// Dispatch a tool synchronously on the current thread (suitable for `ThreadAffinity::Any`).
    pub fn dispatch_inline(
        &self,
        tool_name: &str,
        params: Value,
    ) -> Result<DispatchResult, EmbeddedRuntimeError> {
        self.dispatcher
            .dispatch(tool_name, params, None)
            .map_err(Into::into)
    }

    /// Dispatch a tool synchronously while marking the current thread as the DCC main thread.
    pub fn dispatch_on_main_thread(
        &self,
        tool_name: &str,
        params: Value,
    ) -> Result<DispatchResult, EmbeddedRuntimeError> {
        dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
            self.dispatcher
                .dispatch(tool_name, params, None)
                .map_err(Into::into)
        })
    }

    /// Dispatch a tool asynchronously, automatically routing `ThreadAffinity::Main`
    /// tools onto [`Self::pump_main_thread`] and running `ThreadAffinity::Any` tools inline.
    pub async fn dispatch_async(
        &self,
        tool_name: &str,
        params: Value,
    ) -> Result<DispatchResult, EmbeddedRuntimeError> {
        let affinity = self
            .registry
            .get_action(tool_name, Some(&self.dcc_name))
            .or_else(|| self.registry.get_action(tool_name, None))
            .map(|m| m.thread_affinity)
            .unwrap_or(ThreadAffinity::Any);

        if matches!(affinity, ThreadAffinity::Main) {
            let active_queue = self.ensure_active_host_dispatcher();
            let dispatcher = self.dispatcher.clone();
            let name = tool_name.to_string();
            let outcome = active_queue
                .post(move || {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatcher.dispatch(&name, params, None)
                    })
                })
                .await?;
            outcome.map_err(Into::into)
        } else {
            self.dispatch_inline(tool_name, params)
        }
    }

    fn ensure_active_host_dispatcher(&self) -> Arc<QueueDispatcher> {
        {
            let guard = self.host_dispatcher.read();
            if !guard.is_shutdown() {
                return guard.clone();
            }
        }
        let mut guard = self.host_dispatcher.write();
        if guard.is_shutdown() {
            *guard = new_queue_dispatcher(self.config.bridge_queue_depth);
        }
        guard.clone()
    }

    /// Update live scene/version/display metadata reflected in `FileRegistry`.
    pub fn update_live_scene(
        &self,
        scene: Option<String>,
        version: Option<String>,
        display_name: Option<String>,
    ) {
        let mut guard = self.live_meta.write();
        if let Some(scene) = scene {
            guard.scene = if scene.is_empty() { None } else { Some(scene) };
        }
        if let Some(version) = version {
            guard.version = if version.is_empty() {
                None
            } else {
                Some(version)
            };
        }
        if let Some(name) = display_name {
            guard.display_name = if name.is_empty() { None } else { Some(name) };
        }
    }

    /// Start the in-process MCP Streamable HTTP + REST `/v1/*` server.
    pub async fn start(&self) -> Result<StartedDccRuntime, EmbeddedRuntimeError> {
        let mut http_cfg = McpHttpConfig::default();
        http_cfg.set_host(&self.config.host).map_err(|source| {
            EmbeddedRuntimeError::InvalidHost {
                host: self.config.host.clone(),
                source,
            }
        })?;
        http_cfg.set_port(self.config.port);
        http_cfg.set_spawn_mode(self.config.spawn_mode);
        let server_name = self
            .config
            .server_name
            .clone()
            .unwrap_or_else(|| format!("dcc-mcp-{}", self.dcc_name));
        http_cfg.set_server_name(server_name);
        http_cfg.set_server_version(self.config.server_version.clone());
        http_cfg.instance.dcc_type = Some(self.dcc_name.clone());
        http_cfg.instance.dcc_version = self.config.dcc_version.clone();
        http_cfg.instance.scene = self.config.scene.clone();
        http_cfg.instance.instance_metadata = self.config.metadata.clone();
        http_cfg.gateway.gateway_port = self.config.gateway_port;
        http_cfg.gateway.registry_dir = self.config.registry_dir.clone();
        http_cfg.queue.bridge_queue_depth = self.config.bridge_queue_depth;

        let rt_handle = tokio::runtime::Handle::current();
        let active_queue = self.ensure_active_host_dispatcher();
        let dyn_host: Arc<dyn DccDispatcher> = active_queue.clone();
        let executor = dispatcher_to_executor_handle_with_capacity(
            dyn_host,
            &rt_handle,
            self.config.bridge_queue_depth,
        );

        let server =
            McpHttpServer::with_catalog(self.registry.clone(), self.catalog.clone(), http_cfg)
                .with_dispatcher(self.dispatcher.clone())
                .with_executor(executor)
                .with_live_meta(self.live_meta.clone());

        let server_handle = server.start().await?;
        let port = server_handle.port;
        let bind_addr = server_handle.bind_addr.clone();
        let is_gateway = server_handle.is_gateway;
        let connect_host = if self.config.host == "0.0.0.0" {
            "127.0.0.1".to_string()
        } else {
            self.config.host.clone()
        };
        let base_url = format!("http://{connect_host}:{port}");
        let mcp_url = format!("{base_url}/mcp");

        // Register directly in FileRegistry when requested and not already registered by auto-gateway.
        let mut instance_id = Uuid::new_v4();
        let mut registry_guard: Option<RegistryLease> = None;
        let auto_gateway_registered =
            cfg!(feature = "auto-gateway") && self.config.gateway_port > 0;
        if self.config.register_in_file_registry
            && !auto_gateway_registered
            && let Some(ref reg_dir) = self.config.registry_dir
        {
            let lease = register_file_registry_lease(
                reg_dir.clone(),
                &self.dcc_name,
                &connect_host,
                port,
                &mcp_url,
                &self.live_meta,
                &rt_handle,
            )?;
            instance_id = lease.key.instance_id;
            registry_guard = Some(lease);
        }

        let info = RuntimeEndpointInfo {
            dcc_type: self.dcc_name.clone(),
            instance_id: instance_id.to_string(),
            bind_addr,
            port,
            base_url,
            mcp_url,
            is_gateway,
            registered_in_file_registry: registry_guard.is_some() || auto_gateway_registered,
        };

        Ok(StartedDccRuntime {
            info,
            server_handle: Some(server_handle),
            host_dispatcher: active_queue,
            registry_lease: registry_guard,
        })
    }
}

impl Drop for EmbeddedDccRuntime {
    fn drop(&mut self) {
        self.host_dispatcher.read().shutdown();
        self.clear_handlers();
    }
}

struct RegistryLease {
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    stop_tx: watch::Sender<bool>,
    heartbeat_task: JoinHandle<()>,
}

impl RegistryLease {
    async fn release(self) {
        let _ = self.stop_tx.send(true);
        self.heartbeat_task.abort();
        let _ = self.registry.deregister(&self.key);
    }
}

impl Drop for RegistryLease {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        self.heartbeat_task.abort();
        let _ = self.registry.deregister(&self.key);
    }
}

fn register_file_registry_lease(
    reg_dir: PathBuf,
    dcc_type: &str,
    host: &str,
    port: u16,
    mcp_url: &str,
    live_meta: &LiveMeta,
    rt_handle: &tokio::runtime::Handle,
) -> Result<RegistryLease, EmbeddedRuntimeError> {
    let registry = Arc::new(
        FileRegistry::new(&reg_dir).map_err(|e| EmbeddedRuntimeError::Registry(e.to_string()))?,
    );
    let mut entry = ServiceEntry::new(dcc_type, host, port);
    entry.pid = Some(std::process::id());
    {
        let meta = live_meta.read();
        entry.scene = meta.scene.clone();
        entry.version = meta.version.clone();
        entry.documents = meta.documents.clone();
        entry.display_name = meta.display_name.clone();
        entry.metadata = meta.metadata.clone();
    }
    entry
        .metadata
        .insert("mcp_url".to_string(), mcp_url.to_string());
    entry
        .metadata
        .insert("dispatch_status".to_string(), "ready".to_string());
    entry
        .metadata
        .insert("dcc_mcp_role".to_string(), "embedded-sdk".to_string());

    let key = entry.key();
    registry
        .register(entry)
        .map_err(|e| EmbeddedRuntimeError::Registry(e.to_string()))?;

    let (stop_tx, mut stop_rx) = watch::channel(false);
    let hb_registry = registry.clone();
    let hb_key = key.clone();
    let hb_meta = live_meta.clone();
    let heartbeat_task = rt_handle.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.tick().await;
        loop {
            tokio::select! {
                _ = stop_rx.changed() => break,
                _ = interval.tick() => {
                    let (scene, version) = {
                        let guard = hb_meta.read();
                        (guard.scene.clone(), guard.version.clone())
                    };
                    let _ = hb_registry.heartbeat(&hb_key);
                    let _ = hb_registry.update_metadata(
                        &hb_key,
                        scene.as_deref(),
                        version.as_deref(),
                    );
                }
            }
        }
    });

    Ok(RegistryLease {
        registry,
        key,
        stop_tx,
        heartbeat_task,
    })
}

/// Active handle to a running in-process DCC runtime.
pub struct StartedDccRuntime {
    info: RuntimeEndpointInfo,
    server_handle: Option<McpServerHandle>,
    host_dispatcher: Arc<QueueDispatcher>,
    registry_lease: Option<RegistryLease>,
}

impl StartedDccRuntime {
    #[must_use]
    pub fn info(&self) -> &RuntimeEndpointInfo {
        &self.info
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.info.port
    }

    #[must_use]
    pub fn mcp_url(&self) -> &str {
        &self.info.mcp_url
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.info.base_url
    }

    /// Drain up to `max_jobs` pending main-thread tool calls on the caller thread.
    #[must_use]
    pub fn pump_main_thread(&self, max_jobs: usize) -> TickOutcome {
        self.host_dispatcher.tick(max_jobs)
    }

    /// Gracefully stop the HTTP listener, deregister from `FileRegistry`, and close the queue.
    pub async fn shutdown(mut self) {
        if let Some(lease) = self.registry_lease.take() {
            lease.release().await;
        }
        self.host_dispatcher.shutdown();
        if let Some(handle) = self.server_handle.take() {
            handle.shutdown().await;
        }
    }
}

impl Drop for StartedDccRuntime {
    fn drop(&mut self) {
        if let Some(ref handle) = self.server_handle {
            handle.signal_shutdown();
        }
    }
}

#[cfg(test)]
mod tests;
