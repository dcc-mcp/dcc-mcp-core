use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceKey};
use tokio::sync::watch;

use crate::is_process_alive;

use super::native_metadata::NativeMetadataFeed;
use super::registry::mark_sidecar_dispatch_ready_async;
#[cfg(feature = "gateway-daemon")]
use super::registry::publish_guardian_status_async;
use super::{ExitReason, SidecarArgs};

/// Connect the freshly-instantiated [`dcc_mcp_host_rpc::HostRpcClient`] to the DCC.
///
/// Wrapped as a separate helper so the caller can keep the `match`
/// arms in `run()` shallow and so the timeout / log surface is in
/// one place.
pub(crate) async fn client_connect(
    mut client: Box<dyn dcc_mcp_host_rpc::HostRpcClient>,
    endpoint: &str,
    timeout: Duration,
) -> Result<Box<dyn dcc_mcp_host_rpc::HostRpcClient>, dcc_mcp_host_rpc::HostRpcError> {
    client.connect(endpoint, timeout).await?;
    Ok(client)
}

pub(crate) fn spawn_ppid_watcher(
    parent_pid: u32,
    poll_interval: Duration,
    exit_tx: watch::Sender<Option<ExitReason>>,
) {
    tokio::spawn(async move {
        loop {
            if !is_process_alive(parent_pid) {
                tracing::info!(
                    parent_pid,
                    "parent DCC process no longer alive - signalling sidecar exit"
                );
                let _ = exit_tx.send(Some(ExitReason::ParentDied));
                return;
            }
            tokio::time::sleep(poll_interval).await;
        }
    });
}

pub(crate) fn spawn_sidecar_heartbeat(
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    entry: ServiceEntry,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_entry = entry;
        loop {
            tokio::time::sleep(interval).await;

            // A gateway restart can rewrite services.json while this sidecar
            // remains alive. Keep the most recent complete row so a missing
            // registration can be restored with the same instance identity,
            // endpoint and host binding before the next heartbeat.
            if let Ok(Some(current)) = registry.get_async(key.clone()).await {
                last_entry = current;
            }
            match registry.heartbeat_async(key.clone()).await {
                Ok(true) => {}
                Ok(false) => match registry.register_async(last_entry.clone()).await {
                    Ok(()) => tracing::info!(
                        dcc = %key.dcc_type,
                        instance_id = %key.instance_id,
                        "sidecar registry row restored after heartbeat miss"
                    ),
                    Err(err) => tracing::warn!(
                        dcc = %key.dcc_type,
                        instance_id = %key.instance_id,
                        error = %err,
                        "sidecar registry row restore failed after heartbeat miss"
                    ),
                },
                Err(err) => {
                    tracing::warn!(
                        dcc = %key.dcc_type,
                        instance_id = %key.instance_id,
                        error = %err,
                        "sidecar heartbeat failed"
                    );
                }
            }
        }
    })
}

/// Merge an adapter metadata file into the row: once at startup, then once per
/// `interval`.
///
/// This runs as its own task, independent of [`spawn_sidecar_heartbeat`], so a
/// slow or stuck file read can never delay heartbeat renewal. Polls are
/// sequential, so at most one is in flight; file and registry I/O run on the
/// blocking pool.
pub(crate) fn spawn_sidecar_metadata_feed(
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    interval: Duration,
    feed: NativeMetadataFeed,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut feed = feed;
        loop {
            let registry = Arc::clone(&registry);
            let key = key.clone();
            match tokio::task::spawn_blocking(move || {
                feed.sync(&registry, &key);
                feed
            })
            .await
            {
                Ok(returned) => feed = returned,
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "sidecar metadata sync task failed; adapter metadata disabled"
                    );
                    return;
                }
            }
            tokio::time::sleep(interval).await;
        }
    })
}

/// Periodically sync the guardian watchdog's live status into the sidecar's
/// FileRegistry metadata so admin UI and diagnostics surfaces can show the
/// fallback reason and current watchdog state.
#[cfg(feature = "gateway-daemon")]
pub(crate) fn spawn_guardian_status_publisher(
    handle: crate::gateway_daemon::GatewayGuardianHandle,
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_published: Option<crate::gateway_daemon::GatewayGuardianStatus> = None;
        loop {
            tokio::time::sleep(interval).await;
            let status = handle.status();
            if last_published == Some(status) {
                continue;
            }
            match publish_guardian_status_async(&registry, &key, status).await {
                Ok(true) => last_published = Some(status),
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(
                        dcc = %key.dcc_type,
                        instance_id = %key.instance_id,
                        error = %err,
                        "sidecar guardian status publisher failed to update registry"
                    );
                }
            }
        }
    })
}

pub(crate) fn should_retry_host_rpc_connect(args: &SidecarArgs) -> bool {
    match dcc_mcp_host_rpc::parse_scheme(&args.host_rpc) {
        Ok(scheme) => scheme != "stub" || args.allow_stub_dispatch_ready,
        Err(_) => false,
    }
}

pub(crate) fn spawn_host_rpc_reconnector(
    state: crate::sidecar_mcp::SidecarMcpState,
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    host_rpc: String,
    connect_timeout: Duration,
    allow_stub_dispatch_ready: bool,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(interval).await;
            let client = match dcc_mcp_host_rpc::client_for_uri(&host_rpc) {
                Ok(client) => client,
                Err(err) => {
                    tracing::warn!(
                        host_rpc = %host_rpc,
                        error = %err,
                        "sidecar host-rpc reconnect stopped because the URI scheme is unsupported"
                    );
                    return;
                }
            };
            match client_connect(client, &host_rpc, connect_timeout).await {
                Ok(connected) => {
                    if connected.uri_scheme() == "stub" && !allow_stub_dispatch_ready {
                        tracing::debug!(
                            host_rpc = %host_rpc,
                            "sidecar host-rpc reconnect ignored test-only stub endpoint"
                        );
                        return;
                    }
                    state.replace_host_rpc(connected).await;
                    if let Err(err) = mark_sidecar_dispatch_ready_async(&registry, &key).await {
                        tracing::warn!(
                            dcc = %key.dcc_type,
                            instance_id = %key.instance_id,
                            error = %err,
                            "FileRegistry failed to publish sidecar dispatch-ready after host-rpc reconnect"
                        );
                    }
                    tracing::info!(
                        dcc = %key.dcc_type,
                        instance_id = %key.instance_id,
                        host_rpc = %host_rpc,
                        "sidecar host-rpc reconnect succeeded"
                    );
                    return;
                }
                Err(err) => {
                    tracing::debug!(
                        host_rpc = %host_rpc,
                        error = %err,
                        "sidecar host-rpc reconnect attempt failed"
                    );
                }
            }
        }
    })
}
