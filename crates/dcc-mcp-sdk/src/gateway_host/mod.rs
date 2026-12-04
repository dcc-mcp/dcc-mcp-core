//! In-process multi-DCC Gateway host for desktop and native shells.
//!
//! Designed for applications like `dcc-mcp-desktop` (Tauri v2) that want to
//! host the machine-wide gateway inside their own Tokio runtime when no
//! external gateway daemon is running, while seamlessly attaching if a peer
//! (`dcc-mcp-server gateway` or a DCC sidecar) already owns the gateway port.

use std::path::PathBuf;
use std::sync::Arc;

use dcc_mcp_gateway::{GatewayConfig, GatewayRunner};
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::ServiceKey;
use serde::{Deserialize, Serialize};
use tokio::task::AbortHandle;

/// Configuration for hosting or attaching to a machine-wide DCC-MCP gateway.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InProcessGatewayConfig {
    pub host: String,
    pub port: u16,
    pub remote_host: Option<String>,
    pub remote_port: u16,
    pub gateway_name: Option<String>,
    pub registry_dir: Option<PathBuf>,
    pub stale_timeout_secs: u64,
    pub admin_enabled: bool,
    pub admin_path: String,
    pub gateway_persist: bool,
    pub gateway_idle_timeout_secs: u64,
}

impl Default for InProcessGatewayConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 9765,
            remote_host: None,
            remote_port: 0,
            gateway_name: Some("dcc-mcp-desktop".to_string()),
            registry_dir: None,
            stale_timeout_secs: 30,
            admin_enabled: true,
            admin_path: "/admin".to_string(),
            gateway_persist: true,
            gateway_idle_timeout_secs: 0,
        }
    }
}

impl InProcessGatewayConfig {
    #[must_use]
    pub fn base_url(&self) -> String {
        let connect_host = if self.host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            self.host.as_str()
        };
        format!("http://{connect_host}:{}", self.port)
    }

    fn to_gateway_config(&self) -> GatewayConfig {
        GatewayConfig {
            host: self.host.clone(),
            gateway_port: self.port,
            remote_host: self.remote_host.clone(),
            remote_gateway_port: self.remote_port,
            stale_timeout_secs: self.stale_timeout_secs,
            server_name: "dcc-mcp-gateway".to_string(),
            gateway_name: self.gateway_name.clone(),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            registry_dir: self.registry_dir.clone(),
            adapter_dcc: Some("gateway".to_string()),
            admin_enabled: self.admin_enabled,
            admin_path: self.admin_path.clone(),
            gateway_persist: self.gateway_persist,
            gateway_idle_timeout_secs: self.gateway_idle_timeout_secs,
            ..GatewayConfig::default()
        }
    }
}

/// Handle owning an in-process gateway listener and sentinel registration.
pub struct InProcessGatewayHandle {
    base_url: String,
    port: u16,
    abort: Option<AbortHandle>,
    challenger_abort: Option<AbortHandle>,
    listener_aborts: Vec<AbortHandle>,
    gateway_supervisor: Option<tokio::task::JoinHandle<()>>,
    sentinel_key: Option<ServiceKey>,
    registry: Arc<FileRegistry>,
}

impl InProcessGatewayHandle {
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stop the in-process gateway listener and remove its sentinel entry.
    pub async fn shutdown(mut self) {
        for abort in std::mem::take(&mut self.listener_aborts) {
            abort.abort();
        }
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        if let Some(abort) = self.challenger_abort.take() {
            abort.abort();
        }
        if let Some(supervisor) = self.gateway_supervisor.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), supervisor).await;
        }
        if let Some(key) = self.sentinel_key.take() {
            let _ = self.registry.deregister_async(key).await;
        }
    }
}

impl Drop for InProcessGatewayHandle {
    fn drop(&mut self) {
        for abort in std::mem::take(&mut self.listener_aborts) {
            abort.abort();
        }
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        if let Some(abort) = self.challenger_abort.take() {
            abort.abort();
        }
        drop(self.gateway_supervisor.take());
        if let Some(key) = self.sentinel_key.take() {
            let _ = self.registry.deregister(&key);
        }
    }
}

/// Outcome of [`ensure_inproc_gateway_or_attach`].
pub enum GatewaySession {
    /// This process bound the gateway port and is serving it in-process.
    HostedInProcess(InProcessGatewayHandle),
    /// An external healthy gateway already owns `host:port`; attached without spawning.
    AttachedExisting { base_url: String, port: u16 },
}

impl GatewaySession {
    #[must_use]
    pub fn base_url(&self) -> &str {
        match self {
            Self::HostedInProcess(h) => h.base_url(),
            Self::AttachedExisting { base_url, .. } => base_url,
        }
    }

    #[must_use]
    pub fn is_hosted_in_process(&self) -> bool {
        matches!(self, Self::HostedInProcess(_))
    }

    pub async fn shutdown(self) {
        if let Self::HostedInProcess(handle) = self {
            handle.shutdown().await;
        }
    }
}

/// Host the multi-DCC gateway in-process if no healthy gateway is running on
/// `config.host:config.port`, or attach cleanly if one already exists.
pub async fn ensure_inproc_gateway_or_attach(
    config: InProcessGatewayConfig,
) -> anyhow::Result<GatewaySession> {
    let connect_host = if config.host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        config.host.as_str()
    };

    if config.port > 0 && dcc_mcp_gateway_ensure::gateway_health_ok(connect_host, config.port).await
    {
        return Ok(GatewaySession::AttachedExisting {
            base_url: config.base_url(),
            port: config.port,
        });
    }

    let gw_cfg = config.to_gateway_config();
    let runner =
        GatewayRunner::new(gw_cfg).map_err(|e| anyhow::anyhow!("creating GatewayRunner: {e}"))?;
    let outcome = runner
        .run_election()
        .await
        .map_err(|e| anyhow::anyhow!("running in-process gateway election: {e}"))?;

    if outcome.is_gateway {
        let parts = outcome.into_parts();
        let actual_port = config.port;
        let base_url = format!("http://{connect_host}:{actual_port}");
        Ok(GatewaySession::HostedInProcess(InProcessGatewayHandle {
            base_url,
            port: actual_port,
            abort: parts.gateway_abort,
            challenger_abort: parts.challenger_abort,
            listener_aborts: parts.listener_aborts,
            gateway_supervisor: parts.gateway_supervisor,
            sentinel_key: parts.sentinel_key,
            registry: runner.registry,
        }))
    } else {
        drop(outcome);
        Ok(GatewaySession::AttachedExisting {
            base_url: config.base_url(),
            port: config.port,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_transport::discovery::types::GATEWAY_SENTINEL_DCC_TYPE;
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_in_process_gateway_handle_without_shutdown_deregisters_sentinel_and_frees_port()
     {
        let dir = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let session = ensure_inproc_gateway_or_attach(InProcessGatewayConfig {
            host: "127.0.0.1".to_string(),
            port,
            registry_dir: Some(dir.path().to_path_buf()),
            admin_enabled: false,
            ..Default::default()
        })
        .await
        .expect("in-process gateway should bind ephemeral port");
        assert!(session.is_hosted_in_process());

        let sentinels_before = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert_eq!(sentinels_before.len(), 1);

        // Drop without calling `.shutdown().await` to verify Drop cleans up sentinel & port.
        drop(session);

        let sentinels_after = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels_after.is_empty(),
            "dropping InProcessGatewayHandle must deregister __gateway__ sentinel: {sentinels_after:?}"
        );

        let rebound = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
                    return listener;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            rebound.is_ok(),
            "port {port} must be released after dropping InProcessGatewayHandle"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelling_ensure_inproc_gateway_while_services_lock_held_does_not_leak_sentinel() {
        let dir = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.path().join("services.lock"))
            .unwrap();
        lock_file.lock().unwrap();

        let cfg = InProcessGatewayConfig {
            host: "127.0.0.1".to_string(),
            port,
            registry_dir: Some(dir.path().to_path_buf()),
            admin_enabled: false,
            ..Default::default()
        };
        let task = tokio::spawn(async move {
            let _ = ensure_inproc_gateway_or_attach(cfg).await;
        });

        tokio::time::sleep(Duration::from_millis(80)).await;
        task.abort();
        let _ = task.await;

        lock_file.unlock().unwrap();
        drop(lock_file);

        tokio::time::sleep(Duration::from_millis(150)).await;

        let sentinels = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "cancelling ensure_inproc_gateway_or_attach leaked sentinel: {sentinels:?}"
        );
        let rebound = std::net::TcpListener::bind(("127.0.0.1", port));
        assert!(
            rebound.is_ok(),
            "port {port} must be free after cancelling ensure_inproc_gateway_or_attach"
        );
    }
}
