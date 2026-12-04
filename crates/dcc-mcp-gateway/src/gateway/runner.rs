use super::port_recovery::{
    RECOVERY_BIND_ATTEMPTS, reap_service_dead_port_holder, service_dead_port_holder_pid,
};
use super::*;

use dcc_mcp_transport::discovery::file_registry::RegistrationCancelToken;
use futures::FutureExt;

/// Extract a human-readable message from a panic payload.
fn panic_message(info: &dyn std::any::Any) -> String {
    if let Some(s) = info.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn apply_live_snapshot(entry: &mut ServiceEntry, snapshot: &LiveSnapshot) {
    if let Some(scene) = &snapshot.scene {
        entry.scene = (!scene.is_empty()).then(|| scene.clone());
    }
    if let Some(version) = &snapshot.version {
        entry.version = (!version.is_empty()).then(|| version.clone());
    }
    if !snapshot.documents.is_empty() {
        entry.documents = snapshot
            .documents
            .iter()
            .filter(|document| !document.is_empty())
            .cloned()
            .collect();
        if let Some(display_name) = &snapshot.display_name {
            entry.display_name = (!display_name.is_empty()).then(|| display_name.clone());
        }
    }
    for (name, value) in &snapshot.metadata {
        if value.is_empty() {
            entry.metadata.remove(name);
        } else {
            entry.metadata.insert(name.clone(), value.clone());
        }
    }
    for (name, value) in &snapshot.extras {
        if value.is_null() {
            entry.extras.remove(name);
        } else {
            entry.extras.insert(name.clone(), value.clone());
        }
    }
    entry.touch();
}

fn same_registration_identity(
    registry: &FileRegistry,
    expected: &ServiceEntry,
    observed: &ServiceEntry,
) -> bool {
    let canonical_sentinel = registry.sentinel_path_for(&expected.key());
    expected.key() == observed.key()
        && expected.host == observed.host
        && expected.port == observed.port
        && expected.transport_address == observed.transport_address
        && expected.pid == observed.pid
        && expected.host_pid == observed.host_pid
        && observed.sentinel_path.as_deref() == Some(canonical_sentinel.as_path())
        && registry.owns_sentinel(&expected.key())
}

async fn refresh_or_republish_registration(
    registry: Arc<FileRegistry>,
    key: ServiceKey,
    template: ServiceEntry,
    snapshot: Option<LiveSnapshot>,
    registration_active: Arc<std::sync::atomic::AtomicBool>,
) {
    let task = tokio::task::spawn_blocking(move || {
        let refresh_result = if let Some(snapshot) = &snapshot {
            let documents = if snapshot.documents.is_empty() {
                None
            } else {
                Some(snapshot.documents.as_slice())
            };
            let display_name = if documents.is_some() {
                snapshot.display_name.as_deref()
            } else {
                None
            };
            registry.update_snapshot(
                &key,
                ServiceSnapshot {
                    scene: snapshot.scene.as_deref(),
                    version: snapshot.version.as_deref(),
                    documents,
                    display_name,
                    metadata: Some(&snapshot.metadata),
                    extras: Some(&snapshot.extras),
                },
            )
        } else {
            registry.heartbeat(&key)
        };

        match refresh_result {
            Ok(true) => {}
            Ok(false) if registration_active.load(std::sync::atomic::Ordering::Acquire) => {
                let mut recovered = template;
                if let Some(snapshot) = &snapshot {
                    apply_live_snapshot(&mut recovered, snapshot);
                } else {
                    recovered.touch();
                }
                if !registration_active.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                match registry.register(recovered) {
                    Ok(()) => tracing::warn!(
                        dcc_type = %key.dcc_type,
                        instance_id = %key.instance_id,
                        "FileRegistry row disappeared; heartbeat re-registered the live instance"
                    ),
                    Err(error) => tracing::warn!(
                        error = %error,
                        dcc_type = %key.dcc_type,
                        instance_id = %key.instance_id,
                        "heartbeat failed to re-register the missing FileRegistry row"
                    ),
                }
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(
                error = %error,
                dcc_type = %key.dcc_type,
                instance_id = %key.instance_id,
                "FileRegistry heartbeat refresh failed"
            ),
        }
    });
    if let Err(error) = task.await {
        tracing::warn!(%error, "FileRegistry heartbeat task panicked");
    }
}

/// Orchestrates FileRegistry registration, heartbeat, stale cleanup, and the
/// optional gateway HTTP server.
pub struct GatewayRunner {
    /// Gateway configuration.
    pub config: GatewayConfig,
    /// Shared file-based service registry.
    pub registry: Arc<FileRegistry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResidentGatewayHealth {
    Healthy,
    Unhealthy,
}

impl GatewayRunner {
    /// Create a new runner, initializing (or loading) the `FileRegistry` from
    /// `config.registry_dir`, the `DCC_MCP_REGISTRY_DIR` environment variable,
    /// or `~/.dcc-mcp/registry-live` (in that order of precedence).
    pub fn new(config: GatewayConfig) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let dir = config
            .registry_dir
            .clone()
            .map(Ok)
            .unwrap_or_else(dcc_mcp_gateway_ensure::default_registry_dir)?;
        let registry = FileRegistry::new(&dir)?;
        Ok(Self {
            config,
            registry: Arc::new(registry),
        })
    }

    /// Register `entry`, start heartbeat, and run the liveness-aware gateway election.
    ///
    /// ## Election algorithm
    ///
    /// 1. **Win**: binds the gateway port → becomes gateway immediately.
    ///    - Registers a `__gateway__` sentinel with its own version in FileRegistry.
    ///    - Periodically checks whether any live instance has a *newer* version;
    ///      if so, initiates voluntary yield (graceful shutdown of its listener).
    ///
    /// 2. **Lose + healthy resident**: registers as a plain DCC instance
    ///    even when this process has a newer version. Healthy co-existing
    ///    DCCs must not drop active MCP clients just because another adapter
    ///    started.
    ///
    /// 3. **Lose + missing or unhealthy resident**:
    ///    - First tries a cooperative [`POST /gateway/yield`] when this
    ///      process is newer and the incumbent supports it.
    ///    - Regardless of the response, enters a **challenger retry loop** that
    ///      polls the port every `challenger_poll_interval_secs` for up to
    ///      `challenger_timeout_secs`.
    ///    - When the port becomes free (old gateway yielded or crashed),
    ///      the challenger binds it and becomes the new gateway.
    ///
    /// ## Live scene/version updates
    ///
    /// Pass `metadata_provider` to keep the `scene` and `version` fields in the
    /// `FileRegistry` in sync with the running DCC application.  The closure is
    /// called on every heartbeat tick and the returned snapshot is written via
    /// `FileRegistry::update_snapshot`. This ensures that
    /// `list_dcc_instances` always shows the currently open scene — even when the
    /// user opens a different file after the server was started.
    pub async fn start(
        &self,
        entry: ServiceEntry,
        metadata_provider: Option<MetadataProvider>,
    ) -> Result<GatewayHandle, Box<dyn std::error::Error + Send + Sync>> {
        let service_key = entry.key();
        let registration_template = entry.clone();
        let registration_active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (startup_ready_tx, startup_ready_rx) = tokio::sync::watch::channel(false);

        // Guard `service_key` and any returned `ElectionOutcome` across all
        // startup `.await`s and early `Err` paths until `GatewayHandle` takes
        // ownership synchronously at the end of `start()`.
        struct StartGatewayGuard {
            registry: Arc<FileRegistry>,
            service_key: Option<ServiceKey>,
            registration_token: Option<Arc<RegistrationCancelToken>>,
            election_outcome: Option<ElectionOutcome>,
        }

        impl StartGatewayGuard {
            fn clear_entry(&mut self) {
                self.service_key = None;
                self.registration_token = None;
            }

            fn disarm_and_take_outcome(&mut self) -> Option<ElectionOutcome> {
                self.clear_entry();
                self.election_outcome.take()
            }
        }

        impl Drop for StartGatewayGuard {
            fn drop(&mut self) {
                if let Some(outcome) = self.election_outcome.take() {
                    let parts = outcome.into_parts();
                    for abort in parts.listener_aborts {
                        abort.abort();
                    }
                    if let Some(abort) = parts.gateway_abort {
                        abort.abort();
                    }
                    if let Some(abort) = parts.challenger_abort {
                        abort.abort();
                    }
                    if let Some(supervisor) = parts.gateway_supervisor {
                        supervisor.abort();
                    }
                    drop(parts.gateway_thread);
                    if let Some(key) = parts.sentinel_key {
                        let _ = self.registry.deregister(&key);
                    }
                }
                let should_deregister = self
                    .registration_token
                    .take()
                    .is_none_or(|token| token.cancel());
                if should_deregister {
                    if let Some(key) = self.service_key.take() {
                        let _ = self.registry.deregister(&key);
                    }
                } else {
                    self.service_key = None;
                }
            }
        }

        let entry_token = RegistrationCancelToken::new();
        let mut start_guard = StartGatewayGuard {
            registry: self.registry.clone(),
            service_key: Some(service_key.clone()),
            registration_token: Some(entry_token.clone()),
            election_outcome: None,
        };

        // ── Register in FileRegistry ─────────────────────────────────────
        self.registry
            .register_cancellable_async(entry, entry_token)
            .await?;
        tracing::info!(instance = %service_key.instance_id, "Registered in FileRegistry");

        // ── Gateway election ──────────────────────────────────────────────
        if self.config.gateway_port > 0 {
            let outcome = self
                .run_election_with_startup_ready(Some(startup_ready_rx))
                .await?;
            start_guard.election_outcome = Some(outcome);
        }

        // Startup hygiene runs inside the gateway task group and may race the
        // initial registration. Force a durable readback before trusting the
        // in-memory cache; mtime-based refresh is insufficient on coarse
        // filesystems and after an external replacement.
        let mut observed = self
            .registry
            .reload_from_disk_async()
            .await?
            .into_iter()
            .find(|entry| entry.key() == service_key);
        if let Some(entry) = observed.as_ref()
            && !same_registration_identity(&self.registry, &registration_template, entry)
        {
            // Do not delete a replacement row owned by another identity; still
            // let `start_guard` tear down our own `election_outcome`.
            start_guard.clear_entry();
            return Err(format!(
                "FileRegistry identity for {} was replaced during startup",
                service_key.instance_id
            )
            .into());
        }
        if observed.is_none() {
            let repair_token = RegistrationCancelToken::new();
            start_guard.registration_token = Some(repair_token.clone());
            self.registry
                .register_cancellable_async(registration_template.clone(), repair_token)
                .await?;
            observed = self
                .registry
                .reload_from_disk_async()
                .await?
                .into_iter()
                .find(|entry| entry.key() == service_key);
            let Some(entry) = observed.as_ref() else {
                start_guard.clear_entry();
                return Err("FileRegistry registration disappeared during startup".into());
            };
            if !same_registration_identity(&self.registry, &registration_template, entry) {
                start_guard.clear_entry();
                return Err(format!(
                    "FileRegistry identity for {} changed during registration",
                    service_key.instance_id
                )
                .into());
            }
            tracing::warn!(
                instance = %service_key.instance_id,
                "FileRegistry row disappeared during gateway startup; restored registration"
            );
        }
        let _ = startup_ready_tx.send(true);
        let election_outcome = start_guard.disarm_and_take_outcome();

        // Start heartbeats only after the forced startup readback/repair has
        // completed. The first Tokio tick is immediate; starting it earlier
        // would allow a stale template to race this recovery transaction.
        let heartbeat_abort = if self.config.heartbeat_secs > 0 {
            let reg = self.registry.clone();
            let key = service_key.clone();
            let secs = self.config.heartbeat_secs;
            let provider = metadata_provider;
            let template = registration_template.clone();
            let active = registration_active.clone();
            let h = tokio::spawn(async move {
                loop {
                    let reg = reg.clone();
                    let key_inner = key.clone();
                    let provider = provider.clone();
                    let template = template.clone();
                    let active = active.clone();
                    let result = std::panic::AssertUnwindSafe(async move {
                        let mut tick = tokio::time::interval(Duration::from_secs(secs));
                        loop {
                            tick.tick().await;
                            if !active.load(std::sync::atomic::Ordering::Acquire) {
                                break;
                            }
                            let snapshot = provider.as_ref().map(|provider| provider());
                            refresh_or_republish_registration(
                                reg.clone(),
                                key_inner.clone(),
                                template.clone(),
                                snapshot,
                                active.clone(),
                            )
                            .await;
                        }
                    })
                    .catch_unwind()
                    .await;

                    let msg = match result {
                        Err(panic_info) => panic_message(&*panic_info),
                        Ok(()) => break,
                    };
                    tracing::error!(
                        instance = %key.instance_id,
                        panic = %msg,
                        "Heartbeat task panicked — restarting in 5s"
                    );
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
            Some(h.abort_handle())
        } else {
            None
        };

        // Issue #718: on clean shutdown the `Drop` impl deregisters every
        // key we own (the instance row, plus the gateway sentinel if we
        // won the election), so `services.json` no longer carries zombie
        // "available" rows for the full `stale_timeout_secs` window.
        let (
            is_gateway,
            gateway_abort,
            challenger_abort,
            gateway_supervisor,
            listener_aborts,
            gateway_thread,
            sentinel_key,
        ) = match election_outcome.map(ElectionOutcome::into_parts) {
            Some(parts) => (
                parts.is_gateway,
                parts.gateway_abort,
                parts.challenger_abort,
                parts.gateway_supervisor,
                parts.listener_aborts,
                parts.gateway_thread,
                parts.sentinel_key,
            ),
            None => (false, None, None, None, Vec::new(), None, None),
        };

        let mut pending_deregister = Vec::with_capacity(2);
        pending_deregister.push(service_key.clone());
        if let Some(k) = sentinel_key {
            pending_deregister.push(k);
        }

        Ok(GatewayHandle {
            is_gateway,
            service_key,
            heartbeat_abort,
            gateway_abort,
            gateway_supervisor,
            listener_aborts,
            gateway_thread,
            challenger_abort,
            registry: self.registry.clone(),
            pending_deregister,
            registration_active,
        })
    }

    /// Core liveness-aware election logic, extracted for clarity.
    ///
    /// Public so out-of-process sidecars can re-run election after the
    /// incumbent gateway dies without restarting the whole DCC host.
    pub async fn run_election(
        &self,
    ) -> Result<ElectionOutcome, Box<dyn std::error::Error + Send + Sync>> {
        self.run_election_with_startup_ready(None).await
    }

    async fn run_election_with_startup_ready(
        &self,
        startup_ready: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Result<ElectionOutcome, Box<dyn std::error::Error + Send + Sync>> {
        let stale_timeout = Duration::from_secs(self.config.stale_timeout_secs);
        let backend_timeout = Duration::from_millis(self.config.backend_timeout_ms);
        let async_dispatch_timeout = Duration::from_millis(self.config.async_dispatch_timeout_ms);
        let wait_terminal_timeout = Duration::from_millis(self.config.wait_terminal_timeout_ms);
        let route_ttl = Duration::from_secs(self.config.route_ttl_secs);
        let max_routes_per_session = self.config.max_routes_per_session as usize;
        let own_version = self.config.server_version.clone();
        let own_adapter_version = self.config.adapter_version.clone();
        let own_adapter_dcc = self.config.adapter_dcc.clone();
        let gateway_name = self.effective_gateway_name();

        // Prune dead FileRegistry entries BEFORE election so:
        //
        //   1. The win path writes its sentinel into a clean registry —
        //      no zombie ``__gateway__`` row from a previously-crashed
        //      gateway lingering alongside ours. Otherwise peers'
        //      ``list_instances(__gateway__).next()`` could pick up the
        //      ghost and run challenger logic against a phantom version.
        //
        //   2. The loss path's resident-sentinel lookup is honest: when
        //      bind fails because the kernel still holds the port in
        //      TIME_WAIT (Windows: up to 2 min after a gateway crash),
        //      ``resident`` correctly reports "no live gateway" instead
        //      of returning the dead one. Without this prune, peers
        //      running the same crate version as the dead gateway would
        //      stay as plain instances forever — never even spawning
        //      the challenger loop that would eventually take over.
        //
        // The prune is cheap on a healthy registry (no rows to evict,
        // no I/O). The flush only happens when at least one row is
        // dropped. RFC #998 follow-up (2026-05-16).
        let pruned = self.registry.prune_dead_entries_async().await.unwrap_or(0);
        if pruned > 0 {
            tracing::info!(
                port = self.config.gateway_port,
                pruned,
                "Pruned dead FileRegistry entries before election"
            );
        }

        match try_bind_port_opt(&self.config.host, self.config.gateway_port).await {
            // ── We won the port ───────────────────────────────────────────
            Some(listener) => {
                // Sweep any leftover ``__gateway__`` sentinels before
                // writing our own. Only one process can actually own the
                // port we just bound — the OS guarantees that — so any
                // pre-existing sentinel row is stale. Rows belonging to
                // dead PIDs would already have been removed by the
                // ``prune_dead_entries`` call above, but rows owned by
                // LIVE peers that previously held the gateway role
                // (then lost it in a restart / failover) survive that
                // prune. Leaving them in the registry would let peers'
                // resident-sentinel lookups pick up a phantom version
                // and run challenger logic against it, or worse fall
                // into the "same-or-stronger" plain-instance branch
                // when our own sentinel happens to sort second.
                //
                // We are about to register the authoritative sentinel
                // for this port — replacement, not co-existence. RFC
                // #998 follow-up (sentinel-rotation pollution observed
                // in three-Maya live session, 2026-05-16).
                {
                    let existing = self
                        .registry
                        .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
                        .await
                        .unwrap_or_default();
                    for entry in &existing {
                        let _ = self.registry.deregister_async(entry.key()).await;
                    }
                    if !existing.is_empty() {
                        tracing::info!(
                            cleared = existing.len(),
                            "Cleared stale __gateway__ sentinels before writing our own"
                        );
                    }
                }

                // Write a sentinel entry so challengers can read our version.
                // `ServiceEntry::new` auto-populates `pid` with our process id,
                // so a crash of *this* process makes the sentinel prunable by
                // `prune_dead_pids` on other peers (issue #227).
                //
                // Issue maya#137: stamp adapter_version + adapter_dcc on the
                // sentinel so peers can apply the three-tier election
                // comparison (crate version → adapter version → real-DCC
                // tiebreaker).
                let mut sentinel = ServiceEntry::new(
                    GATEWAY_SENTINEL_DCC_TYPE,
                    &self.config.host,
                    self.config.gateway_port,
                );
                sentinel.version = Some(own_version.clone());
                sentinel.adapter_version = own_adapter_version.clone();
                sentinel.adapter_dcc = own_adapter_dcc.clone();
                stamp_gateway_sentinel(
                    &mut sentinel,
                    &gateway_name,
                    "active",
                    self.config.gateway_persist,
                    self.config.gateway_idle_timeout_secs,
                );
                let sentinel_key = sentinel.key();
                let sentinel_token = RegistrationCancelToken::new();
                let mut startup_guard = PromotedGatewayGuard {
                    abort: None,
                    listener_aborts: Vec::new(),
                    registry: self.registry.clone(),
                    sentinel_key: Some(sentinel_key.clone()),
                    registration_token: Some(sentinel_token.clone()),
                };
                let _ = self
                    .registry
                    .register_cancellable_async(sentinel, sentinel_token)
                    .await;

                let remote_listener = self.bind_remote_gateway_listener().await;

                match start_gateway_tasks(
                    listener,
                    remote_listener,
                    self.registry.clone(),
                    stale_timeout,
                    backend_timeout,
                    async_dispatch_timeout,
                    wait_terminal_timeout,
                    route_ttl,
                    max_routes_per_session,
                    format!("{} ({gateway_name})", self.config.server_name),
                    own_version.clone(),
                    sentinel_key.clone(),
                    self.config.host.clone(),
                    self.config.gateway_port,
                    self.config.allow_unknown_tools,
                    #[cfg(feature = "mdns")]
                    self.config.discover_mdns,
                    self.config.relay_sources.clone(),
                    self.config.policy.clone(),
                    own_adapter_version.clone(),
                    own_adapter_dcc.clone(),
                    self.config.middleware_chain.clone(),
                    #[cfg(feature = "admin")]
                    self.config.admin_enabled,
                    #[cfg(feature = "admin")]
                    self.config.admin_path.clone(),
                    #[cfg(feature = "admin")]
                    self.config.admin_persist.clone(),
                    self.config.health_check_interval_secs,
                    self.config.health_check_failures,
                    self.config.auth.clone(),
                    self.config.update_manifest_url.clone(),
                    self.config.gateway_persist,
                    self.config.gateway_idle_timeout_secs,
                    self.config.semantic_search_enabled,
                    startup_ready.clone(),
                )
                .await
                {
                    Ok(tasks) => {
                        startup_guard.disarm();
                        tracing::info!(version = %own_version, "Won gateway election");
                        Ok(ElectionOutcome {
                            is_gateway: true,
                            gateway_abort: Some(tasks.abort),
                            challenger_abort: None,
                            gateway_supervisor: Some(tasks.supervisor),
                            listener_aborts: tasks.listener_aborts,
                            gateway_thread: None,
                            // Issue #718: winners must also deregister the
                            // `__gateway__` sentinel on clean shutdown.
                            sentinel_key: Some(sentinel_key),
                        })
                    }
                    // Issue #303: bind() succeeded but the accept-loop never
                    // came up (or the self-probe timed out). Fall back to
                    // plain-instance mode instead of failing the whole
                    // server start — the instance listener is unaffected.
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            version = %own_version,
                            "Gateway tasks failed to become healthy — falling back to plain-instance mode"
                        );
                        // Issue #718: the sentinel was written before
                        // `start_gateway_tasks` failed. Keep `startup_guard`
                        // armed across `deregister_async` so cancelling here
                        // still cleans up the sentinel.
                        let _ = self.registry.deregister_async(sentinel_key.clone()).await;
                        startup_guard.disarm();
                        Ok(ElectionOutcome {
                            is_gateway: false,
                            gateway_abort: None,
                            challenger_abort: None,
                            gateway_supervisor: None,
                            listener_aborts: Vec::new(),
                            gateway_thread: None,
                            sentinel_key: None,
                        })
                    }
                }
            }

            // ── Port is taken — liveness-aware challenger logic ───────────
            None => {
                // Read the sentinel so logs and optional cooperative-yield
                // requests can identify the resident gateway profile.
                let resident = {
                    self.registry
                        .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .next()
                };

                let gw_version = resident
                    .as_ref()
                    .and_then(|e| e.version.clone())
                    .unwrap_or_default();
                let gw_adapter_version = resident.as_ref().and_then(|e| e.adapter_version.clone());
                let gw_adapter_dcc = resident.as_ref().and_then(|e| e.adapter_dcc.clone());

                // Three cases reach this branch (decided by application
                // readiness, not sentinel presence alone):
                //   A. /v1/readyz (or legacy /health) passes -> plain instance
                //   B. readiness fails with a resident sentinel -> challenger
                //   C. readiness fails with no sentinel         -> challenger
                //      (TIME_WAIT / race: bind failed, nothing
                //      listening yet, registry row may be gone)
                //
                // Standalone ``dcc-mcp-server gateway`` daemons often hold the
                // port without a ``__gateway__`` row in this process's
                // FileRegistry (separate registry dir or daemon-only deploy).
                // Case A covers that attach/coexist path: probe application
                // readiness before
                // assuming (C). Without the probe, adapters entered challenger
                // mode, published a competing sentinel, and shut down (PIP-2509).
                //
                // (C) remains the post-crash recovery case: the previous
                // gateway died, ``prune_dead_entries`` cleared the stale
                // sentinel, the kernel still keeps the port in TIME_WAIT, and
                // /health fails because nothing is listening. The challenger
                // loop polls up to ``challenger_timeout_secs`` and wins the
                // bind the moment TIME_WAIT releases (#893 follow-up).
                let resident_health = probe_resident_gateway_health(
                    &self.config.host,
                    self.config.gateway_port,
                    Duration::from_secs(self.config.challenger_poll_interval_secs.clamp(1, 5)),
                )
                .await;

                let challenger_reason = challenger_reason(resident_health);

                if let Some(challenger_reason) = challenger_reason {
                    tracing::info!(
                        own = %own_version,
                        own_adapter_version = ?own_adapter_version,
                        own_adapter_dcc = ?own_adapter_dcc,
                        gateway = %gw_version,
                        gateway_adapter_version = ?gw_adapter_version,
                        gateway_adapter_dcc = ?gw_adapter_dcc,
                        resident_health = ?resident_health,
                        "{}",
                        challenger_reason,
                    );
                    let challenger_abort = self.spawn_challenger_loop(
                        &own_version,
                        &gw_version,
                        startup_ready.clone(),
                    );
                    // Return as non-gateway for now; challenger loop will promote us later.
                    Ok(ElectionOutcome {
                        is_gateway: false,
                        gateway_abort: None,
                        challenger_abort: Some(challenger_abort),
                        gateway_supervisor: None,
                        listener_aborts: Vec::new(),
                        gateway_thread: None,
                        sentinel_key: None,
                    })
                } else {
                    tracing::info!(
                        port = self.config.gateway_port,
                        gateway_version = %gw_version,
                        gateway_adapter_version = ?gw_adapter_version,
                        gateway_adapter_dcc = ?gw_adapter_dcc,
                        own_version = %own_version,
                        own_adapter_version = ?own_adapter_version,
                        own_adapter_dcc = ?own_adapter_dcc,
                        resident_health = ?resident_health,
                        "Gateway port held by healthy resident — running as plain DCC instance"
                    );
                    Ok(ElectionOutcome {
                        is_gateway: false,
                        gateway_abort: None,
                        challenger_abort: None,
                        gateway_supervisor: None,
                        listener_aborts: Vec::new(),
                        gateway_thread: None,
                        sentinel_key: None,
                    })
                }
            }
        }
    }

    /// Spawn the background challenger loop.
    ///
    /// 1. Sends a cooperative [`POST /gateway/yield`] to ask the old gateway
    ///    nicely (works if it runs `≥ 0.12.29`; ignored otherwise).
    /// 2. Polls the port every 10 s until it becomes free or the timeout fires.
    /// 3. When the port frees up, calls [`start_gateway_tasks`] to fully take over.
    fn spawn_challenger_loop(
        &self,
        own_version: &str,
        gw_version: &str,
        startup_ready: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> AbortHandle {
        let host = self.config.host.clone();
        let port = self.config.gateway_port;
        let own_ver = own_version.to_owned();
        let gw_ver = gw_version.to_owned();
        let registry = self.registry.clone();
        let stale_timeout = Duration::from_secs(self.config.stale_timeout_secs);
        let backend_timeout = Duration::from_millis(self.config.backend_timeout_ms);
        let async_dispatch_timeout = Duration::from_millis(self.config.async_dispatch_timeout_ms);
        let wait_terminal_timeout = Duration::from_millis(self.config.wait_terminal_timeout_ms);
        let route_ttl = Duration::from_secs(self.config.route_ttl_secs);
        let max_routes_per_session = self.config.max_routes_per_session as usize;
        let server_name = self.config.server_name.clone();
        let gateway_name = self.effective_gateway_name();
        let timeout_secs = self.config.challenger_timeout_secs;
        let poll_interval_secs = self.config.challenger_poll_interval_secs.max(1);
        let allow_unknown_tools = self.config.allow_unknown_tools;
        let policy = self.config.policy.clone();
        let remote_host = self.config.remote_host.clone();
        let remote_gateway_port = self.config.remote_gateway_port;
        let adapter_version = self.config.adapter_version.clone();
        let adapter_dcc = self.config.adapter_dcc.clone();
        let middleware_chain = self.config.middleware_chain.clone();
        #[cfg(feature = "mdns")]
        let discover_mdns = self.config.discover_mdns;
        let relay_sources = self.config.relay_sources.clone();
        #[cfg(feature = "admin")]
        let admin_enabled = self.config.admin_enabled;
        #[cfg(feature = "admin")]
        let admin_path = self.config.admin_path.clone();
        #[cfg(feature = "admin")]
        let admin_persist = self.config.admin_persist.clone();
        let health_check_interval_secs = self.config.health_check_interval_secs;
        let health_check_failures = self.config.health_check_failures;
        let auth = self.config.auth.clone();
        let update_manifest_url = self.config.update_manifest_url.clone();
        let gateway_persist = self.config.gateway_persist;
        let gateway_idle_timeout_secs = self.config.gateway_idle_timeout_secs;
        let semantic_search_enabled = self.config.semantic_search_enabled;
        let registry_dir = self.registry.registry_dir().to_path_buf();
        let pidfile = self.config.pidfile.clone();
        let mut startup_ready_challenger = startup_ready;

        let handle = tokio::spawn(async move {
            // Do not publish a challenger sentinel, request cooperative yield,
            // or otherwise mutate the registry until the owning `start()` has
            // completed its durable registration readback/repair.
            if let Some(mut ready) = startup_ready_challenger.take() {
                while !*ready.borrow() {
                    if ready.changed().await.is_err() {
                        return;
                    }
                }
                startup_ready_challenger = Some(ready);
            }

            // Publish a short-lived challenger sentinel before asking the
            // resident gateway to yield. This gives newer gateways a second
            // takeover path: the cooperative HTTP yield is the fast path,
            // while the resident gateway's existing newer-sentinel sweep is
            // the fallback if the HTTP request is delayed or dropped under
            // heavy scheduler load.
            let mut challenge_sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, &host, port);
            challenge_sentinel.version = Some(own_ver.clone());
            challenge_sentinel.adapter_version = adapter_version.clone();
            challenge_sentinel.adapter_dcc = adapter_dcc.clone();
            stamp_gateway_sentinel(
                &mut challenge_sentinel,
                &gateway_name,
                "challenger",
                gateway_persist,
                gateway_idle_timeout_secs,
            );
            let challenge_sentinel_key = challenge_sentinel.key();
            let challenge_token = RegistrationCancelToken::new();
            let mut challenge_guard = PromotedGatewayGuard {
                abort: None,
                listener_aborts: Vec::new(),
                registry: registry.clone(),
                sentinel_key: Some(challenge_sentinel_key),
                registration_token: Some(challenge_token.clone()),
            };
            let _ = registry
                .register_cancellable_async(challenge_sentinel, challenge_token)
                .await;

            // ── Cooperative yield request ─────────────────────────────────
            // If the old gateway also speaks our protocol it will shut down
            // gracefully; if not (e.g. v0.12.6) this is a no-op 404 — fine.
            let yield_url = format!("http://{}:{}/gateway/yield", host, port);
            let yield_timeout = Duration::from_secs(poll_interval_secs.clamp(1, 5));
            let yield_client = reqwest::Client::builder()
                .connect_timeout(yield_timeout)
                .timeout(yield_timeout)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            request_cooperative_yield(&yield_client, &yield_url, &own_ver, &gw_ver).await;

            // ── Retry loop ────────────────────────────────────────────────
            let max_retries = (timeout_secs / poll_interval_secs).max(1);
            let mut failed_bind_attempts: u32 = 0;
            for attempt in 1..=max_retries {
                tokio::time::sleep(Duration::from_secs(poll_interval_secs)).await;

                if let Some(listener) = try_bind_port_opt(&host, port).await {
                    tracing::info!(
                        attempt = attempt,
                        version = %own_ver,
                        "Challenger: won gateway port — starting gateway tasks"
                    );

                    // Sweep leftover ``__gateway__`` sentinels before
                    // writing ours. The old gateway's Drop should have
                    // deregistered its sentinel on clean shutdown, but
                    // unclean exits (crash, SIGKILL, Task Manager kill)
                    // leave a row whose owning PID is alive again on a
                    // subsequent process start with a recycled PID, or
                    // simply outlives the bind contest because the
                    // peer-side ``prune_dead_entries`` won't drop a row
                    // whose PID is alive. The challenger path used to
                    // ``register`` next to those rows, leaving N stale
                    // sentinels per port. RFC #998 follow-up.
                    {
                        let existing = registry
                            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
                            .await
                            .unwrap_or_default();
                        for entry in &existing {
                            let _ = registry.deregister_async(entry.key()).await;
                        }
                        if !existing.is_empty() {
                            tracing::info!(
                                cleared = existing.len(),
                                "Challenger: cleared stale __gateway__ sentinels before writing our own"
                            );
                        }
                    }
                    challenge_guard.disarm();

                    // Update sentinel with our version + adapter info so
                    // peers see the same election profile we used to win.
                    let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, &host, port);
                    sentinel.version = Some(own_ver.clone());
                    sentinel.adapter_version = adapter_version.clone();
                    sentinel.adapter_dcc = adapter_dcc.clone();
                    stamp_gateway_sentinel(
                        &mut sentinel,
                        &gateway_name,
                        "active",
                        gateway_persist,
                        gateway_idle_timeout_secs,
                    );
                    let sentinel_key = sentinel.key();
                    let sentinel_token = RegistrationCancelToken::new();
                    let mut promoted_guard = PromotedGatewayGuard {
                        abort: None,
                        listener_aborts: Vec::new(),
                        registry: registry.clone(),
                        sentinel_key: Some(sentinel_key.clone()),
                        registration_token: Some(sentinel_token.clone()),
                    };
                    let _ = registry
                        .register_cancellable_async(sentinel, sentinel_token)
                        .await;

                    let remote_listener =
                        bind_remote_gateway_listener(remote_host.clone(), remote_gateway_port)
                            .await;

                    match start_gateway_tasks(
                        listener,
                        remote_listener,
                        registry.clone(),
                        stale_timeout,
                        backend_timeout,
                        async_dispatch_timeout,
                        wait_terminal_timeout,
                        route_ttl,
                        max_routes_per_session,
                        format!("{server_name} ({gateway_name})"),
                        own_ver.clone(),
                        sentinel_key.clone(),
                        host.clone(),
                        port,
                        allow_unknown_tools,
                        #[cfg(feature = "mdns")]
                        discover_mdns,
                        relay_sources.clone(),
                        policy.clone(),
                        adapter_version.clone(),
                        adapter_dcc.clone(),
                        middleware_chain.clone(),
                        #[cfg(feature = "admin")]
                        admin_enabled,
                        #[cfg(feature = "admin")]
                        admin_path.clone(),
                        #[cfg(feature = "admin")]
                        admin_persist.clone(),
                        health_check_interval_secs,
                        health_check_failures,
                        auth.clone(),
                        update_manifest_url.clone(),
                        gateway_persist,
                        gateway_idle_timeout_secs,
                        semantic_search_enabled,
                        startup_ready_challenger,
                    )
                    .await
                    {
                        Ok(tasks) => {
                            tracing::info!(
                                version = %own_ver,
                                "Challenger: promoted to gateway"
                            );
                            promoted_guard.abort = Some(tasks.abort);
                            promoted_guard.listener_aborts = tasks.listener_aborts;
                            let _ = tasks.supervisor.await;
                        }
                        Err(e) => {
                            tracing::error!("Challenger: failed to start gateway tasks: {e}");
                            let _ = registry.deregister_async(sentinel_key.clone()).await;
                            promoted_guard.disarm();
                        }
                    }
                    return;
                }

                tracing::debug!("Challenger: port still taken (attempt {attempt}/{max_retries})");

                // A live-but-service-dead holder accepts every TCP connection
                // but never answers, so it will never release the port on its
                // own and the bind-poll below can never promote (issue #2405).
                // After a bounded number of failed attempts, reap the holder
                // — but only when it is provably a gateway this deployment
                // started, so an unrelated process on the port is never
                // terminated.
                failed_bind_attempts += 1;
                if failed_bind_attempts >= RECOVERY_BIND_ATTEMPTS
                    && probe_resident_gateway_health(
                        &host,
                        port,
                        Duration::from_secs(poll_interval_secs.clamp(1, 5)),
                    )
                    .await
                        == ResidentGatewayHealth::Unhealthy
                {
                    if let Some(pid) =
                        service_dead_port_holder_pid(port, &registry_dir, pidfile.as_deref())
                    {
                        if reap_service_dead_port_holder(
                            &host,
                            port,
                            pid,
                            Duration::from_secs(poll_interval_secs.clamp(1, 5)),
                        )
                        .await
                        {
                            // The next attempt binds the freed port and takes
                            // over through the normal promotion path.
                            //
                            // Deliberately skips `request_cooperative_yield`
                            // below: the resident gateway was just terminated,
                            // so asking it to step down is pointless, and the
                            // port must be re-checked while it is still free.
                            continue;
                        }
                    } else {
                        tracing::warn!(
                            attempt = attempt,
                            port = port,
                            "Challenger: resident gateway is service-dead but its holder PID could not be attributed to this deployment — waiting for the port instead of terminating it"
                        );
                    }
                    // Reaping is a one-shot escalation per challenger run: do
                    // not retry the kill on every remaining attempt. The
                    // counter is intentionally left alone when the holder
                    // probes healthy — a healthy resident answers in
                    // milliseconds, so re-probing it every attempt is cheap
                    // and is what lets the next round catch it the moment it
                    // goes service-dead.
                    failed_bind_attempts = 0;
                }

                request_cooperative_yield(&yield_client, &yield_url, &own_ver, &gw_ver).await;
            }

            tracing::warn!(
                own = %own_ver,
                gateway = %gw_ver,
                "Challenger: gave up after {max_retries} retries — staying as plain instance"
            );
        });

        handle.abort_handle()
    }

    async fn bind_remote_gateway_listener(&self) -> Option<tokio::net::TcpListener> {
        bind_remote_gateway_listener(
            self.config.remote_host.clone(),
            self.config.remote_gateway_port,
        )
        .await
    }

    fn effective_gateway_name(&self) -> String {
        self.config
            .gateway_name
            .as_ref()
            .filter(|name| !name.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| {
                let dcc = self.config.adapter_dcc.as_deref().unwrap_or("standalone");
                format!("{dcc}-gateway-pid{}", std::process::id())
            })
    }
}

fn stamp_gateway_sentinel(
    entry: &mut ServiceEntry,
    gateway_name: &str,
    role: &str,
    gateway_persist: bool,
    gateway_idle_timeout_secs: u64,
) {
    entry.display_name = Some(gateway_name.to_string());
    entry
        .metadata
        .insert("dcc_mcp_role".to_string(), "gateway-sentinel".to_string());
    entry
        .metadata
        .insert("gateway_name".to_string(), gateway_name.to_string());
    entry
        .metadata
        .insert("gateway_role".to_string(), role.to_string());
    entry.metadata.insert(
        "gateway_process_pid".to_string(),
        std::process::id().to_string(),
    );
    entry.metadata.insert(
        "gateway_health_url".to_string(),
        format!("http://{}:{}/health", entry.host, entry.port),
    );
    entry.metadata.insert(
        "gateway_mcp_url".to_string(),
        format!("http://{}:{}/mcp", entry.host, entry.port),
    );
    entry.metadata.insert(
        "gateway_process_exe".to_string(),
        std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "<unknown>".to_string()),
    );
    entry.metadata.insert(
        "gateway_started_at_unix".to_string(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string(),
    );
    entry
        .metadata
        .insert("gateway_persist".to_string(), gateway_persist.to_string());
    entry.metadata.insert(
        "gateway_idle_timeout_secs".to_string(),
        gateway_idle_timeout_secs.to_string(),
    );
}

fn challenger_reason(resident_health: ResidentGatewayHealth) -> Option<&'static str> {
    match resident_health {
        ResidentGatewayHealth::Unhealthy => {
            Some("Resident gateway failed application readiness probe — entering challenger mode")
        }
        ResidentGatewayHealth::Healthy => None,
    }
}

pub(crate) async fn probe_resident_gateway_health(
    host: &str,
    port: u16,
    timeout: Duration,
) -> ResidentGatewayHealth {
    let readiness_url = format!("http://{host}:{port}/v1/readyz");
    let client = reqwest::Client::builder()
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    match client.get(&readiness_url).send().await {
        Ok(resp) if resp.status() == reqwest::StatusCode::OK => {
            let status = resp.status();
            match resp.bytes().await {
                Ok(body) if readyz_body_is_healthy(&body) => ResidentGatewayHealth::Healthy,
                Ok(_) => {
                    tracing::warn!(status = %status, url = %readiness_url, "Resident gateway readiness body is not ready");
                    ResidentGatewayHealth::Unhealthy
                }
                Err(err) => {
                    tracing::warn!(error = %err, url = %readiness_url, "Resident gateway readiness body read failed");
                    ResidentGatewayHealth::Unhealthy
                }
            }
        }
        Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {
            // Pre-readiness gateways only expose /health.
            let health_url = format!("http://{host}:{port}/health");
            match client.get(&health_url).send().await {
                // Keep the legacy fallback as strict as the application
                // readiness probe: only an explicit 200 response proves the
                // resident gateway is ready.  Other 2xx responses (for
                // example 204/206) may be emitted by a proxy or an unrelated
                // listener and must not suppress challenger recovery.
                Ok(resp) if resp.status() == reqwest::StatusCode::OK => {
                    ResidentGatewayHealth::Healthy
                }
                Ok(resp) => {
                    tracing::warn!(status = %resp.status(), url = %health_url, "Resident gateway readiness probe failed");
                    ResidentGatewayHealth::Unhealthy
                }
                Err(err) => {
                    tracing::warn!(error = %err, url = %health_url, "Resident gateway readiness probe failed");
                    ResidentGatewayHealth::Unhealthy
                }
            }
        }
        Ok(resp) => {
            tracing::warn!(status = %resp.status(), url = %readiness_url, "Resident gateway readiness probe failed");
            ResidentGatewayHealth::Unhealthy
        }
        Err(err) => {
            tracing::warn!(error = %err, url = %readiness_url, "Resident gateway readiness probe failed");
            ResidentGatewayHealth::Unhealthy
        }
    }
}

fn readyz_body_is_healthy(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|payload| payload.get("ok").and_then(serde_json::Value::as_bool))
        == Some(true)
}

pub(crate) struct PromotedGatewayGuard {
    pub(crate) abort: Option<AbortHandle>,
    /// AbortHandle per HTTP listener. Aborted *before* the supervisor: the
    /// supervisor aborts these too when it gets to run, but this guard's
    /// `Drop` often drops the supervisor future first, and a dropped
    /// `JoinHandle` detaches its task instead of cancelling it — which would
    /// leave the axum listener serving on the gateway port after shutdown.
    pub(crate) listener_aborts: Vec<AbortHandle>,
    pub(crate) registry: Arc<FileRegistry>,
    pub(crate) sentinel_key: Option<ServiceKey>,
    pub(crate) registration_token: Option<Arc<RegistrationCancelToken>>,
}

impl PromotedGatewayGuard {
    pub(crate) fn disarm(&mut self) {
        self.sentinel_key = None;
        self.registration_token = None;
    }
}

impl Drop for PromotedGatewayGuard {
    fn drop(&mut self) {
        for abort in &self.listener_aborts {
            abort.abort();
        }
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        let should_deregister = self
            .registration_token
            .take()
            .is_none_or(|token| token.cancel());
        if should_deregister {
            if let Some(key) = self.sentinel_key.take() {
                let _ = self.registry.deregister(&key);
            }
        } else {
            self.sentinel_key = None;
        }
    }
}

async fn bind_remote_gateway_listener(
    remote_host: Option<String>,
    remote_gateway_port: u16,
) -> Option<tokio::net::TcpListener> {
    if remote_gateway_port == 0 {
        return None;
    }
    let host = remote_host.unwrap_or_else(|| "127.0.0.1".to_string());
    match try_bind_port_opt(&host, remote_gateway_port).await {
        Some(listener) => {
            tracing::info!(
                host = %host,
                port = remote_gateway_port,
                "Gateway remote listener enabled"
            );
            Some(listener)
        }
        None => {
            tracing::warn!(
                host = %host,
                port = remote_gateway_port,
                "Gateway remote listener unavailable; continuing with local gateway only"
            );
            None
        }
    }
}

struct CooperativeYieldFallbackDetail {
    error_kind: Option<String>,
    message: String,
    optional_capability_miss: bool,
}

async fn request_cooperative_yield(
    client: &reqwest::Client,
    yield_url: &str,
    own_ver: &str,
    gw_ver: &str,
) {
    if !should_probe_cooperative_yield(own_ver, gw_ver) {
        tracing::debug!(
            own = %own_ver,
            gateway = %gw_ver,
            fallback = "polling",
            "Skipping cooperative yield probe because challenger is not newer than the current gateway"
        );
        return;
    }

    let body = serde_json::json!({ "challenger_version": own_ver }).to_string();
    match client
        .post(yield_url)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            tracing::info!(
                gateway = %gw_ver,
                "Cooperative yield accepted — waiting for port to free up"
            );
        }
        Ok(resp) => {
            let status = resp.status();
            let body_text = resp.text().await.unwrap_or_default();
            let detail = cooperative_yield_fallback_detail(status, &body_text);
            if detail.optional_capability_miss {
                tracing::debug!(
                    status = %status,
                    gateway = %gw_ver,
                    error_kind = detail.error_kind.as_deref().unwrap_or("unknown"),
                    fallback = "polling",
                    "Cooperative yield optional capability unavailable ({}) — polling for port",
                    detail.message
                );
            } else {
                tracing::info!(
                    status = %status,
                    gateway = %gw_ver,
                    error_kind = detail.error_kind.as_deref().unwrap_or("unknown"),
                    fallback = "polling",
                    "Cooperative yield unavailable or refused ({}) — polling for port",
                    detail.message
                );
            }
        }
        Err(err) => {
            tracing::debug!(
                gateway = %gw_ver,
                error = %err,
                fallback = "polling",
                "Cooperative yield request failed — polling for port"
            );
        }
    }
}

fn should_probe_cooperative_yield(own_ver: &str, gw_ver: &str) -> bool {
    gw_ver.trim().is_empty() || is_newer_version(own_ver, gw_ver)
}

fn cooperative_yield_fallback_detail(
    status: reqwest::StatusCode,
    body: &str,
) -> CooperativeYieldFallbackDetail {
    let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
    let error_kind = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/kind"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let optional_capability_miss = matches!(
        error_kind.as_deref(),
        Some("optional-capability-unsupported")
    ) || matches!(
        status,
        reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED
    );
    let message = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/message"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            parsed
                .as_ref()
                .and_then(|value| value.get("error"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| match status {
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED => {
                "gateway does not expose /gateway/yield; this is a non-fatal optional capability miss".to_string()
            }
            _ => {
                "gateway returned a non-success response to the optional yield probe".to_string()
            }
        });

    CooperativeYieldFallbackDetail {
        error_kind,
        message,
        optional_capability_miss,
    }
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
