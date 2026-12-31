//! Gateway election + health-probe failover for per-DCC sidecar processes.
//!
//! In-process DCC adapters use :class:`dcc_mcp_core.gateway_election.DccGatewayElection`
//! (Python) to promote when application readiness on the well-known gateway
//! port fails.  Sidecar mode moves MCP dispatch out-of-process; the sidecar
//! must run the same probe loop in Rust so a surviving peer can take over when
//! the elected gateway crashes or becomes service-dead without restarting Maya.

use dcc_mcp_gateway::{ElectionOutcome, GatewayConfig, GatewayHandle, GatewayRunner};
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{
    SERVER_BINARY_VERSION_METADATA_KEY, ServiceEntry, ServiceKey,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tokio::task::AbortHandle;

use crate::sidecar::SidecarArgs;

const DEFAULT_PROBE_INTERVAL_SECS: u64 = 1;
const DEFAULT_PROBE_FAILURES: u32 = 2;
const DEFAULT_PROBE_TIMEOUT_SECS: u64 = 2;

#[derive(Debug, Clone, Copy)]
struct ProbeSettings {
    interval: Duration,
    failures: u32,
    timeout: Duration,
}

/// Owns the gateway runner, heartbeat, and optional failover probe task.
pub struct SidecarGatewayControl {
    gateway_handle: GatewayHandle,
    probe_abort: Option<AbortHandle>,
    failover: Arc<RwLock<FailoverHandles>>,
    /// Synchronous cleanup state for a *consumed* promotion outcome. When the
    /// failover probe promotes this sidecar, `ElectionOutcome::into_parts`
    /// hands the handles to `FailoverHandles`; unlike an unconsumed outcome,
    /// no `Drop` then owns them. This guard captures a cloned copy of every
    /// handle plus the sentinel key so dropping the control (including on
    /// cancellation or panic before `shutdown`) still aborts the promoted
    /// listener/supervisor/probe and deregisters the `__gateway__` sentinel.
    promotion_guard: Arc<std::sync::Mutex<Option<PromotionCleanup>>>,
}

struct FailoverHandles {
    is_gateway: bool,
    gateway_abort: Option<AbortHandle>,
    challenger_abort: Option<AbortHandle>,
    gateway_supervisor: Option<tokio::task::JoinHandle<()>>,
    listener_aborts: Vec<AbortHandle>,
    gateway_thread: Option<std::thread::JoinHandle<()>>,
    sentinel_key: Option<ServiceKey>,
}

/// Synchronous, idempotent cleanup snapshot of a promoted election. `Drop`
/// runs outside a Tokio runtime, so this uses only `AbortHandle`/`JoinHandle`
/// abort and the synchronous `FileRegistry::deregister` API.
struct PromotionCleanup {
    registry: Arc<FileRegistry>,
    listener_aborts: Vec<AbortHandle>,
    gateway_abort: Option<AbortHandle>,
    challenger_abort: Option<AbortHandle>,
    supervisor: Option<AbortHandle>,
    sentinel_key: Option<ServiceKey>,
}

/// RAII rollback guard for an `ElectionOutcome` that has not yet been
/// transferred into `FailoverHandles` and `promotion_guard`.
///
/// `ElectionOutcome` is a plain data holder without `Drop`, so cancelling or
/// panicking while awaiting `failover.write().await` would otherwise drop the
/// promoted listeners, supervisor, challenger loop, and `__gateway__` sentinel
/// without cleanup.
struct ElectionOutcomeGuard {
    registry: Arc<FileRegistry>,
    outcome: Option<ElectionOutcome>,
}

impl ElectionOutcomeGuard {
    fn new(registry: Arc<FileRegistry>, outcome: ElectionOutcome) -> Self {
        Self {
            registry,
            outcome: Some(outcome),
        }
    }

    fn take(&mut self) -> Option<ElectionOutcome> {
        self.outcome.take()
    }
}

impl Drop for ElectionOutcomeGuard {
    fn drop(&mut self) {
        if let Some(outcome) = self.outcome.take() {
            let parts = outcome.into_parts();
            let mut cleanup = PromotionCleanup {
                registry: self.registry.clone(),
                listener_aborts: parts.listener_aborts,
                gateway_abort: parts.gateway_abort,
                challenger_abort: parts.challenger_abort,
                supervisor: parts.gateway_supervisor.as_ref().map(|h| h.abort_handle()),
                sentinel_key: parts.sentinel_key,
            };
            cleanup.cleanup();
            drop(parts.gateway_thread);
        }
    }
}

impl PromotionCleanup {
    fn cleanup(&mut self) {
        for abort in self.listener_aborts.drain(..) {
            abort.abort();
        }
        if let Some(abort) = self.gateway_abort.take() {
            abort.abort();
        }
        if let Some(abort) = self.challenger_abort.take() {
            abort.abort();
        }
        if let Some(handle) = self.supervisor.take() {
            handle.abort();
        }
        if let Some(key) = self.sentinel_key.take() {
            let _ = self.registry.deregister(&key);
        }
    }
}

impl SidecarGatewayControl {
    /// Stop gateway HTTP, challenger loop, and probe task (best-effort).
    pub async fn shutdown(mut self) {
        if let Some(abort) = self.probe_abort.take() {
            abort.abort();
        }
        // Disarm the synchronous guard first; the async path below performs
        // the same cleanup with a graceful async deregistration.
        if let Some(mut guard) = self
            .promotion_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            guard.cleanup();
        }
        let mut failover = self.failover.write().await;
        let sentinel_key = failover.sentinel_key.take();
        abort_failover_handles(&mut failover);
        drop(failover);
        if let Some(sentinel_key) = sentinel_key {
            let _ = self
                .gateway_handle
                .registry()
                .deregister_async(sentinel_key)
                .await;
        }
        // `GatewayHandle` is dropped when `self` goes out of scope here.
    }
}

impl Drop for SidecarGatewayControl {
    fn drop(&mut self) {
        if let Some(abort) = self.probe_abort.take() {
            abort.abort();
        }
        if let Some(mut guard) = self
            .promotion_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            guard.cleanup();
        }
    }
}

/// Register heartbeat, run initial election, and spawn the probe loop when needed.
pub async fn start_sidecar_gateway(
    args: &SidecarArgs,
    registry: Arc<FileRegistry>,
    entry: ServiceEntry,
) -> anyhow::Result<Option<SidecarGatewayControl>> {
    if args.gateway_port == 0 {
        return Ok(None);
    }

    let gateway_cfg = build_gateway_config(args, &entry);
    let runner =
        GatewayRunner::new(gateway_cfg).map_err(|e| anyhow::anyhow!("GatewayRunner::new: {e}"))?;
    let gateway_handle = runner
        .start(entry, None)
        .await
        .map_err(|e| anyhow::anyhow!("GatewayRunner::start: {e}"))?;

    let failover = Arc::new(RwLock::new(FailoverHandles {
        is_gateway: gateway_handle.is_gateway,
        gateway_abort: None,
        challenger_abort: None,
        gateway_supervisor: None,
        listener_aborts: Vec::new(),
        gateway_thread: None,
        sentinel_key: None,
    }));

    let promotion_guard: Arc<std::sync::Mutex<Option<PromotionCleanup>>> =
        Arc::new(std::sync::Mutex::new(None));
    let probe_abort = if gateway_handle.is_gateway {
        tracing::info!(
            port = args.gateway_port,
            "sidecar won gateway election at startup"
        );
        None
    } else {
        tracing::info!(
            port = args.gateway_port,
            "sidecar registered as plain instance — starting gateway health probe"
        );
        Some(spawn_failover_probe(
            Arc::new(runner),
            registry,
            failover.clone(),
            promotion_guard.clone(),
            args.host.clone(),
            args.gateway_port,
        ))
    };

    Ok(Some(SidecarGatewayControl {
        gateway_handle,
        probe_abort,
        failover,
        promotion_guard,
    }))
}

fn build_gateway_config(args: &SidecarArgs, entry: &ServiceEntry) -> GatewayConfig {
    let gateway_host = args
        .gateway_host
        .clone()
        .unwrap_or_else(|| args.host.clone());

    GatewayConfig {
        host: gateway_host,
        gateway_port: args.gateway_port,
        remote_host: Some(args.gateway_remote_host.clone()),
        remote_gateway_port: args.gateway_remote_port,
        registry_dir: args.registry_dir.clone(),
        server_name: format!("dcc-mcp-gateway-{}", args.dcc),
        gateway_name: Some(resolve_sidecar_gateway_name(args)),
        server_version: entry
            .metadata
            .get(SERVER_BINARY_VERSION_METADATA_KEY)
            .cloned()
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned()),
        adapter_version: args.adapter_version.clone(),
        adapter_dcc: Some(args.dcc.clone()),
        ..GatewayConfig::default()
    }
}

fn resolve_sidecar_gateway_name(args: &SidecarArgs) -> String {
    args.gateway_name
        .as_ref()
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .or_else(|| args.display_name.clone())
        .unwrap_or_else(|| format!("{}-pid{}", args.dcc, args.watch_pid))
}

fn spawn_failover_probe(
    runner: Arc<GatewayRunner>,
    registry: Arc<FileRegistry>,
    failover: Arc<RwLock<FailoverHandles>>,
    promotion_guard: Arc<std::sync::Mutex<Option<PromotionCleanup>>>,
    host: String,
    port: u16,
) -> AbortHandle {
    let settings = ProbeSettings {
        interval: Duration::from_secs(
            std::env::var("DCC_MCP_GATEWAY_PROBE_INTERVAL")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_PROBE_INTERVAL_SECS)
                .max(1),
        ),
        failures: std::env::var("DCC_MCP_GATEWAY_PROBE_FAILURES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_PROBE_FAILURES)
            .max(1),
        timeout: Duration::from_secs(
            std::env::var("DCC_MCP_GATEWAY_PROBE_TIMEOUT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_PROBE_TIMEOUT_SECS)
                .max(1),
        ),
    };
    spawn_failover_probe_with_settings(
        runner,
        registry,
        failover,
        promotion_guard,
        host,
        port,
        settings,
    )
}

fn spawn_failover_probe_with_settings(
    runner: Arc<GatewayRunner>,
    registry: Arc<FileRegistry>,
    failover: Arc<RwLock<FailoverHandles>>,
    promotion_guard: Arc<std::sync::Mutex<Option<PromotionCleanup>>>,
    host: String,
    port: u16,
    settings: ProbeSettings,
) -> AbortHandle {
    let probe_interval = settings.interval;
    let probe_failures = settings.failures;
    let probe_timeout = settings.timeout;

    let handle = tokio::spawn(async move {
        let mut consecutive_failures = 0u32;
        loop {
            tokio::time::sleep(probe_interval).await;

            let is_gateway = failover.read().await.is_gateway;
            if is_gateway {
                consecutive_failures = 0;
                continue;
            }

            if probe_gateway_health(&host, port, probe_timeout).await {
                consecutive_failures = 0;
                continue;
            }

            consecutive_failures += 1;
            if consecutive_failures < probe_failures {
                tracing::debug!(
                    failures = consecutive_failures,
                    threshold = probe_failures,
                    "sidecar gateway probe failed"
                );
                continue;
            }

            tracing::warn!(
                port,
                failures = consecutive_failures,
                "gateway unreachable from sidecar — re-running election"
            );
            consecutive_failures = 0;

            match runner.run_election().await {
                Ok(outcome) => {
                    let mut outcome_guard = ElectionOutcomeGuard::new(registry.clone(), outcome);
                    let mut state = failover.write().await;
                    if let Some(outcome) = outcome_guard.take() {
                        apply_election_outcome(&mut state, outcome);
                        if state.is_gateway {
                            // Arm the synchronous cleanup guard so dropping the
                            // control (e.g. cancelled/panicked before shutdown)
                            // still aborts the promoted listener/supervisor and
                            // deregisters the sentinel.
                            let cleanup = PromotionCleanup {
                                registry: registry.clone(),
                                listener_aborts: state.listener_aborts.clone(),
                                gateway_abort: state.gateway_abort.clone(),
                                challenger_abort: state.challenger_abort.clone(),
                                supervisor: state
                                    .gateway_supervisor
                                    .as_ref()
                                    .map(|h| h.abort_handle()),
                                sentinel_key: state.sentinel_key.clone(),
                            };
                            *promotion_guard.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(cleanup);
                            tracing::info!(
                                port,
                                "sidecar promoted to gateway after probe failover"
                            );
                        }
                    }
                }
                Err(err) => {
                    tracing::error!(error = %err, "sidecar gateway re-election failed");
                }
            }

            // Avoid hammering the registry while a challenger loop is already polling.
            let _ = registry.prune_dead_entries_async().await;
        }
    });
    handle.abort_handle()
}

static PROBE_CLIENT: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

async fn probe_gateway_health(host: &str, port: u16, timeout: Duration) -> bool {
    let readiness_url = format!("http://{host}:{port}/v1/readyz");
    match PROBE_CLIENT
        .get(&readiness_url)
        .timeout(timeout)
        .send()
        .await
    {
        Ok(resp) if resp.status() == reqwest::StatusCode::OK => resp
            .bytes()
            .await
            .is_ok_and(|body| readyz_body_is_healthy(&body)),
        Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {
            // Legacy gateways predating /v1/readyz are accepted only when
            // their explicit /health probe returns HTTP 200.
            let health_url = format!("http://{host}:{port}/health");
            PROBE_CLIENT
                .get(health_url)
                .timeout(timeout)
                .send()
                .await
                .is_ok_and(|response| response.status() == reqwest::StatusCode::OK)
        }
        Ok(_) | Err(_) => false,
    }
}

fn readyz_body_is_healthy(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|payload| payload.get("ok").and_then(serde_json::Value::as_bool))
        == Some(true)
}

fn apply_election_outcome(state: &mut FailoverHandles, outcome: ElectionOutcome) {
    abort_failover_handles(state);
    let parts = outcome.into_parts();
    state.is_gateway = parts.is_gateway;
    state.gateway_abort = parts.gateway_abort;
    state.challenger_abort = parts.challenger_abort;
    state.gateway_supervisor = parts.gateway_supervisor;
    state.listener_aborts = parts.listener_aborts;
    state.gateway_thread = parts.gateway_thread;
    state.sentinel_key = parts.sentinel_key;
}

fn abort_failover_handles(state: &mut FailoverHandles) {
    for abort in std::mem::take(&mut state.listener_aborts) {
        abort.abort();
    }
    if let Some(abort) = state.gateway_abort.take() {
        abort.abort();
    }
    if let Some(abort) = state.challenger_abort.take() {
        abort.abort();
    }
    if let Some(handle) = state.gateway_supervisor.take() {
        handle.abort();
    }
    if let Some(handle) = state.gateway_thread.take() {
        drop(handle);
    }
    state.sentinel_key = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::serve::ListenerExt;
    use dcc_mcp_transport::discovery::types::GATEWAY_SENTINEL_DCC_TYPE;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn spawn_gateway_fixture(
        listener: tokio::net::TcpListener,
        app: Router,
        reset_on_close: bool,
    ) -> (
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        // Model a crash/RST, not FIN/graceful TCP recovery. A server-first FIN
        // leaves Linux TIME_WAIT behind and legitimately blocks the production
        // election's exclusive bind, regardless of the test's wait budget.
        let listener = listener.tap_io(move |stream| {
            socket2::SockRef::from(&*stream)
                .set_linger(reset_on_close.then_some(Duration::ZERO))
                .unwrap();
        });
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.await;
                })
                .await
                .unwrap();
        });
        // Axum drains its spawned connection tasks before returning. Aborting
        // only the listener task neither joins those tasks nor guarantees RST.
        (stop_tx, server)
    }

    #[tokio::test]
    async fn crash_fixture_releases_exclusive_port_with_keepalive_and_inflight_request() {
        bind_after_fixture_shutdown(true).await.unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn fin_fixture_retains_exclusive_port_with_keepalive_and_inflight_request() {
        // Negative control: removing RST from the otherwise identical fixture
        // must reproduce the kernel-owned port that caused the CI timeout.
        let error = bind_after_fixture_shutdown(false).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    }

    async fn bind_after_fixture_shutdown(reset_on_close: bool) -> std::io::Result<()> {
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let entered_tx = Arc::new(tokio::sync::Mutex::new(Some(entered_tx)));
        let release_rx = Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
        let app = Router::new()
            .route("/idle", get(|| async { "ready" }))
            .route(
                "/inflight",
                get(move || {
                    let entered_tx = entered_tx.clone();
                    let release_rx = release_rx.clone();
                    async move {
                        entered_tx.lock().await.take().unwrap().send(()).unwrap();
                        release_rx.lock().await.take().unwrap().await.unwrap();
                        "finished"
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, server) = spawn_gateway_fixture(listener, app, reset_on_close);

        let mut idle = tokio::net::TcpStream::connect(addr).await.unwrap();
        idle.write_all(b"GET /idle HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        while !response.ends_with(b"ready") {
            let mut buffer = [0; 256];
            let count = tokio::time::timeout(Duration::from_secs(2), idle.read(&mut buffer))
                .await
                .expect("fixture must answer the keep-alive request")
                .unwrap();
            assert_ne!(count, 0, "keep-alive response ended early");
            response.extend_from_slice(&buffer[..count]);
        }
        let mut inflight = tokio::net::TcpStream::connect(addr).await.unwrap();
        inflight
            .write_all(b"GET /inflight HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), entered_rx)
            .await
            .expect("fixture must begin the in-flight request")
            .unwrap();
        stop_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("fixture must drain accepted connection tasks")
            .unwrap();

        // Keep both clients alive until after shutdown to force server-first
        // closure. Match gateway/bind.rs rather than a reuse-enabled listener.
        let replacement =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        replacement.set_reuse_address(false).unwrap();
        #[cfg(unix)]
        replacement.set_reuse_port(false).unwrap();
        replacement.bind(&addr.into())?;
        replacement.listen(128)?;
        drop((idle, inflight));
        Ok(())
    }

    async fn probe_with_routes(health_status: StatusCode) -> bool {
        let app = Router::new()
            .route(
                "/v1/readyz",
                get(|| async { (StatusCode::OK, r#"{"ok":false}"#) }),
            )
            .route("/health", get(move || async move { health_status }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let healthy = probe_gateway_health("127.0.0.1", port, Duration::from_secs(1)).await;
        server.abort();
        healthy
    }

    #[tokio::test]
    async fn service_dead_readyz_does_not_trust_healthy_health_alias() {
        assert!(!probe_with_routes(StatusCode::OK).await);
    }

    #[tokio::test]
    async fn readiness_requires_explicit_ok_true() {
        let app = Router::new().route(
            "/v1/readyz",
            get(|| async { (StatusCode::OK, r#"{"ok":true}"#) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        assert!(probe_gateway_health("127.0.0.1", port, Duration::from_secs(1)).await);
        server.abort();
    }

    #[tokio::test]
    async fn legacy_404_fallback_requires_http_200_health() {
        let app = Router::new()
            .route("/v1/readyz", get(|| async { StatusCode::NOT_FOUND }))
            .route("/health", get(|| async { StatusCode::NO_CONTENT }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        assert!(!probe_gateway_health("127.0.0.1", port, Duration::from_secs(1)).await);
        server.abort();
    }

    #[tokio::test]
    async fn legacy_404_fallback_accepts_http_200_health() {
        let app = Router::new()
            .route("/v1/readyz", get(|| async { StatusCode::NOT_FOUND }))
            .route("/health", get(|| async { StatusCode::OK }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        assert!(probe_gateway_health("127.0.0.1", port, Duration::from_secs(1)).await);
        server.abort();
    }

    #[tokio::test]
    async fn hanging_readyz_is_bounded_and_unhealthy() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let holder = tokio::spawn(async move {
            if let Ok((_stream, _peer)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
        let started = std::time::Instant::now();
        assert!(!probe_gateway_health("127.0.0.1", port, Duration::from_secs(1)).await);
        assert!(started.elapsed() < Duration::from_secs(2));
        holder.abort();
    }

    #[tokio::test]
    async fn failover_probe_re_elects_service_dead_gateway_and_converges_registry() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let stale_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = stale_listener.local_addr().unwrap().port();
        let stale_readyz_seen = Arc::new(tokio::sync::Notify::new());
        let handler_notify = stale_readyz_seen.clone();
        let stale_app = Router::new()
            .route(
                "/v1/readyz",
                get(move || {
                    let notify = handler_notify.clone();
                    async move {
                        notify.notify_one();
                        (StatusCode::OK, r#"{"ok":false}"#)
                    }
                }),
            )
            .route("/health", get(|| async { StatusCode::OK }));
        let (stale_stop, stale_server) = spawn_gateway_fixture(stale_listener, stale_app, true);

        let runner = Arc::new(
            GatewayRunner::new(GatewayConfig {
                host: "127.0.0.1".to_string(),
                gateway_port: port,
                registry_dir: Some(dir.path().to_path_buf()),
                server_name: "sidecar-failover-test".to_string(),
                server_version: "2.0.0".to_string(),
                heartbeat_secs: 0,
                ..GatewayConfig::default()
            })
            .unwrap(),
        );
        let failover = Arc::new(RwLock::new(FailoverHandles {
            is_gateway: false,
            gateway_abort: None,
            challenger_abort: None,
            gateway_supervisor: None,
            listener_aborts: Vec::new(),
            gateway_thread: None,
            sentinel_key: None,
        }));

        let probe_abort = spawn_failover_probe_with_settings(
            runner,
            registry.clone(),
            failover.clone(),
            Arc::new(std::sync::Mutex::new(None)),
            "127.0.0.1".to_string(),
            port,
            ProbeSettings {
                interval: Duration::from_millis(10),
                failures: 1,
                timeout: Duration::from_millis(250),
            },
        );

        stale_readyz_seen.notified().await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while failover.read().await.challenger_abort.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("unhealthy readiness must trigger election before the fixture exits");
        stale_stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), stale_server)
            .await
            .expect("stale fixture must drain before election")
            .unwrap();

        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if failover.read().await.is_gateway {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("failover probe should promote after stale gateway exits");

        let state = failover.read().await;
        assert!(state.is_gateway, "role should converge to gateway");
        assert!(
            state.gateway_abort.is_some(),
            "gateway tasks should be owned"
        );
        let sentinel_key = state
            .sentinel_key
            .clone()
            .expect("promotion should publish a gateway sentinel");
        drop(state);
        let sentinels = registry
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert_eq!(
            sentinels.len(),
            1,
            "registry should converge to one gateway"
        );
        assert_eq!(sentinels[0].key(), sentinel_key);
        assert_eq!(sentinels[0].port, port);

        probe_abort.abort();
        let mut state = failover.write().await;
        let sentinel_key = state.sentinel_key.take();
        abort_failover_handles(&mut state);
        drop(state);
        if let Some(key) = sentinel_key {
            registry.deregister_async(key).await.unwrap();
        }
    }

    #[tokio::test]
    async fn cancelling_failover_probe_while_failover_lock_held_cleans_up_election_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

        // Bind a temporary fixture that fails /v1/readyz once (triggering failover
        // election) and notifies us so we can acquire failover.write() AFTER
        // the probe has already passed `failover.read().await`.
        let stale_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = stale_listener.local_addr().unwrap().port();
        let readyz_hit = Arc::new(tokio::sync::Notify::new());
        let hit_for_handler = readyz_hit.clone();
        let stale_app = Router::new()
            .route(
                "/v1/readyz",
                get(move || {
                    let notify = hit_for_handler.clone();
                    async move {
                        notify.notify_one();
                        (StatusCode::OK, r#"{"ok":false}"#)
                    }
                }),
            )
            .route("/health", get(|| async { StatusCode::OK }));
        let (stale_stop, stale_server) = spawn_gateway_fixture(stale_listener, stale_app, true);

        let runner = Arc::new(
            GatewayRunner::new(GatewayConfig {
                host: "127.0.0.1".to_string(),
                gateway_port: port,
                registry_dir: Some(dir.path().to_path_buf()),
                server_name: "sidecar-abort-cleanup-test".to_string(),
                server_version: "2.0.0".to_string(),
                adapter_dcc: Some("houdini".to_string()),
                heartbeat_secs: 0,
                ..GatewayConfig::default()
            })
            .unwrap(),
        );
        let failover = Arc::new(RwLock::new(FailoverHandles {
            is_gateway: false,
            gateway_abort: None,
            challenger_abort: None,
            gateway_supervisor: None,
            listener_aborts: Vec::new(),
            gateway_thread: None,
            sentinel_key: None,
        }));

        let probe_abort = spawn_failover_probe_with_settings(
            runner,
            registry.clone(),
            failover.clone(),
            Arc::new(std::sync::Mutex::new(None)),
            "127.0.0.1".to_string(),
            port,
            ProbeSettings {
                interval: Duration::from_millis(10),
                failures: 1,
                timeout: Duration::from_millis(100),
            },
        );

        // Wait until the probe has passed failover.read() and hit /v1/readyz,
        // then hold failover.write() and shut down the stale fixture so
        // run_election() wins and parks awaiting failover.write() with ElectionOutcome.
        tokio::time::timeout(Duration::from_secs(2), readyz_hit.notified())
            .await
            .expect("probe must hit /v1/readyz");
        let held_write = failover.write().await;
        stale_stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), stale_server)
            .await
            .expect("stale fixture must drain")
            .unwrap();

        // Wait until the election promotes, writes its __gateway__ sentinel,
        // AND the new gateway's /v1/readyz responds 200 OK so `run_election()`
        // has finished self-probing, disarmed `PromotedGatewayGuard`, and
        // parked awaiting `failover.write()`.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let has_sentinel = !registry
                    .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
                    .await
                    .unwrap()
                    .is_empty();
                if has_sentinel
                    && probe_gateway_health("127.0.0.1", port, Duration::from_millis(100)).await
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("probe must run election while failover lock is held");
        // Yield briefly so the probe future advances past `run_election().await`
        // and parks on `failover.write().await`.
        tokio::time::sleep(Duration::from_millis(30)).await;

        // Abort the probe task while it still owns ElectionOutcome awaiting failover.write().
        probe_abort.abort();
        drop(held_write);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let sentinels = registry
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "aborting failover probe must deregister ElectionOutcome sentinel"
        );
        let rebound = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
                    return listener;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("gateway port must be freed after failover probe abort");
        drop(rebound);
    }

    #[tokio::test]
    async fn promotion_cleanup_aborts_handles_and_deregisters_sentinel_synchronously() {
        // Regression: after a successful sidecar promotion the consumed
        // ElectionOutcome no longer has a Drop guard, so cleanup must be
        // owned explicitly. `PromotionCleanup::cleanup` is callable from
        // `SidecarGatewayControl::drop` (no `.await`).
        let dir = tempfile::tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 19881);
        sentinel.version = Some("9.9.9".to_string());
        let sentinel_key = sentinel.key();
        registry.register(sentinel).unwrap();
        assert!(registry.get(&sentinel_key).is_some());

        // A live task whose abort handle should be triggered by cleanup.
        let task = tokio::spawn(async {
            std::future::pending::<()>().await;
        });
        let task_abort = task.abort_handle();

        let mut cleanup = PromotionCleanup {
            registry: registry.clone(),
            listener_aborts: Vec::new(),
            gateway_abort: Some(task_abort),
            challenger_abort: None,
            supervisor: None,
            sentinel_key: Some(sentinel_key.clone()),
        };
        cleanup.cleanup();
        // AbortHandle::abort is asynchronous; poll until the task is finished.
        tokio::time::timeout(Duration::from_secs(2), async {
            while !task.is_finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("cleanup must abort the promoted task");
        assert!(
            registry.get(&sentinel_key).is_none(),
            "cleanup must deregister the promoted __gateway__ sentinel synchronously"
        );
        // Idempotent: a second cleanup is a no-op.
        cleanup.cleanup();
    }
}
