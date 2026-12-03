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
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        if let Some(abort) = self.challenger_abort.take() {
            abort.abort();
        }
        if let Some(key) = self.sentinel_key.take() {
            let _ = self.registry.deregister(&key);
        }
    }
}

impl Drop for InProcessGatewayHandle {
    fn drop(&mut self) {
        if let Some(abort) = &self.abort {
            abort.abort();
        }
        if let Some(abort) = &self.challenger_abort {
            abort.abort();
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
        let actual_port = config.port;
        let base_url = format!("http://{connect_host}:{actual_port}");
        Ok(GatewaySession::HostedInProcess(InProcessGatewayHandle {
            base_url,
            port: actual_port,
            abort: outcome.gateway_abort,
            challenger_abort: outcome.challenger_abort,
            sentinel_key: outcome.sentinel_key,
            registry: runner.registry,
        }))
    } else {
        if let Some(abort) = outcome.gateway_abort {
            abort.abort();
        }
        if let Some(abort) = outcome.challenger_abort {
            abort.abort();
        }
        if let Some(key) = outcome.sentinel_key {
            let _ = runner.registry.deregister(&key);
        }
        Ok(GatewaySession::AttachedExisting {
            base_url: config.base_url(),
            port: config.port,
        })
    }
}
