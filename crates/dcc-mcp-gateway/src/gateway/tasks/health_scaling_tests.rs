use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::routing::get;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use serde_json::json;
use tempfile::tempdir;

use super::*;

#[tokio::test]
async fn run_health_check_tick_bounds_concurrency_and_prunes_deregistered_keys() {
    let dir = tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let event_log = Arc::new(crate::gateway::event_log::EventLog::new());
    let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();

    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut stops = Vec::new();
    let mut registered_entries = Vec::new();

    for i in 0..24usize {
        let inf = inflight.clone();
        let pk = peak.clone();
        let app = Router::new()
            .route("/health", get(|| async { Json(json!({"ok": true})) }))
            .route(
                "/v1/readyz",
                get(move || {
                    let inf = inf.clone();
                    let pk = pk.clone();
                    async move {
                        let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                        pk.fetch_max(cur, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        inf.fetch_sub(1, Ordering::SeqCst);
                        Json(json!({
                            "process": true,
                            "dcc": true,
                            "skill_catalog": true,
                            "dispatcher": true,
                            "host_execution_bridge": true,
                            "main_thread_executor": true,
                        }))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .ok();
        });
        stops.push(tx);

        let dcc = if i % 2 == 0 { "maya" } else { "photoshop" };
        let mut entry = ServiceEntry::new(dcc, "127.0.0.1", port);
        entry.status = ServiceStatus::Available;
        registry.register(entry.clone()).unwrap();
        registered_entries.push(entry);
    }

    let cfg = HealthCheckConfig {
        own_host: "127.0.0.1".into(),
        own_port: 9999,
        health_check_interval_secs: 30,
        health_check_failures: 3,
        buddy: agent_buddy_client::BuddyClient::noop(),
        #[cfg(feature = "prometheus")]
        metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
    };

    let mut failure_counts: HashMap<String, u32> = HashMap::new();
    let mut port_zero_seen: HashSet<String> = HashSet::new();
    // Inject stale ghost keys that no longer exist in FileRegistry.
    failure_counts.insert("maya:00000000-0000-0000-0000-000000000099".into(), 2);
    port_zero_seen.insert("photoshop:00000000-0000-0000-0000-000000000098".into());

    run_health_check_tick(
        &registry,
        &client,
        &event_log,
        &diagnostics,
        &cfg,
        3,
        &mut failure_counts,
        &mut port_zero_seen,
    )
    .await;

    let observed_peak = peak.load(Ordering::SeqCst);
    assert!(
        (2..=MAX_CONCURRENT_HEALTH_PROBES).contains(&observed_peak),
        "peak concurrent health probes {observed_peak} must be bounded by {MAX_CONCURRENT_HEALTH_PROBES}"
    );
    assert!(
        !failure_counts.contains_key("maya:00000000-0000-0000-0000-000000000099"),
        "stale failure_counts key must be pruned"
    );
    assert!(
        !port_zero_seen.contains("photoshop:00000000-0000-0000-0000-000000000098"),
        "stale port_zero_seen key must be pruned"
    );

    for tx in stops {
        let _ = tx.send(());
    }
}
