use super::*;
#[cfg(feature = "job-persist-sqlite")]
use crate::job_storage::JobStorage;
use axum::body::Body;
use http::{Method, Request, Response, StatusCode};
use parking_lot::Mutex;
use std::{
    io::{self, Write},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tower::ServiceExt;
use tower_http::classify::{ClassifiedResponse, ClassifyResponse, MakeClassifier};
use tracing_subscriber::fmt::MakeWriter;

#[tokio::test]
async fn request_id_is_echoed_on_http_responses() {
    let router = Router::new()
        .route(
            "/ok",
            axum::routing::get(|| async { StatusCode::NO_CONTENT }),
        )
        .layer(axum::middleware::from_fn(echo_request_id));

    let response = router
        .oneshot(
            Request::builder()
                .uri("/ok")
                .header("X-Request-ID", "req-echo-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response
            .headers()
            .get("X-Request-ID")
            .and_then(|value| value.to_str().ok()),
        Some("req-echo-1")
    );
}

#[tokio::test]
async fn request_id_is_not_invented_when_header_is_absent() {
    let router = Router::new()
        .route(
            "/ok",
            axum::routing::get(|| async { StatusCode::NO_CONTENT }),
        )
        .layer(axum::middleware::from_fn(echo_request_id));

    let response = router
        .oneshot(Request::builder().uri("/ok").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(response.headers().get("X-Request-ID").is_none());
}

#[test]
fn health_payload_surfaces_job_persistence_state() {
    let payload = health_payload(&crate::job::JobManager::new());

    assert_eq!(payload["ok"], true);
    assert_eq!(payload["job_persistence"]["state"], "not_configured");
    assert_eq!(payload["job_persistence"]["consecutive_failures"], 0);
    assert!(payload["job_persistence"]["last_error_kind"].is_null());
}

#[cfg(feature = "job-persist-sqlite")]
#[test]
fn startup_retention_prunes_only_terminal_rows() {
    let path = std::env::temp_dir().join(format!(
        "dcc-mcp-http-retention-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let storage = crate::job_storage::SqliteStorage::open(&path).unwrap();
    let seed = crate::job::JobManager::new();

    let old_terminal = seed.create("scene.completed");
    {
        let mut job = old_terminal.write();
        job.status = crate::job::JobStatus::Completed;
        job.updated_at = chrono::Utc::now() - chrono::Duration::days(30);
    }
    let old_terminal_id = old_terminal.read().id.clone();
    storage.put(&old_terminal.read()).unwrap();

    let old_running = seed.create("scene.running");
    {
        let mut job = old_running.write();
        job.status = crate::job::JobStatus::Running;
        job.updated_at = chrono::Utc::now() - chrono::Duration::days(30);
    }
    let old_running_id = old_running.read().id.clone();
    storage.put(&old_running.read()).unwrap();
    drop(storage);

    let mut config = McpHttpConfig::default();
    config.job.job_storage_path = Some(path.clone());
    config.job.job_retention_hours = Some(24);
    let jobs = build_job_manager(&config).unwrap();
    let storage = jobs.storage().unwrap();
    assert!(storage.get(&old_terminal_id).unwrap().is_none());
    assert!(storage.get(&old_running_id).unwrap().is_some());

    drop(jobs);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_file_name(format!(
        "{}.lock",
        path.file_name().unwrap().to_string_lossy()
    )));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
}

#[cfg(feature = "job-persist-sqlite")]
#[test]
fn readonly_job_storage_fails_closed_at_startup() {
    let path = std::env::temp_dir().join(format!(
        "dcc-mcp-http-readonly-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    // Create a complete database first, then drop its write permission. The
    // file stays readable, so the failure must come from the writability
    // probe rather than from an open error.
    drop(crate::job_storage::SqliteStorage::open(&path).unwrap());
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();

    let mut config = McpHttpConfig::default();
    config.job.job_storage_path = Some(path.clone());
    let error = build_job_manager(&config)
        .expect_err("a read-only job database must fail closed instead of warning per job")
        .to_string();
    assert!(
        error.contains("read-only"),
        "startup error must name the read-only condition, got: {error}"
    );

    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&path, permissions).unwrap();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_file_name(format!(
        "{}.lock",
        path.file_name().unwrap().to_string_lossy()
    )));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
}

struct HttpBlockingStorage {
    entered: mpsc::SyncSender<()>,
    release: std::sync::Mutex<mpsc::Receiver<()>>,
}
impl std::fmt::Debug for HttpBlockingStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpBlockingStorage")
            .finish_non_exhaustive()
    }
}

struct HttpCleanupBlockingStorage {
    entered: mpsc::SyncSender<()>,
    release: std::sync::Mutex<mpsc::Receiver<()>>,
}

impl std::fmt::Debug for HttpCleanupBlockingStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpCleanupBlockingStorage")
            .finish_non_exhaustive()
    }
}

impl crate::JobStorage for HttpCleanupBlockingStorage {
    fn put(&self, _job: &crate::Job) -> Result<(), crate::JobStorageError> {
        Ok(())
    }

    fn get(&self, _job_id: &str) -> Result<Option<crate::Job>, crate::JobStorageError> {
        Ok(None)
    }

    fn list(&self, _filter: crate::JobFilter) -> Result<Vec<crate::Job>, crate::JobStorageError> {
        Ok(Vec::new())
    }

    fn update_status(
        &self,
        _job_id: &str,
        _status: crate::JobStatus,
        _at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), crate::JobStorageError> {
        Ok(())
    }

    fn delete_older_than(
        &self,
        _cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, crate::JobStorageError> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        Ok(1)
    }
}

impl crate::JobStorage for HttpBlockingStorage {
    fn put(&self, _job: &crate::Job) -> Result<(), crate::JobStorageError> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        Ok(())
    }

    fn get(&self, _job_id: &str) -> Result<Option<crate::Job>, crate::JobStorageError> {
        Ok(None)
    }

    fn list(&self, _filter: crate::JobFilter) -> Result<Vec<crate::Job>, crate::JobStorageError> {
        Ok(Vec::new())
    }

    fn update_status(
        &self,
        _job_id: &str,
        _status: crate::JobStatus,
        _at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), crate::JobStorageError> {
        Ok(())
    }

    fn delete_older_than(
        &self,
        _cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, crate::JobStorageError> {
        Ok(0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dedicated_health_remains_responsive_while_job_storage_is_blocked() {
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let jobs = Arc::new(crate::JobManager::with_offloaded_storage(Arc::new(
        HttpBlockingStorage {
            entered: entered_tx,
            release: std::sync::Mutex::new(release_rx),
        },
    )));
    let writer_jobs = jobs.clone();
    let health_jobs = jobs.clone();
    let router = Router::new()
        .route(
            "/jobs",
            routing::post(move || {
                let jobs = writer_jobs.clone();
                async move {
                    jobs.create("scene.inspect");
                    StatusCode::NO_CONTENT
                }
            }),
        )
        .route(
            "/health",
            routing::get(move || {
                let jobs = health_jobs.clone();
                async move { Json(health_payload(&jobs)) }
            }),
        );

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let actual_bind = listener.local_addr().unwrap().to_string();
    let port = listener.local_addr().unwrap().port();
    let mut config = McpHttpConfig::default();
    config.server.spawn_mode = crate::ServerSpawnMode::Dedicated;
    config.server.self_probe_timeout_ms = 0;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (join, serve_thread) = spawn_impl::spawn_http_server(
        listener,
        router,
        &config,
        actual_bind,
        port,
        shutdown_tx.clone(),
        shutdown_rx,
    )
    .await
    .unwrap();
    assert!(join.is_none());

    let client = reqwest::Client::new();
    let write_client = client.clone();
    let write_request = tokio::spawn(async move {
        write_client
            .post(format!("http://127.0.0.1:{port}/jobs"))
            .send()
            .await
    });
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("storage write did not start");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        release_tx.send(()).unwrap();
    });

    let health_started = Instant::now();
    let health_response = tokio::time::timeout(
        Duration::from_millis(100),
        client.get(format!("http://127.0.0.1:{port}/health")).send(),
    )
    .await;
    let health_elapsed = health_started.elapsed();

    let write_response = tokio::time::timeout(Duration::from_secs(2), write_request)
        .await
        .expect("job request did not finish after storage release")
        .unwrap()
        .unwrap();
    assert_eq!(write_response.status(), StatusCode::NO_CONTENT);
    tokio::task::spawn_blocking(move || release.join().unwrap())
        .await
        .unwrap();
    let _ = shutdown_tx.send(true);
    if let Some(thread) = serve_thread {
        tokio::task::spawn_blocking(move || thread.join().unwrap())
            .await
            .unwrap();
    }

    let health_response = health_response.unwrap_or_else(|_| {
        panic!("/health was starved for {health_elapsed:?} by synchronous storage I/O")
    });
    assert_eq!(health_response.unwrap().status(), StatusCode::OK);
    assert!(
        health_elapsed < Duration::from_millis(100),
        "/health took {health_elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dedicated_health_remains_responsive_while_job_cleanup_is_blocked() {
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let jobs = Arc::new(crate::JobManager::with_offloaded_storage(Arc::new(
        HttpCleanupBlockingStorage {
            entered: entered_tx,
            release: std::sync::Mutex::new(release_rx),
        },
    )));
    let old_job = jobs.create("scene.inspect.cleanup");
    let old_job_id = old_job.read().id.clone();
    jobs.start(&old_job_id).unwrap();
    jobs.complete(&old_job_id, serde_json::json!({"ok": true}))
        .unwrap();
    old_job.write().updated_at = chrono::Utc::now() - chrono::Duration::hours(2);

    let cleanup_jobs = jobs.clone();
    let health_jobs = jobs.clone();
    let router = Router::new()
        .route(
            "/cleanup",
            routing::post(move || {
                let jobs = cleanup_jobs.clone();
                async move {
                    Json(serde_json::json!({
                        "removed": jobs.cleanup_older_than_hours(1),
                    }))
                }
            }),
        )
        .route(
            "/health",
            routing::get(move || {
                let jobs = health_jobs.clone();
                async move { Json(health_payload(&jobs)) }
            }),
        );

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let actual_bind = listener.local_addr().unwrap().to_string();
    let port = listener.local_addr().unwrap().port();
    let mut config = McpHttpConfig::default();
    config.server.spawn_mode = crate::ServerSpawnMode::Dedicated;
    config.server.self_probe_timeout_ms = 0;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (join, serve_thread) = spawn_impl::spawn_http_server(
        listener,
        router,
        &config,
        actual_bind,
        port,
        shutdown_tx.clone(),
        shutdown_rx,
    )
    .await
    .unwrap();
    assert!(join.is_none());

    let client = reqwest::Client::new();
    let cleanup_client = client.clone();
    let cleanup_request = tokio::spawn(async move {
        cleanup_client
            .post(format!("http://127.0.0.1:{port}/cleanup"))
            .send()
            .await
    });
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("storage cleanup did not start");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        release_tx.send(()).unwrap();
    });

    let health_started = Instant::now();
    let health_response = tokio::time::timeout(
        // Leave headroom for first-connection scheduling while remaining
        // below the 300ms blocked-storage window used by this regression.
        Duration::from_millis(200),
        client.get(format!("http://127.0.0.1:{port}/health")).send(),
    )
    .await;
    let health_elapsed = health_started.elapsed();

    let cleanup_response = tokio::time::timeout(Duration::from_secs(2), cleanup_request)
        .await
        .expect("cleanup request did not finish after storage release")
        .unwrap()
        .unwrap();
    assert_eq!(cleanup_response.status(), StatusCode::OK);
    tokio::task::spawn_blocking(move || release.join().unwrap())
        .await
        .unwrap();
    let _ = shutdown_tx.send(true);
    if let Some(thread) = serve_thread {
        tokio::task::spawn_blocking(move || thread.join().unwrap())
            .await
            .unwrap();
    }

    let health_response = health_response.unwrap_or_else(|_| {
        panic!("/health was starved for {health_elapsed:?} by synchronous cleanup storage I/O")
    });
    assert_eq!(health_response.unwrap().status(), StatusCode::OK);
    assert!(
        health_elapsed < Duration::from_millis(200),
        "/health took {health_elapsed:?}"
    );
}

#[cfg(feature = "auto-gateway")]
fn unused_local_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instance_id_is_none_when_gateway_registration_is_disabled() {
    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = 0;

    let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
        .start()
        .await
        .unwrap();

    assert_eq!(handle.instance_id, None);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn context_endpoint_reads_live_instance_metadata() {
    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = 0;
    config.instance.dcc_type = Some("unreal".to_string());

    let server = McpHttpServer::new(Arc::new(ToolRegistry::new()), config);
    server.update_live_scene(
        Some("/Game/Maps/LiveMap".to_string()),
        Some("5.8".to_string()),
        None,
        None,
    );
    let handle = server.start().await.unwrap();
    let context: serde_json::Value =
        reqwest::get(format!("http://127.0.0.1:{}/v1/context", handle.port))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

    assert_eq!(context["dcc"], "unreal");
    assert_eq!(context["scene"], "/Game/Maps/LiveMap");
    assert_eq!(context["version"], "5.8");
    handle.shutdown().await;
}

#[cfg(feature = "auto-gateway")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instance_id_matches_the_registered_service_key() {
    use dcc_mcp_transport::discovery::file_registry::FileRegistry;

    let registry_dir = tempfile::tempdir().unwrap();
    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = unused_local_port();
    config.gateway.registry_dir = Some(registry_dir.path().to_path_buf());
    config.gateway.heartbeat_secs = 0;
    config.gateway.admin_enabled = false;
    config.instance.dcc_type = Some("maya".to_string());

    let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
        .start()
        .await
        .unwrap();
    let instance_id = handle
        .instance_id
        .expect("gateway registration should publish an instance UUID");

    let registry = FileRegistry::new(registry_dir.path()).unwrap();
    let entries = registry.list_instances("maya");
    assert_eq!(entries.len(), 1);
    assert_eq!(instance_id, entries[0].instance_id);

    handle.shutdown().await;
}

fn classify_http_response(method: Method, path: &str, status: StatusCode) -> bool {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(())
        .unwrap();
    let response = Response::builder().status(status).body(()).unwrap();
    let classifier = HttpTraceClassifier.make_classifier(&request);

    matches!(
        classifier.classify_response(&response),
        ClassifiedResponse::Ready(Ok(()))
    )
}

#[test]
fn readyz_not_ready_response_is_a_routine_probe_result() {
    assert!(classify_http_response(
        Method::GET,
        "/v1/readyz",
        StatusCode::SERVICE_UNAVAILABLE
    ));
}

#[test]
fn only_exact_get_readyz_without_query_is_a_routine_probe() {
    for (method, uri) in [
        (Method::POST, "/v1/readyz"),
        (Method::GET, "/v1/readyz?token=private-query-value"),
        (Method::GET, "/v1/%72eadyz"),
        (Method::GET, "/v1/readyz/"),
        (Method::GET, "/v1/call"),
    ] {
        assert!(
            !classify_http_response(method.clone(), uri, StatusCode::SERVICE_UNAVAILABLE),
            "{method} {uri} must keep the standard server-error classification"
        );
    }

    assert!(!classify_http_response(
        Method::GET,
        "/v1/readyz",
        StatusCode::INTERNAL_SERVER_ERROR,
    ));
}

#[derive(Clone, Default)]
struct TraceBuffer(Arc<Mutex<Vec<u8>>>);

struct TraceBufferWriter(TraceBuffer);

impl Write for TraceBufferWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for TraceBuffer {
    type Writer = TraceBufferWriter;

    fn make_writer(&'a self) -> Self::Writer {
        TraceBufferWriter(self.clone())
    }
}

impl TraceBuffer {
    fn output(&self) -> String {
        String::from_utf8(self.0.lock().clone()).unwrap()
    }
}

async fn capture_http_trace(method: Method, uri: &str, status: StatusCode) -> String {
    let output = TraceBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(output.clone())
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);
    let _default = tracing::dispatcher::set_default(&dispatch);

    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", "Bearer private-header-value")
        .body(Body::empty())
        .unwrap();
    let service = Router::new()
        .fallback(move || async move { status })
        .layer(http_trace_layer());

    service.oneshot(request).await.unwrap();
    output.output()
}

#[tokio::test(flavor = "current_thread")]
async fn real_trace_layer_emits_errors_only_for_non_routine_failures() {
    let routine =
        capture_http_trace(Method::GET, "/v1/readyz", StatusCode::SERVICE_UNAVAILABLE).await;
    assert!(!routine.contains("ERROR"), "{routine}");

    for (method, uri, status) in [
        (Method::GET, "/v1/readyz", StatusCode::INTERNAL_SERVER_ERROR),
        (Method::GET, "/v1/call", StatusCode::SERVICE_UNAVAILABLE),
        (Method::GET, "/v1/call", StatusCode::INTERNAL_SERVER_ERROR),
        (Method::POST, "/v1/readyz", StatusCode::SERVICE_UNAVAILABLE),
        (
            Method::GET,
            "/v1/readyz?token=private-query-value",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let trace = capture_http_trace(method.clone(), uri, status).await;
        assert!(
            trace.contains("ERROR"),
            "missing ERROR for {method} {uri}: {trace}"
        );
    }

    for status in [StatusCode::OK, StatusCode::BAD_REQUEST] {
        let trace = capture_http_trace(Method::GET, "/v1/readyz", status).await;
        assert!(!trace.contains("ERROR"), "{trace}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn trace_events_do_not_expose_request_secrets() {
    let trace = capture_http_trace(
        Method::GET,
        "/v1/readyz?token=private-query-value",
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;

    assert!(!trace.contains("private-header-value"), "{trace}");
    assert!(!trace.contains("private-query-value"), "{trace}");
}

// Issue #2500 — `update_live_extras` feeds the heartbeat merge patch. A
// `Null` must be retained as a tombstone: the registry applies the snapshot as
// a merge, so a key dropped locally would carry no delete instruction and the
// row would keep serving the stale value.
#[test]
fn update_live_extras_merges_values_and_keeps_null_as_tombstone() {
    let config = McpHttpConfig::default();
    let server = McpHttpServer::new(Arc::new(ToolRegistry::new()), config);

    server.update_live_extras(HashMap::from([
        ("cdp_port".to_string(), serde_json::json!(9222)),
        ("host_dcc".to_string(), serde_json::json!("maya-2024")),
    ]));
    // Clearing `cdp_port` must leave a Null marker behind.
    server.update_live_extras(HashMap::from([(
        "cdp_port".to_string(),
        serde_json::Value::Null,
    )]));

    let live = server.live_meta.read();
    assert_eq!(
        live.extras.get("cdp_port"),
        Some(&serde_json::Value::Null),
        "a cleared key must stay in the live map as a removal tombstone"
    );
    assert_eq!(
        live.extras.get("host_dcc"),
        Some(&serde_json::json!("maya-2024")),
        "unrelated extras must survive"
    );
}

#[test]
fn build_job_manager_wires_gc_config_and_shutdown_stops_cleanly() {
    let config = McpHttpConfig::default()
        .with_job_ttl_secs(2)
        .with_job_max_terminal_jobs(8);
    let jobs = build_job_manager(&config).expect("in-memory job manager builds");
    let gc = jobs.gc_config();
    assert_eq!(gc.terminal_ttl, Some(Duration::from_secs(2)));
    assert_eq!(gc.max_terminal_jobs, Some(8));
    assert_eq!(gc.gc_interval, Duration::from_secs(1));

    for i in 0..16 {
        let h = jobs.create(format!("maya__gc_wire_{i}"));
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, serde_json::json!({"i": i})).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if jobs.list().len() <= 8 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        jobs.list().len() <= 8,
        "expected <= 8 jobs, got {}",
        jobs.list().len()
    );
    jobs.shutdown_gc(Duration::from_millis(250));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_server_handle_shutdown_stops_active_job_gc_cleanly() {
    let config = McpHttpConfig::default()
        .with_port(0)
        .with_job_ttl_secs(1)
        .with_job_max_terminal_jobs(4);
    let server = McpHttpServer::new(Arc::new(ToolRegistry::new()), config);
    let handle = server.start().await.expect("server starts");
    let jobs = Arc::clone(&handle.jobs);
    for i in 0..10 {
        let h = jobs.create(format!("houdini__sim_{i}"));
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, serde_json::json!({"frame": i})).unwrap();
    }
    handle.shutdown().await;
    assert!(jobs.list().len() <= 10);
}

#[test]
fn build_job_manager_handles_u64_max_job_ttl_secs_without_panic() {
    let config = McpHttpConfig::default()
        .with_job_ttl_secs(u64::MAX)
        .with_job_max_terminal_jobs(2);
    let jobs = build_job_manager(&config).expect("u64::MAX job_ttl_secs builds cleanly");

    for (i, tool) in [
        "maya__export_fbx",
        "photoshop__flatten_psd",
        "blender__cycles_still",
        "houdini__cook_vdb",
        "unreal__render_seq",
    ]
    .iter()
    .enumerate()
    {
        let h = jobs.create(*tool);
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, serde_json::json!({ "i": i })).unwrap();
    }

    let _ = jobs.run_gc();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if jobs.list().len() <= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        jobs.list().len() <= 2,
        "expected <= 2 retained jobs, got {}",
        jobs.list().len()
    );
    jobs.shutdown_gc(Duration::from_millis(250));
}

#[cfg(feature = "job-persist-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_http_server_burst_100_async_jobs_with_sqlite_keeps_health_and_gc_alive() {
    use dcc_mcp_actions::{ToolDispatcher, registry::ToolMeta};
    use dcc_mcp_models::ExecutionMode;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tmp = tempfile::TempDir::new().unwrap();
    let db_path = tmp.path().join("burst_100_jobs.sqlite3");

    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let executed = Arc::new(AtomicUsize::new(0));
    let tools = [
        ("maya__rig_bake", "maya"),
        ("blender__cycles_render", "blender"),
        ("houdini__pyro_sim", "houdini"),
        ("photoshop__flatten_psd", "photoshop"),
    ];
    for (name, dcc) in tools {
        registry.register_action(ToolMeta {
            name: name.into(),
            dcc: dcc.into(),
            description: format!("Async burst test tool for {dcc}"),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": { "idx": { "type": "integer" } },
                "required": ["idx"]
            }),
            execution: ExecutionMode::Async,
            timeout_hint_secs: Some(30),
            ..Default::default()
        });
        let executed = Arc::clone(&executed);
        let dcc_owned = dcc.to_string();
        dispatcher.register_handler(name, move |args| {
            executed.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({ "dcc": dcc_owned, "idx": args["idx"] }))
        });
    }

    let mut config = McpHttpConfig::default()
        .with_port(0)
        .with_job_ttl_secs(3600)
        .with_job_max_terminal_jobs(10);
    config.gateway.gateway_port = 0;
    config.job.job_storage_path = Some(db_path.clone());

    let handle = McpHttpServer::new(registry, config)
        .with_dispatcher(dispatcher)
        .start()
        .await
        .expect("server starts");
    let base = format!("http://127.0.0.1:{}", handle.port);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let mut set = tokio::task::JoinSet::new();
    for idx in 0..100usize {
        let client = client.clone();
        let base = base.clone();
        let tool_name = tools[idx % tools.len()].0;
        set.spawn(async move {
            let resp = client
                .post(format!("{base}/mcp"))
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2025-06-18")
                .json(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": format!("burst-{idx}"),
                    "method": "tools/call",
                    "params": { "name": tool_name, "arguments": { "idx": idx } }
                }))
                .send()
                .await
                .expect("MCP call succeeded");
            assert_eq!(resp.status(), StatusCode::OK);
            let body: serde_json::Value = resp.json().await.unwrap();
            assert!(body.get("error").is_none(), "{body}");
            assert_ne!(body["result"]["isError"], true, "{body}");
            body["result"]["structuredContent"]["job_id"]
                .as_str()
                .expect("job_id present")
                .to_string()
        });
    }
    let mut job_ids = Vec::with_capacity(100);
    while let Some(res) = set.join_next().await {
        job_ids.push(res.unwrap());
    }
    assert_eq!(job_ids.len(), 100);

    let jobs = Arc::clone(&handle.jobs);
    let storage = jobs.storage().expect("sqlite storage attached");
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if executed.load(Ordering::SeqCst) == 100
            && jobs.list().len() <= 10
            && storage
                .list(crate::job_storage::JobFilter::default())
                .unwrap()
                .len()
                <= 10
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(executed.load(Ordering::SeqCst), 100);
    assert!(
        jobs.list().len() <= 10,
        "expected <= 10 in-memory jobs after GC, got {}",
        jobs.list().len()
    );
    assert!(
        storage
            .list(crate::job_storage::JobFilter::default())
            .unwrap()
            .len()
            <= 10,
        "expected <= 10 SQLite rows after GC"
    );

    let health_resp = client.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health_json: serde_json::Value = health_resp.json().await.unwrap();
    assert_eq!(health_json["job_persistence"]["state"], "healthy");

    handle.shutdown().await;
    drop(storage);
    drop(jobs);

    let reopened = crate::job_storage::SqliteStorage::open(&db_path).unwrap();
    assert!(
        reopened
            .list(crate::job_storage::JobFilter::default())
            .unwrap()
            .len()
            <= 10
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resource_update_forwarder_survives_broadcast_lag() {
    let resources = crate::resources::ResourceRegistry::new(true, false);
    let sessions = SessionManager::new();
    let sid = sessions.create();
    let mut sse_rx = sessions.subscribe(&sid).expect("session sse receiver");
    assert!(resources.subscribe(&sid, "scene://current"));

    let cancel = tokio_util::sync::CancellationToken::new();
    let handle =
        background_impl::spawn_resource_update_forwarder(true, &resources, &sessions, &cancel)
            .expect("forwarder spawned");

    // ResourceRegistry::updated_tx has capacity 64; sending 128 updates before
    // yielding forces RecvError::Lagged inside the forwarder.
    for _ in 0..128 {
        resources.notify_updated("scene://current");
    }
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    while sse_rx.try_recv().is_ok() {}

    // Forwarder must still be alive and forward new notifications.
    resources.notify_updated("scene://current");
    let event = tokio::time::timeout(Duration::from_secs(2), sse_rx.recv())
        .await
        .expect("forwarder survived lag")
        .expect("sse event");
    assert!(
        event.contains("notifications/resources/updated"),
        "unexpected sse payload: {event}"
    );

    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("forwarder exited on cancel")
        .expect("forwarder join ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_shutdown_cancels_all_background_tasks_without_leaks() {
    let registry = Arc::new(ToolRegistry::new());
    let resources = crate::resources::ResourceRegistry::new(true, false);
    let audit_log = Arc::new(dcc_mcp_sandbox::AuditLog::new());
    resources.wire_audit_log(audit_log);
    let weak_registry = Arc::downgrade(&registry);

    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.features.enable_resources = true;
    config.session.session_ttl_secs = 60;
    #[cfg(feature = "prometheus")]
    {
        config.telemetry.enable_prometheus = true;
    }

    let handle = McpHttpServer::new(registry, config)
        .with_resources(resources.clone())
        .start()
        .await
        .expect("server starts");

    // Shutdown must cancel and drain all background tasks cleanly.
    handle.shutdown().await;
    tokio::task::yield_now().await;
    assert!(
        weak_registry.upgrade().is_none(),
        "background tasks must not retain strong ToolRegistry references after shutdown"
    );

    // Dropping the caller's ResourceRegistry should also release it completely.
    drop(resources);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_registry_audit_watcher_survives_server_shutdown() {
    // The audit watcher belongs to the shared ResourceRegistry, not to a
    // server handle. A server shutdown (or restart) must not stop it —
    // otherwise a second start() would never notify `audit://recent` again.
    let registry = Arc::new(ToolRegistry::new());
    let resources = crate::resources::ResourceRegistry::new(true, false);
    let audit_log = Arc::new(dcc_mcp_sandbox::AuditLog::new());
    resources.wire_audit_log(audit_log.clone());

    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.features.enable_resources = true;

    let handle = McpHttpServer::new(registry.clone(), config.clone())
        .with_resources(resources.clone())
        .start()
        .await
        .expect("server starts");
    handle.shutdown().await;

    // The watcher must still be alive on the shared registry after shutdown.
    let mut rx = resources.watch_updates();
    audit_log.record(dcc_mcp_sandbox::AuditEntry::new(
        None,
        "test",
        "{}",
        std::time::Duration::from_millis(1),
        dcc_mcp_sandbox::AuditOutcome::Success,
    ));
    let uri = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
        .await
        .expect("audit watcher survived shutdown")
        .expect("recv ok");
    assert_eq!(uri, "audit://recent");

    // A second start() reusing the same registry must also see notifications.
    let handle2 = McpHttpServer::new(registry, config)
        .with_resources(resources.clone())
        .start()
        .await
        .expect("server restarts");
    let mut rx2 = resources.watch_updates();
    audit_log.record(dcc_mcp_sandbox::AuditEntry::new(
        None,
        "test",
        "{}",
        std::time::Duration::from_millis(1),
        dcc_mcp_sandbox::AuditOutcome::Success,
    ));
    let uri2 = tokio::time::timeout(std::time::Duration::from_secs(2), rx2.recv())
        .await
        .expect("audit watcher fires after restart")
        .expect("recv ok");
    assert_eq!(uri2, "audit://recent");
    handle2.shutdown().await;
}

#[cfg(feature = "prometheus")]
#[test]
fn prometheus_exporter_reports_exact_registry_len() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(dcc_mcp_actions::ToolMeta {
        name: "create_sphere".to_string(),
        dcc: "maya".to_string(),
        ..Default::default()
    });
    registry.register_action(dcc_mcp_actions::ToolMeta {
        name: "extrude_mesh".to_string(),
        dcc: "blender".to_string(),
        ..Default::default()
    });
    let mut config = McpHttpConfig::default();
    config.telemetry.enable_prometheus = true;
    let exporter = background_impl::build_prometheus_exporter(&config, registry.as_ref())
        .expect("exporter created");
    let rendered = exporter.render().expect("metrics render");
    assert!(
        rendered.contains("dcc_mcp_registered_tools 2"),
        "expected dcc_mcp_registered_tools 2, got:\n{rendered}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rediscover_plus_invalidate_catalog_cache_updates_rest_search() {
    let dir = tempfile::tempdir().unwrap();
    let skill_dir = dir.path().join("maya-geo");
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        r#"---
name: maya-geo
description: Maya geometry tools
allowed-tools: python
metadata:
  dcc-mcp:
    dcc: maya
    version: "1.0.0"
    tools: tools.yaml
---
# maya-geo
"#,
    )
    .unwrap();
    let tools_yaml = skill_dir.join("tools.yaml");
    std::fs::write(
        &tools_yaml,
        r#"tools:
  - name: create_sphere
    description: BEFORE_REDISCOVER_DESC
    source_file: scripts/create_sphere.py
"#,
    )
    .unwrap();
    std::fs::write(
        skill_dir.join("scripts").join("create_sphere.py"),
        "def main():\n    return {}\n",
    )
    .unwrap();

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    let scan_path = skill_dir.to_string_lossy().into_owned();
    assert!(catalog.discover(Some(std::slice::from_ref(&scan_path)), None) >= 1);
    assert!(catalog.get_skill("maya-geo").is_some());

    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = 0;
    let handle = McpHttpServer::with_catalog(registry, Arc::clone(&catalog), config)
        .start()
        .await
        .unwrap();

    let client = reqwest::Client::new();
    let search_url = format!("http://127.0.0.1:{}/v1/search", handle.port);
    let initial: serde_json::Value = client
        .post(&search_url)
        .json(&serde_json::json!({"query": "create_sphere", "loaded_only": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial["hits"][0]["summary"], "BEFORE_REDISCOVER_DESC");

    std::fs::write(
        &tools_yaml,
        r#"tools:
  - name: create_sphere
    description: AFTER_REDISCOVER_DESC
    source_file: scripts/create_sphere.py
"#,
    )
    .unwrap();
    assert!(catalog.rediscover(Some(&[scan_path]), None).unwrap() >= 1);
    handle.invalidate_catalog_cache();

    let updated: serde_json::Value = client
        .post(&search_url)
        .json(&serde_json::json!({"query": "create_sphere", "loaded_only": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated["hits"][0]["summary"], "AFTER_REDISCOVER_DESC");

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dedicated_dispatcher_invoker_does_not_starve_healthz_or_other_dcc_calls() {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));

    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));

    catalog.add_skill(dcc_mcp_models::SkillMetadata {
        name: "maya-lighting".to_string(),
        dcc: "maya".to_string(),
        description: "Maya lighting skill".to_string(),
        tools: vec![dcc_mcp_models::ToolDeclaration {
            name: "bake".to_string(),
            description: "Slow lighting bake".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });
    catalog.add_skill(dcc_mcp_models::SkillMetadata {
        name: "blender-mesh".to_string(),
        dcc: "blender".to_string(),
        description: "Blender mesh skill".to_string(),
        tools: vec![dcc_mcp_models::ToolDeclaration {
            name: "subdivide".to_string(),
            description: "Fast subdivide".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });
    catalog.load_skill("maya-lighting").unwrap();
    catalog.load_skill("blender-mesh").unwrap();

    dispatcher.register_handler("maya_lighting__bake", move |_| {
        let _ = entered_tx.send(());
        let _ = release_rx.lock().unwrap().recv();
        Ok(serde_json::json!({"baked": true}))
    });
    dispatcher.register_handler("blender_mesh__subdivide", |params| {
        Ok(serde_json::json!({"subdivided": true, "params": params}))
    });

    let mut config = McpHttpConfig::default();
    config.server.spawn_mode = crate::ServerSpawnMode::Dedicated;
    config.server.port = 0;
    config.server.self_probe_timeout_ms = 0;
    config.gateway.gateway_port = 0;

    let handle = McpHttpServer::with_catalog(registry, catalog, config)
        .with_dispatcher(dispatcher)
        .start()
        .await
        .unwrap();
    let port = handle.port;

    let client = reqwest::Client::new();
    let slow_client = client.clone();
    let slow_call = tokio::spawn(async move {
        slow_client
            .post(format!("http://127.0.0.1:{port}/v1/call"))
            .json(&serde_json::json!({
                "tool_slug": "maya.maya-lighting.maya_lighting__bake",
                "params": {}
            }))
            .send()
            .await
    });

    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("maya bake handler did not enter");

    let started = Instant::now();
    let health = tokio::time::timeout(
        Duration::from_millis(150),
        client
            .get(format!("http://127.0.0.1:{port}/v1/healthz"))
            .send(),
    )
    .await
    .expect("/v1/healthz stalled while DispatcherInvoker was blocked")
    .unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    let fast_blender = tokio::time::timeout(
        Duration::from_millis(150),
        client
            .post(format!("http://127.0.0.1:{port}/v1/call"))
            .json(&serde_json::json!({
                "tool_slug": "blender.blender-mesh.blender_mesh__subdivide",
                "params": {"levels": 2}
            }))
            .send(),
    )
    .await
    .expect("blender tool call stalled while maya DispatcherInvoker was blocked")
    .unwrap();
    assert_eq!(fast_blender.status(), StatusCode::OK);
    assert!(started.elapsed() < Duration::from_millis(300));

    release_tx.send(()).unwrap();
    let slow_resp = tokio::time::timeout(Duration::from_secs(2), slow_call)
        .await
        .expect("slow maya call did not complete")
        .unwrap()
        .unwrap();
    assert_eq!(slow_resp.status(), StatusCode::OK);

    handle.shutdown().await;
}

#[test]
fn probe_bind_addr_normalizes_unspecified_ipv4_and_ipv6() {
    let mut cfg_v4 = McpHttpConfig::default();
    cfg_v4.server.host = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
    assert_eq!(
        spawn_impl::probe_bind_addr(&cfg_v4, "0.0.0.0:51620", 51620),
        "127.0.0.1:51620"
    );

    let mut cfg_v6 = McpHttpConfig::default();
    cfg_v6.server.host = std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED);
    assert_eq!(
        spawn_impl::probe_bind_addr(&cfg_v6, "[::]:51621", 51621),
        "[::1]:51621"
    );
    assert_eq!(
        spawn_impl::probe_bind_addr(&cfg_v6, "unparseable", 51622),
        "[::1]:51622"
    );
    assert_eq!(
        spawn_impl::probe_bind_addr(&cfg_v4, "127.0.0.1:51623", 51623),
        "127.0.0.1:51623"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dedicated_binds_and_self_probes_on_unspecified_ipv4_host() {
    let mut config = McpHttpConfig::default();
    config.server.host = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
    config.server.port = 0;
    config.server.spawn_mode = crate::ServerSpawnMode::Dedicated;
    config.server.self_probe_timeout_ms = 200;
    config.gateway.gateway_port = 0;

    let handle = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
        .start()
        .await
        .expect("Dedicated server should bind and self-probe on 0.0.0.0");
    let port = handle.port;
    let resp = reqwest::get(format!("http://127.0.0.1:{port}/v1/healthz"))
        .await
        .expect("GET /v1/healthz failed");
    assert_eq!(resp.status(), StatusCode::OK);
    handle.shutdown().await;
}
