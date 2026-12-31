use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_transport::discovery::file_registry::{FileRegistry, RegistrationCancelToken};
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceKey};
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::is_process_alive;

use super::native_metadata::NativeMetadataFeed;
#[cfg(feature = "gateway-daemon")]
use super::registry::publish_guardian_status_async;
use super::registry::{
    apply_mcp_listener_values, apply_sidecar_dispatch_ready, has_dispatch_ready_metadata,
    mark_sidecar_dispatch_ready_async, republish_mcp_listener_values,
};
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

#[derive(Clone)]
struct PublishedListener {
    bind_addr: SocketAddr,
    mcp_url: String,
}

enum PendingSync {
    Listener {
        bind_addr: SocketAddr,
        mcp_url: String,
        dispatch_ready: bool,
    },
    DispatchReady,
}

struct RestoreGate {
    stopped: bool,
    in_flight: Option<Arc<RegistrationCancelToken>>,
}

struct CachedEntry {
    entry: ServiceEntry,
    generation: u64,
    listener: Option<PublishedListener>,
    dispatch_ready: bool,
}

/// Shared state between the sidecar lifecycle and its heartbeat task so
/// startup endpoint/readiness updates are retained immediately (even if an
/// initial registry patch missed a removed row) and shutdown can cancel any
/// in-flight restore before deregistering the row.
#[derive(Clone)]
pub(crate) struct SidecarHeartbeatState {
    last_entry: Arc<Mutex<CachedEntry>>,
    restore_gate: Arc<Mutex<RestoreGate>>,
}

impl SidecarHeartbeatState {
    pub(crate) fn new(entry: ServiceEntry) -> Self {
        Self {
            last_entry: Arc::new(Mutex::new(CachedEntry {
                entry,
                generation: 0,
                listener: None,
                dispatch_ready: false,
            })),
            restore_gate: Arc::new(Mutex::new(RestoreGate {
                stopped: false,
                in_flight: None,
            })),
        }
    }

    pub(crate) fn update_entry(&self, entry: ServiceEntry) {
        let mut cached = self.last_entry.lock();
        cached.entry = entry;
        cached.generation = cached.generation.wrapping_add(1);
    }

    pub(crate) fn update_entry_if_generation(
        &self,
        observed_generation: u64,
        entry: ServiceEntry,
    ) -> bool {
        let mut cached = self.last_entry.lock();
        if cached.generation != observed_generation {
            return false;
        }
        cached.entry = entry;
        cached.generation = cached.generation.wrapping_add(1);
        true
    }

    /// Record the bound MCP listener endpoint in the cached row so heartbeat
    /// restoration and retries retain it even if the initial registry patch
    /// failed because the row was temporarily missing.
    pub(crate) fn record_listener_published(
        &self,
        bind_addr: SocketAddr,
        mcp_url: String,
        dispatch_ready: bool,
    ) {
        let mut cached = self.last_entry.lock();
        cached.listener = Some(PublishedListener {
            bind_addr,
            mcp_url: mcp_url.clone(),
        });
        if dispatch_ready {
            cached.dispatch_ready = true;
        }
        let effective_ready = cached.dispatch_ready;
        apply_mcp_listener_values(&mut cached.entry, bind_addr, &mcp_url, effective_ready);
        cached.generation = cached.generation.wrapping_add(1);
    }

    /// Record that HostRpc is connected and the sidecar is dispatch-ready so
    /// heartbeat restoration and retries publish `Available`/`ready` even if
    /// the initial registry patch failed because the row was missing.
    pub(crate) fn record_dispatch_ready(&self) {
        let mut cached = self.last_entry.lock();
        cached.dispatch_ready = true;
        apply_sidecar_dispatch_ready(&mut cached.entry);
        cached.generation = cached.generation.wrapping_add(1);
    }

    pub(crate) fn entry_generation(&self) -> u64 {
        self.last_entry.lock().generation
    }

    pub(crate) fn update_entry_from_read(
        &self,
        observed_generation: u64,
        mut observed: ServiceEntry,
    ) {
        let mut cached = self.last_entry.lock();
        // Ignore stale registry reads if a newer lifecycle write landed in between.
        if cached.generation != observed_generation {
            return;
        }
        // Avoid letting a stale pre-publication read overwrite a published endpoint.
        if cached.entry.port != 0 && observed.port == 0 {
            return;
        }
        if let Some(listener) = cached.listener.clone() {
            let needs_listener = observed.port != listener.bind_addr.port()
                || observed.metadata.get("mcp_url").map(String::as_str)
                    != Some(listener.mcp_url.as_str());
            if needs_listener {
                apply_mcp_listener_values(
                    &mut observed,
                    listener.bind_addr,
                    &listener.mcp_url,
                    cached.dispatch_ready,
                );
            }
        }
        // Once `dispatch_status=ready` is present, preserve newer statuses
        // such as `Booting`, `Unreachable`, or `Busy` written by gateway health
        // probes or pool leases.
        if cached.dispatch_ready && !has_dispatch_ready_metadata(&observed) {
            apply_sidecar_dispatch_ready(&mut observed);
        }
        cached.entry = observed;
    }

    fn pending_sync_for(&self, observed: &ServiceEntry) -> Option<PendingSync> {
        let cached = self.last_entry.lock();
        if let Some(listener) = &cached.listener {
            let listener_mismatch = observed.port != listener.bind_addr.port()
                || observed.metadata.get("mcp_url").map(String::as_str)
                    != Some(listener.mcp_url.as_str());
            if listener_mismatch {
                return Some(PendingSync::Listener {
                    bind_addr: listener.bind_addr,
                    mcp_url: listener.mcp_url.clone(),
                    dispatch_ready: cached.dispatch_ready,
                });
            }
        }
        if cached.dispatch_ready && !has_dispatch_ready_metadata(observed) {
            return Some(PendingSync::DispatchReady);
        }
        None
    }

    pub(crate) fn snapshot_entry(&self) -> ServiceEntry {
        self.last_entry.lock().entry.clone()
    }

    /// Prevent future heartbeat restores and cancel any in-flight restore
    /// token before shutdown calls `deregister_async`.
    pub(crate) fn stop_restores(&self) {
        let token = {
            let mut gate = self.restore_gate.lock();
            gate.stopped = true;
            gate.in_flight.take()
        };
        if let Some(token) = token {
            let _ = token.cancel();
        }
    }

    fn is_stopped(&self) -> bool {
        self.restore_gate.lock().stopped
    }

    fn begin_restore(&self) -> Option<Arc<RegistrationCancelToken>> {
        let mut gate = self.restore_gate.lock();
        if gate.stopped {
            return None;
        }
        let token = RegistrationCancelToken::new();
        gate.in_flight = Some(Arc::clone(&token));
        Some(token)
    }

    fn finish_restore(&self) {
        self.restore_gate.lock().in_flight = None;
    }
}

pub(crate) fn spawn_sidecar_heartbeat(
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    state: SidecarHeartbeatState,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(interval).await;

            if state.is_stopped() {
                return;
            }

            // A gateway restart can rewrite services.json while this sidecar
            // remains alive. Keep the most recent complete row so a missing
            // registration can be restored with the same instance identity,
            // endpoint and host binding before the next heartbeat.
            let observed_generation = state.entry_generation();
            let observed = registry.get_async(key.clone()).await.ok().flatten();
            if let Some(current) = observed {
                if let Some(pending) = state.pending_sync_for(&current) {
                    if state.is_stopped() {
                        return;
                    }
                    let sync_result = match pending {
                        PendingSync::Listener {
                            bind_addr,
                            mcp_url,
                            dispatch_ready,
                        } => {
                            let reg = Arc::clone(&registry);
                            let key = key.clone();
                            tokio::task::spawn_blocking(move || {
                                republish_mcp_listener_values(
                                    &reg,
                                    &key,
                                    bind_addr,
                                    mcp_url,
                                    dispatch_ready,
                                )
                            })
                            .await
                            .unwrap_or_else(|err| {
                                Err(anyhow::anyhow!("listener retry task failed: {err}"))
                            })
                        }
                        PendingSync::DispatchReady => {
                            mark_sidecar_dispatch_ready_async(&registry, &key).await
                        }
                    };
                    match sync_result {
                        Ok(updated) => {
                            let _ = state.update_entry_if_generation(observed_generation, updated);
                        }
                        Err(err) => tracing::debug!(
                            dcc = %key.dcc_type,
                            instance_id = %key.instance_id,
                            error = %err,
                            "sidecar heartbeat deferred pending publication retry"
                        ),
                    }
                } else {
                    state.update_entry_from_read(observed_generation, current);
                }
            }
            match registry.heartbeat_async(key.clone()).await {
                Ok(true) => {}
                Ok(false) => {
                    let Some(token) = state.begin_restore() else {
                        return;
                    };
                    let snapshot = state.snapshot_entry();
                    let result = registry.register_cancellable_async(snapshot, token).await;
                    state.finish_restore();
                    match result {
                        Ok(true) => tracing::info!(
                            dcc = %key.dcc_type,
                            instance_id = %key.instance_id,
                            "sidecar registry row restored after heartbeat miss"
                        ),
                        Ok(false) => {
                            tracing::debug!(
                                dcc = %key.dcc_type,
                                instance_id = %key.instance_id,
                                "sidecar registry row restore cancelled for shutdown"
                            );
                            return;
                        }
                        Err(err) => tracing::warn!(
                            dcc = %key.dcc_type,
                            instance_id = %key.instance_id,
                            error = %err,
                            "sidecar registry row restore failed after heartbeat miss"
                        ),
                    }
                }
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_host_rpc_reconnector(
    state: crate::sidecar_mcp::SidecarMcpState,
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    heartbeat_state: SidecarHeartbeatState,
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
                    heartbeat_state.record_dispatch_ready();
                    match mark_sidecar_dispatch_ready_async(&registry, &key).await {
                        Ok(updated) => heartbeat_state.update_entry(updated),
                        Err(err) => {
                            tracing::warn!(
                                dcc = %key.dcc_type,
                                instance_id = %key.instance_id,
                                error = %err,
                                "FileRegistry failed to publish sidecar dispatch-ready after host-rpc reconnect; heartbeat will retry"
                            );
                        }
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

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;
