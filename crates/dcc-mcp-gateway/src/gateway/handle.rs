use super::*;

/// Returned by [`GatewayRunner::start`]. Dropping this handle aborts the
/// heartbeat and stale-cleanup background tasks.
///
/// # Task retention (issue #303 fix)
///
/// In earlier versions only the `AbortHandle` for the gateway's combined
/// supervisor task was stored here, and the supervisor's `JoinHandle` was
/// dropped at the end of `start_gateway_tasks`. Dropping a `JoinHandle`
/// *detaches* the task — in theory that is fine, but under PyO3-embedded
/// hosts on Windows the detached gateway accept loop can be starved of
/// scheduling time by the parent runtime (cf. issue #303, Run A symptom:
/// `bind()` succeeded, clients see `TIMEOUT`). Keeping the `JoinHandle`
/// alive here pins the task to its original runtime via
/// [`Runtime::enter`]-style ownership so it cannot be silently reclaimed,
/// giving downstream callers a handle they can actually `await`.
///
/// For the `ServerSpawnMode::Dedicated` path the listener runs on an OS
/// thread with its own `current_thread` runtime; [`Self::gateway_thread`]
/// holds its join handle so the Drop impl can block briefly for cleanup.
///
/// # Graceful deregistration (issue #718)
///
/// Prior to #718 this handle's `Drop` only aborted background tasks and
/// left the `FileRegistry` rows stamped with a fresh `last_heartbeat`.
/// Peers reading `services.json` kept seeing the now-dead instance as
/// "available" until `stale_timeout_secs` (default 30 s) elapsed. We
/// now carry an `Arc<FileRegistry>` and call
/// `FileRegistry::deregister` for the service key (and, for gateway
/// winners, the `__gateway__` sentinel) in `Drop`, so `services.json`
/// is purged immediately on clean shutdown.
///
/// The deregistration is idempotent — each key is consumed via `take()`
/// so calling Drop more than once is a no-op. `FileRegistry` is already
/// internally synchronized, so no outer async lock is required.
pub struct GatewayHandle {
    /// `true` if this instance won the gateway port at startup.
    pub is_gateway: bool,
    /// The `ServiceKey` this instance was registered under.
    pub service_key: ServiceKey,
    pub(crate) heartbeat_abort: Option<AbortHandle>,
    /// Combined gateway-HTTP + cleanup abort handle (set on the winner path).
    pub(crate) gateway_abort: Option<AbortHandle>,
    /// JoinHandle of the combined supervisor task, kept alive so the task
    /// is not detached (issue #303).
    #[allow(dead_code)]
    pub(crate) gateway_supervisor: Option<tokio::task::JoinHandle<()>>,
    /// AbortHandle per HTTP listener. Aborted *before* the supervisor: a
    /// dropped `JoinHandle` detaches its task instead of cancelling it, so a
    /// listener whose supervisor is dropped without being awaited would keep
    /// serving on the gateway port.
    pub(crate) listener_aborts: Vec<AbortHandle>,
    /// OS thread running the dedicated-mode gateway accept loop.
    /// Only populated when `ServerSpawnMode::Dedicated` is used.
    pub(crate) gateway_thread: Option<std::thread::JoinHandle<()>>,
    /// Background challenger-loop abort handle (set when we entered challenger mode).
    pub(crate) challenger_abort: Option<AbortHandle>,
    /// Shared `FileRegistry` used to deregister the instance (and the
    /// sentinel, when we are the gateway) on Drop. See issue #718.
    pub(crate) registry: Arc<FileRegistry>,
    /// Pending deregistrations. Populated with the instance key (and the
    /// sentinel key for winners); `Drop` drains the vector so a second
    /// call is a no-op. See issue #718.
    pub(crate) pending_deregister: Vec<ServiceKey>,
    /// Prevents a concurrent heartbeat from republishing the instance after
    /// clean shutdown has started.
    pub(crate) registration_active: Arc<std::sync::atomic::AtomicBool>,
}

impl GatewayHandle {
    /// Shared registry handle (for sidecar failover cleanup).
    pub fn registry(&self) -> Arc<FileRegistry> {
        self.registry.clone()
    }

    /// Async shutdown: deregister from the file registry, abort all
    /// background tasks, and wait for the supervisor to join so every
    /// spawned child is cooperatively cancelled before the tokio
    /// [`Runtime`] is dropped.
    ///
    /// Callers embedded via PyO3 **must** call this inside the runtime
    /// before letting the process exit, otherwise aborted-but-not-yet-
    /// cancelled tasks may hold `tokio::sync` primitives that panic or
    /// abort when the runtime tears down (observed as exit code 134 /
    /// SIGABRT in CI).
    ///
    /// After calling this method the `GatewayHandle::Drop` impl is a
    /// cheap no-op — all handles have already been taken.
    pub async fn abort_and_wait(&mut self) {
        self.deregister_all();

        if let Some(h) = self.heartbeat_abort.take() {
            h.abort();
        }
        if let Some(h) = self.gateway_abort.take() {
            h.abort();
        }
        if let Some(h) = self.challenger_abort.take() {
            h.abort();
        }
        // Stop the listeners before touching the supervisor: the supervisor
        // aborts them only when it gets to run, and awaiting it below can
        // drop its future first.
        self.abort_listeners();

        // Await the combined supervisor so all child task handles get
        // a chance to observe cancellation before we detach.
        if let Some(supervisor) = self.gateway_supervisor.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), supervisor).await;
        }

        // Best-effort detach for dedicated-mode threads (same as Drop).
        drop(self.gateway_thread.take());
    }

    /// Abort every HTTP listener the gateway role started.
    ///
    /// The supervisor aborts these too, but only once it runs to its final
    /// line. Both shutdown paths drop or time out the supervisor
    /// `JoinHandle`, and dropping a `JoinHandle` *detaches* the task rather
    /// than cancelling it — so without this the axum listeners would outlive
    /// the handle and keep the gateway port bound.
    pub fn abort_listeners(&mut self) {
        let aborts = std::mem::take(&mut self.listener_aborts);
        for abort in &aborts {
            abort.abort();
        }
    }

    /// Deregister every pending `ServiceKey` from the `FileRegistry` and
    /// clear the queue. Idempotent and cheap — safe to call from both
    /// async shutdown paths and `Drop`.
    ///
    /// Drop is synchronous, so shutdown performs these final idempotent writes
    /// directly. Runtime request and heartbeat paths use the async wrappers
    /// that move file I/O onto Tokio's blocking pool.
    pub fn deregister_all(&mut self) {
        self.registration_active
            .store(false, std::sync::atomic::Ordering::Release);
        if let Some(heartbeat) = self.heartbeat_abort.take() {
            heartbeat.abort();
        }
        if self.pending_deregister.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.pending_deregister);
        for key in keys {
            if let Err(e) = self.registry.deregister(&key) {
                tracing::warn!(
                    error = %e,
                    dcc_type = %key.dcc_type,
                    instance_id = %key.instance_id,
                    "FileRegistry::deregister failed during gateway shutdown"
                );
            }
        }
    }
}

impl Drop for GatewayHandle {
    fn drop(&mut self) {
        // Issue #718: deregister BEFORE aborting the heartbeat so that
        // even if the heartbeat were to race us, the row is already
        // gone. `deregister_all` is idempotent via `take()`.
        self.deregister_all();

        if let Some(h) = self.heartbeat_abort.take() {
            h.abort();
        }
        if let Some(h) = self.gateway_abort.take() {
            h.abort();
        }
        if let Some(h) = self.challenger_abort.take() {
            h.abort();
        }
        // Stop the listeners first: dropping the supervisor JoinHandle below
        // detaches it, and a detached supervisor never reaches its own
        // listener-abort line — the listeners would keep the port open.
        self.abort_listeners();
        // Drop supervisor JoinHandle after aborting — this detaches the
        // underlying task cleanly. The AbortHandle above has already
        // cancelled its work; joining is optional.
        drop(self.gateway_supervisor.take());

        // Dedicated-mode OS thread: we *do not* join here to avoid
        // blocking Drop indefinitely if shutdown is in flight. The thread
        // observes the same yield signal and exits on its own.
        if let Some(h) = self.gateway_thread.take() {
            // Best-effort: detach; the thread is daemon-like and cleans
            // itself up once its yield signal fires.
            drop(h);
        }
    }
}

/// Result of [`GatewayRunner::run_election`].
///
/// Packages the election outcome together with the supervisor join
/// handle and optional OS-thread handle that must be kept alive for
/// the lifetime of the gateway role (issue #303).
///
/// Dropping an unconsumed `ElectionOutcome` (for example if the caller task is
/// cancelled right after `run_election()` resolves) aborts any spawned
/// listeners/supervisors/challengers and deregisters `sentinel_key`. Callers
/// that transfer ownership into a long-lived handle must consume it via
/// [`Self::into_parts`].
#[allow(dead_code)]
pub struct ElectionOutcome {
    pub is_gateway: bool,
    pub gateway_abort: Option<AbortHandle>,
    pub challenger_abort: Option<AbortHandle>,
    pub gateway_supervisor: Option<tokio::task::JoinHandle<()>>,
    /// AbortHandle per HTTP listener. Aborted before the supervisor so the
    /// listeners stop even when the supervisor future is dropped rather than
    /// awaited to completion.
    pub listener_aborts: Vec<AbortHandle>,
    pub gateway_thread: Option<std::thread::JoinHandle<()>>,
    /// `__gateway__` sentinel key registered by the winner path; carried
    /// back to the `GatewayHandle` so `Drop` can deregister it on clean
    /// shutdown (issue #718).
    pub sentinel_key: Option<ServiceKey>,
    /// Shared `FileRegistry` used to deregister `sentinel_key` if this outcome
    /// is dropped before ownership is transferred.
    pub(crate) registry: Option<Arc<FileRegistry>>,
}

/// Owned handles extracted from [`ElectionOutcome::into_parts`], disarming
/// `ElectionOutcome`'s drop cleanup.
pub struct ElectionOutcomeParts {
    pub is_gateway: bool,
    pub gateway_abort: Option<AbortHandle>,
    pub challenger_abort: Option<AbortHandle>,
    pub gateway_supervisor: Option<tokio::task::JoinHandle<()>>,
    pub listener_aborts: Vec<AbortHandle>,
    pub gateway_thread: Option<std::thread::JoinHandle<()>>,
    pub sentinel_key: Option<ServiceKey>,
}

impl ElectionOutcome {
    /// Transfer ownership of all election handles and disarm `Drop` cleanup.
    pub fn into_parts(mut self) -> ElectionOutcomeParts {
        let parts = ElectionOutcomeParts {
            is_gateway: self.is_gateway,
            gateway_abort: self.gateway_abort.take(),
            challenger_abort: self.challenger_abort.take(),
            gateway_supervisor: self.gateway_supervisor.take(),
            listener_aborts: std::mem::take(&mut self.listener_aborts),
            gateway_thread: self.gateway_thread.take(),
            sentinel_key: self.sentinel_key.take(),
        };
        self.registry = None;
        parts
    }
}

impl Drop for ElectionOutcome {
    fn drop(&mut self) {
        for abort in std::mem::take(&mut self.listener_aborts) {
            abort.abort();
        }
        if let Some(abort) = self.gateway_abort.take() {
            abort.abort();
        }
        if let Some(abort) = self.challenger_abort.take() {
            abort.abort();
        }
        drop(self.gateway_supervisor.take());
        drop(self.gateway_thread.take());
        if let (Some(key), Some(registry)) = (self.sentinel_key.take(), self.registry.take()) {
            let _ = registry.deregister(&key);
        }
    }
}
