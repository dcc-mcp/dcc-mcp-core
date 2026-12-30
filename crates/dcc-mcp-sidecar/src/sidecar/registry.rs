use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{
    INSTANCE_TYPE_METADATA_KEY, SERVER_BINARY_VERSION_METADATA_KEY, ServiceEntry, ServiceKey,
    ServiceStatus,
};

use super::SidecarArgs;
use super::gateway::{sidecar_gateway_guardian_enabled, sidecar_gateway_runtime_mode};

/// FileRegistry `metadata` key used to tag sidecar rows.
///
/// Values are one of:
/// * `"per-dcc-sidecar"` - a sidecar child of a single DCC process
/// * `"gateway-sidecar"` - the machine-wide gateway sidecar (set elsewhere,
///   not by this subcommand)
pub const ROLE_METADATA_KEY: &str = "dcc_mcp_role";

/// Value stored in `metadata[ROLE_METADATA_KEY]` for per-DCC sidecars.
pub const ROLE_PER_DCC_SIDECAR: &str = "per-dcc-sidecar";

pub(crate) const FAILURE_REASON_METADATA_KEY: &str = "failure_reason";
pub(crate) const FAILURE_STAGE_METADATA_KEY: &str = "failure_stage";
pub(crate) const FAILURE_AT_UNIX_METADATA_KEY: &str = "failure_at_unix";
pub(crate) const HOST_RPC_URI_METADATA_KEY: &str = "host_rpc_uri";
pub(crate) const HOST_RPC_SCHEME_METADATA_KEY: &str = "host_rpc_scheme";
pub(crate) const DISCOVERY_MCP_URL_METADATA_KEY: &str = "discovery_mcp_url";
pub(crate) const DISPATCH_STATUS_METADATA_KEY: &str = "dispatch_status";
pub(crate) const DISPATCH_READY_AT_UNIX_METADATA_KEY: &str = "dispatch_ready_at_unix";
pub(crate) const GATEWAY_RUNTIME_MODE_METADATA_KEY: &str = "gateway_runtime_mode";
pub(crate) const GATEWAY_GUARDIAN_ENABLED_METADATA_KEY: &str = "gateway_guardian_enabled";
pub(crate) const GATEWAY_RECOVERY_DRIVER_METADATA_KEY: &str = "gateway_recovery_driver";
pub(crate) const GATEWAY_AUTO_ENSURE_METADATA_KEY: &str = "gateway_auto_ensure";
pub(crate) const GATEWAY_HOST_METADATA_KEY: &str = "gateway_host";
pub(crate) const GATEWAY_PORT_METADATA_KEY: &str = "gateway_port";
pub(crate) const GATEWAY_HEALTH_URL_METADATA_KEY: &str = "gateway_health_url";
pub(crate) const GATEWAY_REMOTE_HOST_METADATA_KEY: &str = "gateway_remote_host";
pub(crate) const GATEWAY_REMOTE_PORT_METADATA_KEY: &str = "gateway_remote_port";
pub(crate) const GATEWAY_LAUNCH_LOCK_METADATA_KEY: &str = "gateway_launch_lock";
pub(crate) const REGISTRY_DIR_METADATA_KEY: &str = "registry_dir";
pub(crate) const REGISTRATION_REFRESH_MODE_METADATA_KEY: &str = "registration_refresh_mode";
pub(crate) const GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN: &str = "daemon_guardian";
pub(crate) const GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION: &str = "embedded_election";
pub(crate) const GATEWAY_RECOVERY_DRIVER_NONE: &str = "none";
pub(crate) const REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT: &str =
    "file_registry_heartbeat";
/// Live guardian watchdog status published so admin UI and `/v1/readyz` can
/// expose the fallback reason and current state.
pub(crate) const GATEWAY_GUARDIAN_FAILURES_KEY: &str = "gateway_guardian_failures";
pub(crate) const GATEWAY_GUARDIAN_RESTARTS_KEY: &str = "gateway_guardian_restarts";
pub(crate) const GATEWAY_GUARDIAN_ACTIVE_KEY: &str = "gateway_guardian_active";
pub(crate) const DISPATCH_STATUS_BOOTING: &str = "booting";
pub(crate) const DISPATCH_STATUS_READY: &str = "ready";
pub(crate) const DISPATCH_STATUS_UNAVAILABLE: &str = "unavailable";

pub(crate) fn gateway_recovery_driver(runtime_mode: &str, guardian_enabled: bool) -> &'static str {
    if guardian_enabled {
        GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN
    } else if runtime_mode == "embedded-fallback" {
        GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION
    } else {
        GATEWAY_RECOVERY_DRIVER_NONE
    }
}

/// Publish the guardian's live runtime status into the sidecar's registry
/// metadata so admin UI and diagnostics surfaces can surface the fallback
/// reason and current watchdog state.
///
/// Uses in-place [`FileRegistry::update_instance_metadata`] instead of
/// `deregister` + `register` so the sidecar row and sentinel never disappear,
/// and returns early without writing when the metadata already matches.
#[cfg(feature = "gateway-daemon")]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn publish_guardian_status(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    status: &crate::gateway_daemon::GatewayGuardianStatus,
) -> anyhow::Result<()> {
    let _ = publish_guardian_status_inner(registry, key, status)?;
    Ok(())
}

#[cfg(feature = "gateway-daemon")]
fn publish_guardian_status_inner(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    status: &crate::gateway_daemon::GatewayGuardianStatus,
) -> anyhow::Result<bool> {
    let Some(entry) = registry.get(key) else {
        // Row may have been deregistered already (shutdown race). This is
        // not an error — the publisher just skips this tick.
        return Ok(false);
    };
    let failures = status.consecutive_failures.to_string();
    let restarts = status.restart_attempts.to_string();
    let active = status.guardian_running.to_string();
    if entry.metadata.get(GATEWAY_GUARDIAN_FAILURES_KEY) == Some(&failures)
        && entry.metadata.get(GATEWAY_GUARDIAN_RESTARTS_KEY) == Some(&restarts)
        && entry.metadata.get(GATEWAY_GUARDIAN_ACTIVE_KEY) == Some(&active)
    {
        return Ok(true);
    }

    let mut patch = std::collections::HashMap::with_capacity(3);
    patch.insert(GATEWAY_GUARDIAN_FAILURES_KEY.to_string(), failures);
    patch.insert(GATEWAY_GUARDIAN_RESTARTS_KEY.to_string(), restarts);
    patch.insert(GATEWAY_GUARDIAN_ACTIVE_KEY.to_string(), active);
    let updated = registry.update_instance_metadata(key, &patch)?;
    Ok(updated)
}

#[cfg(feature = "gateway-daemon")]
pub(crate) async fn publish_guardian_status_async(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    status: crate::gateway_daemon::GatewayGuardianStatus,
) -> anyhow::Result<bool> {
    let reg = Arc::clone(registry);
    let key = key.clone();
    tokio::task::spawn_blocking(move || publish_guardian_status_inner(&reg, &key, &status))
        .await
        .map_err(|err| anyhow::anyhow!("guardian status publish task failed: {err}"))?
}

pub(crate) async fn republish_mcp_listener_async(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    handle: &crate::sidecar_mcp::SidecarMcpListenerHandle,
    dispatch_ready: bool,
) -> anyhow::Result<ServiceEntry> {
    let reg = Arc::clone(registry);
    let key = key.clone();
    let bind_addr = handle.bind_addr;
    let mcp_url = handle.mcp_url.clone();
    tokio::task::spawn_blocking(move || {
        republish_mcp_listener_values(&reg, &key, bind_addr, mcp_url, dispatch_ready)
    })
    .await
    .map_err(|err| anyhow::anyhow!("republish_mcp_listener task failed: {err}"))?
}

pub(crate) async fn mark_sidecar_boot_failure_async(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    stage: &str,
    reason: String,
) -> anyhow::Result<()> {
    let reg = Arc::clone(registry);
    let key = key.clone();
    let stage = stage.to_string();
    tokio::task::spawn_blocking(move || mark_sidecar_boot_failure(&reg, &key, &stage, reason))
        .await
        .map_err(|err| anyhow::anyhow!("mark_sidecar_boot_failure task failed: {err}"))?
}

pub(crate) async fn mark_sidecar_dispatch_ready_async(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
) -> anyhow::Result<ServiceEntry> {
    let reg = Arc::clone(registry);
    let key = key.clone();
    tokio::task::spawn_blocking(move || mark_sidecar_dispatch_ready(&reg, &key))
        .await
        .map_err(|err| anyhow::anyhow!("mark_sidecar_dispatch_ready task failed: {err}"))?
}

/// Re-write the FileRegistry row with the live MCP URL once the listener is
/// bound. The original `register()` call happens before the listener exists so
/// the row carries a placeholder `127.0.0.1:0` until this step runs.
///
/// Dispatch-ready sidecars become `Available`; diagnostic listeners keep
/// `Booting` plus `dispatch_status=unavailable` so gateway discovery can show
/// the URL for operators without routing calls through it.
///
/// Uses [`FileRegistry::patch_entry`] so concurrent `gateway_guardian_*`
/// metadata updates and the owning sentinel lock are preserved atomically.
pub(crate) fn republish_mcp_listener_values(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    bind_addr: std::net::SocketAddr,
    mcp_url: String,
    dispatch_ready: bool,
) -> anyhow::Result<ServiceEntry> {
    let mut updated_entry = None;
    let found = registry.patch_entry(key, |entry| {
        entry.host = bind_addr.ip().to_string();
        entry.port = bind_addr.port();
        entry.metadata.insert("mcp_url".to_string(), mcp_url);
        if dispatch_ready {
            entry.status = ServiceStatus::Available;
            entry.metadata.insert(
                DISPATCH_STATUS_METADATA_KEY.to_string(),
                DISPATCH_STATUS_READY.to_string(),
            );
            entry.metadata.insert(
                DISPATCH_READY_AT_UNIX_METADATA_KEY.to_string(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .to_string(),
            );
            entry.metadata.remove(FAILURE_REASON_METADATA_KEY);
            entry.metadata.remove(FAILURE_STAGE_METADATA_KEY);
            entry.metadata.remove(FAILURE_AT_UNIX_METADATA_KEY);
        } else {
            entry.status = ServiceStatus::Booting;
            entry.metadata.insert(
                DISPATCH_STATUS_METADATA_KEY.to_string(),
                DISPATCH_STATUS_UNAVAILABLE.to_string(),
            );
            entry.metadata.remove(DISPATCH_READY_AT_UNIX_METADATA_KEY);
        }
        updated_entry = Some(entry.clone());
        true
    })?;
    if !found {
        anyhow::bail!("registry row vanished before mcp_url republish");
    }
    updated_entry.ok_or_else(|| anyhow::anyhow!("registry row missing after mcp_url republish"))
}

pub(crate) fn mark_sidecar_boot_failure(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
    stage: &str,
    reason: String,
) -> anyhow::Result<()> {
    let found = registry.patch_entry(key, |entry| {
        entry.status = ServiceStatus::Booting;
        entry.metadata.insert(
            DISPATCH_STATUS_METADATA_KEY.to_string(),
            DISPATCH_STATUS_UNAVAILABLE.to_string(),
        );
        entry.metadata.remove(DISPATCH_READY_AT_UNIX_METADATA_KEY);
        entry
            .metadata
            .insert(FAILURE_STAGE_METADATA_KEY.to_string(), stage.to_string());
        entry
            .metadata
            .insert(FAILURE_REASON_METADATA_KEY.to_string(), reason);
        entry.metadata.insert(
            FAILURE_AT_UNIX_METADATA_KEY.to_string(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .to_string(),
        );
        true
    })?;
    if !found {
        anyhow::bail!("registry row vanished before sidecar failure metadata update");
    }
    Ok(())
}

pub(crate) fn mark_sidecar_dispatch_ready(
    registry: &Arc<FileRegistry>,
    key: &ServiceKey,
) -> anyhow::Result<ServiceEntry> {
    let mut updated_entry = None;
    let found = registry.patch_entry(key, |entry| {
        entry.status = ServiceStatus::Available;
        entry.metadata.insert(
            DISPATCH_STATUS_METADATA_KEY.to_string(),
            DISPATCH_STATUS_READY.to_string(),
        );
        entry.metadata.insert(
            DISPATCH_READY_AT_UNIX_METADATA_KEY.to_string(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .to_string(),
        );
        entry.metadata.remove(FAILURE_REASON_METADATA_KEY);
        entry.metadata.remove(FAILURE_STAGE_METADATA_KEY);
        entry.metadata.remove(FAILURE_AT_UNIX_METADATA_KEY);
        updated_entry = Some(entry.clone());
        true
    })?;
    if !found {
        anyhow::bail!("registry row vanished before sidecar dispatch-ready update");
    }
    updated_entry.ok_or_else(|| anyhow::anyhow!("registry row missing after dispatch-ready update"))
}

pub(crate) fn build_service_entry(args: &SidecarArgs, registry_dir: &Path) -> ServiceEntry {
    // The sidecar starts as Booting with a placeholder port. Once the MCP
    // listener binds, `republish_mcp_listener` swaps in the real endpoint. If
    // the HostRpc connection fails, the row still gets a diagnostic MCP URL but
    // stays Booting/unavailable so operators can diagnose it in Admin without
    // making it routable.
    let mut entry = ServiceEntry::new(&args.dcc, "127.0.0.1", 0)
        // The sentinel/PID belong to this sidecar service. The watched DCC is a
        // separate required lifetime so a surviving sidecar cannot become a
        // ghost instance after its host exits.
        .with_host_pid(args.watch_pid);
    entry.status = ServiceStatus::Booting;

    if let Some(uuid) = args.instance_id {
        entry.instance_id = uuid;
    }
    if let Some(ref name) = args.display_name {
        entry.display_name = Some(name.clone());
    }
    entry.version = args
        .app_version
        .as_deref()
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_owned);
    if let Some(ref ver) = args.adapter_version {
        entry.adapter_version = Some(ver.clone());
        entry.adapter_dcc = Some(args.dcc.clone());
    }

    entry.metadata.insert(
        ROLE_METADATA_KEY.to_string(),
        ROLE_PER_DCC_SIDECAR.to_string(),
    );
    entry.metadata.insert(
        SERVER_BINARY_VERSION_METADATA_KEY.to_string(),
        env!("CARGO_PKG_VERSION").to_string(),
    );
    entry
        .metadata
        .insert(INSTANCE_TYPE_METADATA_KEY.to_string(), "gui".to_string());
    entry
        .metadata
        .insert(HOST_RPC_URI_METADATA_KEY.to_string(), args.host_rpc.clone());
    if let Ok(scheme) = dcc_mcp_host_rpc::parse_scheme(&args.host_rpc) {
        entry
            .metadata
            .insert(HOST_RPC_SCHEME_METADATA_KEY.to_string(), scheme);
    }
    if let Some(url) = args
        .discovery_mcp_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        entry
            .metadata
            .insert(DISCOVERY_MCP_URL_METADATA_KEY.to_string(), url.to_string());
    }
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_BOOTING.to_string(),
    );
    let gateway_runtime_mode = sidecar_gateway_runtime_mode(args);
    let gateway_guardian_enabled = sidecar_gateway_guardian_enabled(args);
    let gateway_host = args
        .gateway_host
        .clone()
        .unwrap_or_else(|| args.host.clone());
    let gateway_auto_ensure =
        args.gateway_port > 0 && !args.no_ensure_gateway && !args.legacy_gateway_election;
    entry.metadata.insert(
        GATEWAY_RUNTIME_MODE_METADATA_KEY.to_string(),
        gateway_runtime_mode.to_string(),
    );
    entry.metadata.insert(
        GATEWAY_GUARDIAN_ENABLED_METADATA_KEY.to_string(),
        gateway_guardian_enabled.to_string(),
    );
    entry.metadata.insert(
        GATEWAY_RECOVERY_DRIVER_METADATA_KEY.to_string(),
        gateway_recovery_driver(gateway_runtime_mode, gateway_guardian_enabled).to_string(),
    );
    entry.metadata.insert(
        GATEWAY_AUTO_ENSURE_METADATA_KEY.to_string(),
        gateway_auto_ensure.to_string(),
    );
    entry
        .metadata
        .insert(GATEWAY_HOST_METADATA_KEY.to_string(), gateway_host.clone());
    entry.metadata.insert(
        GATEWAY_PORT_METADATA_KEY.to_string(),
        args.gateway_port.to_string(),
    );
    entry.metadata.insert(
        GATEWAY_HEALTH_URL_METADATA_KEY.to_string(),
        format!("http://{}:{}/health", gateway_host, args.gateway_port),
    );
    entry.metadata.insert(
        GATEWAY_REMOTE_HOST_METADATA_KEY.to_string(),
        args.gateway_remote_host.clone(),
    );
    entry.metadata.insert(
        GATEWAY_REMOTE_PORT_METADATA_KEY.to_string(),
        args.gateway_remote_port.to_string(),
    );
    entry.metadata.insert(
        GATEWAY_LAUNCH_LOCK_METADATA_KEY.to_string(),
        registry_dir
            .join("gateway-launch.lock")
            .display()
            .to_string(),
    );
    entry.metadata.insert(
        REGISTRY_DIR_METADATA_KEY.to_string(),
        registry_dir.display().to_string(),
    );
    entry.metadata.insert(
        REGISTRATION_REFRESH_MODE_METADATA_KEY.to_string(),
        REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT.to_string(),
    );
    entry
        .metadata
        .insert("sidecar_pid".to_string(), std::process::id().to_string());

    entry
}

pub(crate) use dcc_mcp_gateway_ensure::default_registry_dir;
