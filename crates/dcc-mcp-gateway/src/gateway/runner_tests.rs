//! Tests for the gateway runner — registration identity, challenger
//! election, and the live-snapshot merge applied on every heartbeat.
//!
//! Kept in a separate file so `runner.rs` stays within the file-size
//! budget (issue #842); `#[path]` keeps it a child module, which is what
//! lets it reach the runner's private helpers.

use super::*;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;

/// Tear down an `ElectionOutcome` the way a real caller does. `ElectionOutcome`
/// is a plain public data holder with no `Drop` (source-compatible API), so the
/// caller owns these handles once `run_election` returns.
async fn cleanup_election_outcome(runner: &GatewayRunner, outcome: ElectionOutcome) {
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
        drop(supervisor);
    }
    if let Some(key) = parts.sentinel_key {
        let _ = runner.registry.deregister_async(key).await;
    }
}

#[test]
fn registry_resolution_shares_user_default_and_preserves_override_priority() {
    let home = tempfile::tempdir().unwrap();
    let explicit = tempfile::tempdir().unwrap();
    let override_dir = tempfile::tempdir().unwrap();
    let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
        ("DCC_MCP_REGISTRY_DIR", None),
        (
            if cfg!(windows) { "USERPROFILE" } else { "HOME" },
            home.path().to_str(),
        ),
    ]);
    let runner = GatewayRunner::new(GatewayConfig::default()).unwrap();
    assert_eq!(
        runner.registry.registry_dir(),
        home.path().join(".dcc-mcp").join("registry-live")
    );
    drop(_guard);
    let _override_guard =
        dcc_mcp_test_utils::EnvVarGuard::set("DCC_MCP_REGISTRY_DIR", override_dir.path().to_str());
    let runner = GatewayRunner::new(GatewayConfig::default()).unwrap();
    assert_eq!(runner.registry.registry_dir(), override_dir.path());
    let config = GatewayConfig {
        registry_dir: Some(explicit.path().to_path_buf()),
        ..Default::default()
    };
    let runner = GatewayRunner::new(config).unwrap();
    assert_eq!(runner.registry.registry_dir(), explicit.path());
}

#[test]
fn registration_identity_rejects_external_endpoint_replacement() {
    let expected = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let mut replaced = expected.clone();
    replaced.port = 18813;
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    registry.register(expected.clone()).unwrap();
    let observed = registry.get(&expected.key()).unwrap();
    assert!(same_registration_identity(&registry, &expected, &observed));
    assert!(!same_registration_identity(&registry, &expected, &replaced));
    let mut wrong_sentinel = observed;
    wrong_sentinel.sentinel_path = Some(dir.path().join("locks/other.sentinel"));
    assert!(!same_registration_identity(
        &registry,
        &expected,
        &wrong_sentinel
    ));
}

#[test]
fn cooperative_yield_fallback_reads_structured_optional_capability() {
    let detail = cooperative_yield_fallback_detail(
        reqwest::StatusCode::CONFLICT,
        r#"{"error":{"kind":"optional-capability-unsupported","message":"poll instead"}}"#,
    );

    assert_eq!(
        detail.error_kind.as_deref(),
        Some("optional-capability-unsupported")
    );
    assert_eq!(detail.message, "poll instead");
    assert!(detail.optional_capability_miss);
}

#[test]
fn cooperative_yield_fallback_legacy_404_is_non_fatal() {
    let detail = cooperative_yield_fallback_detail(reqwest::StatusCode::NOT_FOUND, "");

    assert_eq!(detail.error_kind, None);
    assert!(detail.optional_capability_miss);
    assert!(
        detail.message.contains("optional capability miss"),
        "legacy detail should mark the fallback as optional: {}",
        detail.message
    );
}

#[test]
fn cooperative_yield_probe_skips_known_same_or_newer_gateway() {
    assert!(should_probe_cooperative_yield("0.17.8", ""));
    assert!(should_probe_cooperative_yield("0.17.9", "0.17.8"));
    assert!(!should_probe_cooperative_yield("0.17.8", "0.17.8"));
    assert!(!should_probe_cooperative_yield("0.17.7", "0.17.8"));
}

#[test]
fn healthy_resident_suppresses_version_preemption() {
    assert_eq!(challenger_reason(ResidentGatewayHealth::Healthy), None);
}

#[test]
fn readyz_requires_explicit_ok_true() {
    assert!(readyz_body_is_healthy(br#"{"ok":true}"#));
    assert!(!readyz_body_is_healthy(br#"{"ok":false}"#));
    assert!(!readyz_body_is_healthy(br#"{}"#));
    assert!(!readyz_body_is_healthy(b"not-json"));
    assert!(!readyz_body_is_healthy(b""));
}

#[tokio::test]
async fn hanging_resident_readyz_is_bounded_and_unhealthy() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let holder = tokio::spawn(async move {
        if let Ok((_stream, _peer)) = listener.accept().await {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let started = std::time::Instant::now();
    let observed =
        probe_resident_gateway_health("127.0.0.1", port, Duration::from_millis(100)).await;
    assert_eq!(observed, ResidentGatewayHealth::Unhealthy);
    assert!(started.elapsed() < Duration::from_secs(1));
    holder.abort();
}

#[tokio::test]
async fn legacy_health_fallback_requires_http_200() {
    let app = Router::new()
        .route("/v1/readyz", get(|| async { StatusCode::NOT_FOUND }))
        .route("/health", get(|| async { StatusCode::NO_CONTENT }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let observed =
        probe_resident_gateway_health("127.0.0.1", port, Duration::from_millis(500)).await;
    assert_eq!(observed, ResidentGatewayHealth::Unhealthy);
    server.abort();
}

#[tokio::test]
async fn legacy_health_fallback_accepts_http_200() {
    let app = Router::new()
        .route("/v1/readyz", get(|| async { StatusCode::NOT_FOUND }))
        .route("/health", get(|| async { StatusCode::OK }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let observed =
        probe_resident_gateway_health("127.0.0.1", port, Duration::from_millis(500)).await;
    assert_eq!(observed, ResidentGatewayHealth::Healthy);
    server.abort();
}

#[test]
fn unhealthy_resident_enters_challenger_mode_even_without_version_advantage() {
    assert_eq!(
        challenger_reason(ResidentGatewayHealth::Unhealthy),
        Some("Resident gateway failed application readiness probe — entering challenger mode")
    );
}

#[test]
fn missing_resident_still_recovers_time_wait_race() {
    // No sentinel: /health fails (connection refused) → Unhealthy → challenger
    assert_eq!(
        challenger_reason(ResidentGatewayHealth::Unhealthy),
        Some("Resident gateway failed application readiness probe — entering challenger mode")
    );
}

#[tokio::test]
async fn challenger_waits_for_startup_readback_before_registry_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let runner = GatewayRunner::new(GatewayConfig {
        host: "127.0.0.1".to_string(),
        gateway_port: port,
        registry_dir: Some(dir.path().to_path_buf()),
        challenger_poll_interval_secs: 60,
        challenger_timeout_secs: 120,
        ..GatewayConfig::default()
    })
    .unwrap();
    let (ready_tx, ready_rx) = tokio::sync::watch::channel(false);
    let challenger = runner.spawn_challenger_loop("2.0.0", "1.0.0", Some(ready_rx));

    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        runner
            .registry
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap()
            .is_empty(),
        "challenger must not publish a sentinel before startup readback"
    );

    ready_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        while runner
            .registry
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap()
            .is_empty()
        {
            // Avoid monopolizing the current-thread runtime or registry
            // storage lock when nextest runs the workspace under load.
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("challenger sentinel should appear after startup readback");
    challenger.abort();
    drop(occupied);
}

// Issue #2500 — the heartbeat path a Python adapter drives through
// `McpServerHandle.update_gateway_extras` must merge JSON-typed extras
// into the FileRegistry row and clear keys on `Value::Null`.
#[test]
fn apply_live_snapshot_merges_typed_extras_and_clears_on_null() {
    let mut entry = ServiceEntry::new("auroraview", "127.0.0.1", 18812);
    entry
        .extras
        .insert("host_dcc".to_string(), serde_json::json!("maya-2024"));
    entry
        .extras
        .insert("remove_me".to_string(), serde_json::json!(1));

    let mut extras = std::collections::HashMap::new();
    extras.insert("cdp_port".to_string(), serde_json::json!(9222));
    extras.insert("enabled".to_string(), serde_json::json!(true));
    extras.insert("remove_me".to_string(), serde_json::Value::Null);

    apply_live_snapshot(
        &mut entry,
        &LiveSnapshot {
            extras,
            ..LiveSnapshot::default()
        },
    );

    assert_eq!(entry.extras.get("cdp_port"), Some(&serde_json::json!(9222)));
    assert_eq!(entry.extras.get("enabled"), Some(&serde_json::json!(true)));
    assert_eq!(
        entry.extras.get("host_dcc"),
        Some(&serde_json::json!("maya-2024")),
        "unrelated extras must survive the merge"
    );
    assert!(!entry.extras.contains_key("remove_me"));
}

#[test]
fn healthy_gateway_without_registry_sentinel_coexists() {
    // PIP-2509: standalone gateway daemon holds the port but may not write
    // a __gateway__ row into this adapter's FileRegistry. A successful
    // /health probe must run as a plain DCC instance, not challenger mode.
    assert_eq!(challenger_reason(ResidentGatewayHealth::Healthy), None);
}

#[tokio::test]
async fn remote_listener_zero_never_binds_even_with_wildcard_intent() {
    for host in [
        None,
        Some("127.0.0.1".to_string()),
        Some("0.0.0.0".to_string()),
    ] {
        assert!(bind_remote_gateway_listener(host, 0).await.is_none());
    }
}

#[tokio::test]
async fn remote_listener_port_only_opt_in_binds_loopback() {
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let listener = bind_remote_gateway_listener(None, port)
        .await
        .expect("test-owned loopback port should bind");
    assert!(listener.local_addr().unwrap().ip().is_loopback());
    assert_eq!(listener.local_addr().unwrap().port(), port);
}

#[test]
fn election_outcome_keeps_public_struct_literal_and_field_move_compatibility() {
    // Regression: `ElectionOutcome` is publicly re-exported. It must stay a
    // plain data holder with all-public fields, no hidden field, and no `Drop`
    // impl so external callers can build it with a struct literal and move
    // fields out of it (source compatibility for a patch release).
    let outcome = crate::gateway::ElectionOutcome {
        is_gateway: true,
        gateway_abort: None,
        challenger_abort: None,
        gateway_supervisor: None,
        listener_aborts: Vec::new(),
        gateway_thread: None,
        sentinel_key: None,
    };
    // Moving a field out is only legal because the type has no `Drop`.
    let _moved: Option<tokio::task::JoinHandle<()>> = outcome.gateway_supervisor;
    let _is_gateway = outcome.is_gateway;
}

#[tokio::test]
async fn consuming_election_outcome_fields_releases_tasks_and_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);

    let runner = GatewayRunner::new(GatewayConfig {
        host: "127.0.0.1".to_string(),
        gateway_port: port,
        registry_dir: Some(dir.path().to_path_buf()),
        server_name: "election-drop-test".to_string(),
        server_version: "1.0.0".to_string(),
        adapter_dcc: Some("maya".to_string()),
        heartbeat_secs: 0,
        ..GatewayConfig::default()
    })
    .unwrap();

    let outcome = runner.run_election().await.unwrap();
    assert!(outcome.is_gateway);
    let sentinel_key = outcome.sentinel_key.clone().expect("sentinel key set");
    assert!(runner.registry.get(&sentinel_key).is_some());

    // The caller owns the handles after `run_election` returns; explicit
    // teardown aborts listeners/supervisor and deregisters the sentinel.
    let parts = outcome.into_parts();
    for abort in parts.listener_aborts {
        abort.abort();
    }
    if let Some(abort) = parts.gateway_abort {
        abort.abort();
    }
    if let Some(supervisor) = parts.gateway_supervisor {
        drop(supervisor);
    }
    runner
        .registry
        .deregister_async(sentinel_key.clone())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert!(
        runner.registry.get(&sentinel_key).is_none(),
        "explicit teardown must deregister __gateway__ sentinel"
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
    .expect("gateway port must be released after teardown");
    drop(rebound);
}

#[tokio::test]
async fn election_outcome_into_parts_disarms_drop_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);

    let runner = GatewayRunner::new(GatewayConfig {
        host: "127.0.0.1".to_string(),
        gateway_port: port,
        registry_dir: Some(dir.path().to_path_buf()),
        server_name: "election-parts-test".to_string(),
        server_version: "1.0.0".to_string(),
        adapter_dcc: Some("blender".to_string()),
        heartbeat_secs: 0,
        ..GatewayConfig::default()
    })
    .unwrap();

    let parts = runner.run_election().await.unwrap().into_parts();
    assert!(parts.is_gateway);
    let sentinel_key = parts.sentinel_key.expect("sentinel key preserved");
    assert!(runner.registry.get(&sentinel_key).is_some());

    for abort in parts.listener_aborts {
        abort.abort();
    }
    if let Some(abort) = parts.gateway_abort {
        abort.abort();
    }
    if let Some(supervisor) = parts.gateway_supervisor {
        let _ = tokio::time::timeout(Duration::from_secs(2), supervisor).await;
    }
    runner
        .registry
        .deregister_async(sentinel_key)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_run_election_while_services_lock_held_does_not_leak_sentinel() {
    for adapter_dcc in ["maya", "photoshop"] {
        let dir = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let lock_path = dir.path().join("services.lock");
        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        lock_file.lock().unwrap();

        let runner = GatewayRunner::new(GatewayConfig {
            host: "127.0.0.1".to_string(),
            gateway_port: port,
            registry_dir: Some(dir.path().to_path_buf()),
            server_name: "election-cancel-lock-test".to_string(),
            server_version: "1.0.0".to_string(),
            adapter_dcc: Some(adapter_dcc.to_string()),
            heartbeat_secs: 0,
            ..GatewayConfig::default()
        })
        .unwrap();

        let task = tokio::spawn(async move {
            if let Ok(outcome) = runner.run_election().await {
                cleanup_election_outcome(&runner, outcome).await;
            }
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
            "cancelling run_election while services.lock held for {adapter_dcc} leaked sentinels: {sentinels:?}"
        );
        let rebound = std::net::TcpListener::bind(("127.0.0.1", port));
        assert!(
            rebound.is_ok(),
            "gateway port {port} must be free after cancelling run_election for {adapter_dcc}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_run_election_at_varied_delays_never_leaks_sentinel_or_port() {
    let dccs = ["maya", "blender", "photoshop"];
    for iter in 0..25usize {
        let dir = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let runner = GatewayRunner::new(GatewayConfig {
            host: "127.0.0.1".to_string(),
            gateway_port: port,
            registry_dir: Some(dir.path().to_path_buf()),
            server_name: "election-cancel-delay-test".to_string(),
            server_version: "1.0.0".to_string(),
            adapter_dcc: Some(dccs[iter % dccs.len()].to_string()),
            heartbeat_secs: 0,
            ..GatewayConfig::default()
        })
        .unwrap();

        let task = tokio::spawn(async move {
            // Simulate a real caller: once `run_election` returns, the caller
            // owns the handles and tears them down explicitly. Cancellation
            // before that point is covered by `PromotedGatewayGuard`.
            if let Ok(outcome) = runner.run_election().await {
                cleanup_election_outcome(&runner, outcome).await;
            }
        });

        let delay = Duration::from_micros(iter as u64 * 1037);
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        task.abort();
        let _ = task.await;

        tokio::time::sleep(Duration::from_millis(30)).await;

        let sentinels = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "iter {iter} (delay={delay:?}) leaked __gateway__ sentinel: {sentinels:?}"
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
            "iter {iter} (delay={delay:?}) leaked gateway port {port}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_challenger_loop_during_registration_or_promotion_never_leaks_sentinel() {
    // Subcase A: abort challenger_abort while UUID #1 challenge_sentinel registration
    // is blocked on services.lock.
    {
        let dir = tempfile::tempdir().unwrap();
        let occupied_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = occupied_listener.local_addr().unwrap().port();
        let app = Router::new().route(
            "/v1/readyz",
            get(|| async { (StatusCode::SERVICE_UNAVAILABLE, r#"{"ok":false}"#) }),
        );
        let occupied_task = tokio::spawn(async move {
            let _ = axum::serve(occupied_listener, app).await;
        });

        let runner = GatewayRunner::new(GatewayConfig {
            host: "127.0.0.1".to_string(),
            gateway_port: port,
            registry_dir: Some(dir.path().to_path_buf()),
            server_name: "challenger-cancel-uuid1".to_string(),
            server_version: "1.0.0".to_string(),
            adapter_dcc: Some("maya".to_string()),
            heartbeat_secs: 0,
            challenger_poll_interval_secs: 1,
            challenger_timeout_secs: 10,
            ..GatewayConfig::default()
        })
        .unwrap();

        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.path().join("services.lock"))
            .unwrap();
        lock_file.lock().unwrap();

        let mut outcome = runner.run_election().await.unwrap();
        assert!(!outcome.is_gateway);
        let challenger_abort = outcome
            .challenger_abort
            .take()
            .expect("challenger loop spawned");

        tokio::time::sleep(Duration::from_millis(80)).await;
        challenger_abort.abort();
        drop(outcome);

        lock_file.unlock().unwrap();
        drop(lock_file);
        tokio::time::sleep(Duration::from_millis(150)).await;

        let sentinels = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "Subcase A leaked __gateway__ sentinel: {sentinels:?}"
        );
        occupied_task.abort();
        let _ = occupied_task.await;
    }

    // Subcase B: abort challenger_abort while UUID #2 promotion sentinel registration
    // is blocked on services.lock after winning the freed port.
    {
        let dir = tempfile::tempdir().unwrap();
        let occupied_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = occupied_listener.local_addr().unwrap().port();
        let app = Router::new().route(
            "/v1/readyz",
            get(|| async { (StatusCode::SERVICE_UNAVAILABLE, r#"{"ok":false}"#) }),
        );
        let occupied_task = tokio::spawn(async move {
            let _ = axum::serve(occupied_listener, app).await;
        });

        let runner = GatewayRunner::new(GatewayConfig {
            host: "127.0.0.1".to_string(),
            gateway_port: port,
            registry_dir: Some(dir.path().to_path_buf()),
            server_name: "challenger-cancel-uuid2".to_string(),
            server_version: "1.0.0".to_string(),
            adapter_dcc: Some("photoshop".to_string()),
            heartbeat_secs: 0,
            challenger_poll_interval_secs: 1,
            challenger_timeout_secs: 10,
            ..GatewayConfig::default()
        })
        .unwrap();

        let mut outcome = runner.run_election().await.unwrap();
        assert!(!outcome.is_gateway);
        let challenger_abort = outcome
            .challenger_abort
            .take()
            .expect("challenger loop spawned");

        let uuid1_key = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let rows = runner
                    .registry
                    .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
                    .await
                    .unwrap();
                if let Some(first) = rows.into_iter().next() {
                    return first.key();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("UUID #1 challenger sentinel must register");

        // Clear UUID #1 so when the port frees, challenger skips sweep deregister
        // and blocks directly inside UUID #2 register_cancellable_async.
        runner.registry.deregister_async(uuid1_key).await.unwrap();

        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.path().join("services.lock"))
            .unwrap();
        lock_file.lock().unwrap();

        occupied_task.abort();
        let _ = occupied_task.await;

        tokio::time::sleep(Duration::from_millis(1150)).await;
        challenger_abort.abort();
        drop(outcome);

        lock_file.unlock().unwrap();
        drop(lock_file);
        tokio::time::sleep(Duration::from_millis(150)).await;

        let sentinels = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap())
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "Subcase B leaked __gateway__ sentinel: {sentinels:?}"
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
            "gateway port {port} must be free after cancelling challenger UUID #2 promotion"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_gateway_runner_start_at_varied_delays_never_leaks_entries_or_port() {
    let dccs = ["maya", "blender", "photoshop"];
    for iter in 0..20usize {
        let dcc = dccs[iter % dccs.len()];
        let dir = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let runner = GatewayRunner::new(GatewayConfig {
            host: "127.0.0.1".to_string(),
            gateway_port: port,
            registry_dir: Some(dir.path().to_path_buf()),
            server_name: "start-cancel-delay-test".to_string(),
            server_version: "1.0.0".to_string(),
            adapter_dcc: Some(dcc.to_string()),
            heartbeat_secs: 0,
            ..GatewayConfig::default()
        })
        .unwrap();

        let entry = ServiceEntry::new(dcc, "127.0.0.1", 0);
        let task = tokio::spawn(async move {
            if let Ok(mut handle) = runner.start(entry, None).await {
                handle.abort_and_wait().await;
            }
        });

        let delay = Duration::from_micros(iter as u64 * 1500);
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        task.abort();
        let _ = task.await;

        tokio::time::sleep(Duration::from_millis(40)).await;

        let check_registry = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap());
        let sentinels = check_registry
            .list_instances_async(GATEWAY_SENTINEL_DCC_TYPE.to_string())
            .await
            .unwrap();
        assert!(
            sentinels.is_empty(),
            "iter {iter} ({dcc}, delay={delay:?}) leaked __gateway__ sentinel: {sentinels:?}"
        );
        let instances = check_registry
            .list_instances_async(dcc.to_string())
            .await
            .unwrap();
        assert!(
            instances.is_empty(),
            "iter {iter} ({dcc}, delay={delay:?}) leaked instance entry: {instances:?}"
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
            "iter {iter} ({dcc}, delay={delay:?}) leaked gateway port {port}"
        );
    }
}
