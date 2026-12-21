use super::*;
use crate::gateway::backend_client::probe::ProbeFailure;
use dcc_mcp_skill_rest::ReadinessReport;
use dcc_mcp_transport::discovery::types::{GATEWAY_SENTINEL_DCC_TYPE, ServiceEntry, ServiceStatus};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast, watch};

fn test_gateway_state(reg: Arc<FileRegistry>) -> GatewayState {
    test_gateway_state_with_own(reg, "127.0.0.1", 9765)
}

fn test_gateway_state_with_own(
    reg: Arc<FileRegistry>,
    own_host: &str,
    own_port: u16,
) -> GatewayState {
    test_gateway_state_with_own_and_unknown(reg, own_host, own_port, false)
}

fn test_gateway_state_with_own_and_unknown(
    reg: Arc<FileRegistry>,
    own_host: &str,
    own_port: u16,
    allow_unknown_tools: bool,
) -> GatewayState {
    let (yield_tx, _) = watch::channel(false);
    let (events_tx, _) = broadcast::channel::<String>(8);
    GatewayState {
        instance_resolver: std::sync::Arc::new(
            crate::gateway::instance_resolver::InstanceResolver::new(),
        ),
        ingress: std::sync::Arc::new(crate::gateway::http_limits::GatewayIngressState::from_env()),
        resilience: std::sync::Arc::new(Default::default()),
        registry: reg,
        registry_cache: Arc::new(Default::default()),
        http_instance_registry: Arc::new(parking_lot::RwLock::new(
            crate::gateway::http_registration::HttpInstanceRegistry::default(),
        )),

        mdns_instance_registry: Arc::new(parking_lot::RwLock::new(
            crate::gateway::mdns_registration::MdnsInstanceRegistry::default(),
        )),
        relay_instance_registry: Arc::new(parking_lot::RwLock::new(
            crate::gateway::relay_registration::RelayInstanceRegistry::default(),
        )),
        stale_timeout: Duration::from_secs(30),
        backend_timeout: Duration::from_secs(10),
        async_dispatch_timeout: Duration::from_secs(60),
        wait_terminal_timeout: Duration::from_secs(600),
        server_name: "test".into(),
        server_version: env!("CARGO_PKG_VERSION").into(),
        own_host: own_host.to_string(),
        own_port,
        http_client: reqwest::Client::new(),
        yield_tx: Arc::new(yield_tx),
        events_tx: Arc::new(events_tx),
        protocol_version: Arc::new(RwLock::new(None)),
        resource_subscriptions: Arc::new(RwLock::new(HashMap::new())),
        client_attribution: Arc::new(
            crate::gateway::caller_attribution::ClientAttributionStore::default(),
        ),
        pending_calls: Arc::new(RwLock::new(HashMap::new())),
        subscriber: crate::gateway::sse_subscriber::SubscriberManager::default(),
        allow_unknown_tools,
        policy: Arc::new(crate::gateway::GatewayPolicy::default()),
        adapter_version: None,
        adapter_dcc: None,
        capability_index: Arc::new(crate::gateway::capability::CapabilityIndex::new()),
        search_cache: Arc::new(crate::gateway::capability::search_cache::SearchCache::new(
            Default::default(),
        )),
        event_log: Arc::new(crate::gateway::event_log::EventLog::new()),
        #[cfg(feature = "prometheus")]
        gateway_metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
        middleware_chain: Arc::new(MiddlewareChain::new()),
        instance_diagnostics: Arc::new(
            crate::gateway::instance_diagnostics::InstanceDiagnosticsStore::new(),
        ),
        traffic_capture: Arc::new(crate::gateway::traffic::TrafficCapture::disabled()),
        search_telemetry: Arc::new(crate::gateway::search_telemetry::SearchTelemetryStore::new()),
        debug_routes_enabled: false,
        auth: std::sync::Arc::new(crate::gateway::security::GatewayAuth::disabled()),
        update_manifest_url: None,
        gateway_persist: false,
        gateway_idle_timeout_secs: 30,
        semantic_search_enabled: false,
        #[cfg(feature = "admin-persist-sqlite")]
        admin_sqlite_lane: None,
        buddy: agent_buddy_client::BuddyClient::noop(),
        upstreams: std::sync::Arc::new(crate::gateway::upstream::UpstreamHandle::empty()),
    }
}

// Regression test for the sibling of issue #230: the `__gateway__` sentinel
// must never appear in user-facing DCC instance listings (e.g.
// `list_dcc_instances`, `get_dcc_instance`, `connect_to_dcc`). Exposing
// it would invite agents to `connect_to_dcc("__gateway__")` and loop
// requests back through the gateway facade.
#[tokio::test]
async fn test_live_instances_excludes_gateway_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.version = Some(env!("CARGO_PKG_VERSION").into());
        r.register(sentinel).unwrap();

        let maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
        r.register(maya).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(live.len(), 1, "only the maya row should be returned");
    assert_eq!(live[0].dcc_type, "maya");
    assert!(
        !live.iter().any(|e| e.dcc_type == GATEWAY_SENTINEL_DCC_TYPE),
        "gateway sentinel must never appear in user-facing listings"
    );
}

#[tokio::test]
async fn live_instances_includes_http_registered_rows() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let gs = test_gateway_state(registry.clone());
    let instance_id = uuid::Uuid::parse_str("44444444-4444-4444-8444-444444444444").unwrap();
    {
        let mut http_registry = gs.http_instance_registry.write();
        http_registry
            .register(
                crate::gateway::http_registration::HttpInstanceRegistrationRequest {
                    instance_id: instance_id.to_string(),
                    dcc_type: "photoshop".to_string(),
                    mcp_url: "http://remote.example:28765/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: Some("2.0.0".to_string()),
                    scene: Some("comp.psd".to_string()),
                    ttl_secs: None,
                },
                std::time::SystemTime::now(),
            )
            .unwrap();
    }

    let registry = &registry;
    let live = gs.live_instances(registry);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].instance_id, instance_id);
    let row = gs.instance_json(&live[0]);
    assert_eq!(row["source"], "http");
    assert_eq!(row["mcp_url"], "http://remote.example:28765/mcp");
    assert_eq!(
        row["gateway"]["registration_refresh_mode"],
        "http_ttl_heartbeat"
    );
}

#[tokio::test]
async fn live_instances_includes_mdns_rows_and_http_wins_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let gs = test_gateway_state(registry.clone());
    let instance_id = uuid::Uuid::parse_str("55555555-5555-4555-8555-555555555555").unwrap();
    let now = std::time::SystemTime::now();

    let mut mdns_entry = ServiceEntry::new("maya", "192.168.1.20", 8765);
    mdns_entry.instance_id = instance_id;
    mdns_entry.metadata.insert(
        crate::gateway::http_registration::REGISTRY_SOURCE_METADATA_KEY.to_string(),
        crate::gateway::http_registration::SOURCE_MDNS.to_string(),
    );
    mdns_entry.metadata.insert(
        crate::gateway::http_registration::MCP_URL_METADATA_KEY.to_string(),
        "http://192.168.1.20:8765/mcp".to_string(),
    );
    gs.mdns_instance_registry.write().upsert(
        mdns_entry,
        "maya._dcc-mcp._tcp.local.".to_string(),
        Duration::from_secs(30),
        now,
    );

    {
        let mut http_registry = gs.http_instance_registry.write();
        http_registry
            .register(
                crate::gateway::http_registration::HttpInstanceRegistrationRequest {
                    instance_id: instance_id.to_string(),
                    dcc_type: "maya".to_string(),
                    mcp_url: "http://remote.example:28765/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: Some("2.0.0".to_string()),
                    scene: Some("scene.ma".to_string()),
                    ttl_secs: None,
                },
                now,
            )
            .unwrap();
    }

    let registry = &registry;
    let live = gs.live_instances(registry);
    assert_eq!(live.len(), 1);
    let row = gs.instance_json(&live[0]);
    assert_eq!(row["source"], "http");
    assert_eq!(row["mcp_url"], "http://remote.example:28765/mcp");
    assert_eq!(
        row["gateway"]["registration_refresh_mode"],
        "http_ttl_heartbeat"
    );
}

#[tokio::test]
async fn live_instances_merges_file_mdns_relay_and_http_in_priority_order() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let gs = test_gateway_state(registry.clone());
    let http_id = uuid::Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap();
    let relay_id = uuid::Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap();
    let file_id = uuid::Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap();
    let mdns_id = uuid::Uuid::parse_str("44444444-4444-4444-8444-444444444444").unwrap();
    let now = std::time::SystemTime::now();

    {
        let r = &registry;
        let mut stale_file_shadow = ServiceEntry::new("maya", "127.0.0.1", 1001);
        stale_file_shadow.instance_id = http_id;
        r.register(stale_file_shadow).unwrap();
        let mut file_only = ServiceEntry::new("houdini", "127.0.0.1", 1003);
        file_only.instance_id = file_id;
        r.register(file_only).unwrap();
    }

    let mut mdns_shadow = ServiceEntry::new("maya", "192.168.1.20", 8765);
    mdns_shadow.instance_id = relay_id;
    mdns_shadow.metadata.insert(
        crate::gateway::http_registration::REGISTRY_SOURCE_METADATA_KEY.to_string(),
        crate::gateway::http_registration::SOURCE_MDNS.to_string(),
    );
    gs.mdns_instance_registry.write().upsert(
        mdns_shadow,
        "maya._dcc-mcp._tcp.local.".to_string(),
        Duration::from_secs(30),
        now,
    );
    let mut mdns_only = ServiceEntry::new("photoshop", "192.168.1.30", 8766);
    mdns_only.instance_id = mdns_id;
    mdns_only.metadata.insert(
        crate::gateway::http_registration::REGISTRY_SOURCE_METADATA_KEY.to_string(),
        crate::gateway::http_registration::SOURCE_MDNS.to_string(),
    );
    gs.mdns_instance_registry.write().upsert(
        mdns_only,
        "photoshop._dcc-mcp._tcp.local.".to_string(),
        Duration::from_secs(30),
        now,
    );

    let mut relay_entry = ServiceEntry::new("maya", "relay.example", 443);
    relay_entry.instance_id = relay_id;
    relay_entry.metadata.insert(
        crate::gateway::http_registration::REGISTRY_SOURCE_METADATA_KEY.to_string(),
        crate::gateway::http_registration::SOURCE_RELAY.to_string(),
    );
    relay_entry.metadata.insert(
        crate::gateway::http_registration::MCP_URL_METADATA_KEY.to_string(),
        "https://relay.example/tunnel/tun1/mcp".to_string(),
    );
    relay_entry.extras.insert(
        "source_meta".to_string(),
        serde_json::json!({
            "source": "relay",
            "tunnel_id": "tun1",
            "relay_admin_url": "http://relay-admin"
        }),
    );
    gs.relay_instance_registry.write().upsert(
        "http://relay-admin".to_string(),
        "tun1".to_string(),
        relay_entry,
        Duration::from_secs(30),
        now,
    );

    gs.http_instance_registry
        .write()
        .register(
            crate::gateway::http_registration::HttpInstanceRegistrationRequest {
                instance_id: http_id.to_string(),
                dcc_type: "maya".to_string(),
                mcp_url: "http://remote.example:28765/mcp".to_string(),
                capabilities_fingerprint: None,
                adapter_version: None,
                scene: None,
                ttl_secs: None,
            },
            now,
        )
        .unwrap();

    let registry = &registry;
    let live = gs.live_instances(registry);
    let sources: Vec<_> = live
        .iter()
        .map(|entry| crate::gateway::http_registration::entry_registry_source(entry).to_string())
        .collect();
    assert_eq!(sources, vec!["file", "mdns", "relay", "http"]);
    assert_eq!(
        live[1].instance_id, mdns_id,
        "mDNS row must remain routable"
    );
    assert_eq!(live[2].instance_id, relay_id, "relay must shadow mDNS");
    assert_eq!(live[3].instance_id, http_id, "HTTP must shadow file/mDNS");

    let rows: Vec<_> = live.iter().map(|entry| gs.instance_json(entry)).collect();
    assert_eq!(
        rows[0]["gateway"]["registration_refresh_mode"],
        "file_registry_heartbeat"
    );
    assert_eq!(
        rows[1]["gateway"]["registration_refresh_mode"],
        "mdns_discovery"
    );
    assert_eq!(
        rows[2]["gateway"]["registration_refresh_mode"],
        "relay_poll"
    );
    assert_eq!(
        rows[3]["gateway"]["registration_refresh_mode"],
        "http_ttl_heartbeat"
    );

    let counts = crate::gateway::state::instance_source_counts(&rows);
    assert_eq!(counts["file"], 1);
    assert_eq!(counts["mdns"], 1);
    assert_eq!(counts["relay"], 1);
    assert_eq!(counts["http"], 1);

    let relay_row = &rows[2];
    assert_eq!(relay_row["instance_short"], "22222222");
    assert_eq!(relay_row["source"], "relay");
    assert_eq!(relay_row["source_meta"]["tunnel_id"], "tun1");
    assert_eq!(
        relay_row["mcp_url"],
        "https://relay.example/tunnel/tun1/mcp"
    );
}

/// Regression test for issue #419: when the gateway process is also a
/// DCC instance (e.g. Maya that won the gateway election), its own
/// plain-instance row must be hidden from `live_instances` so the
/// facade does not fan `tools/list` / `tools/call` back into itself.
#[tokio::test]
async fn test_live_instances_excludes_gateway_self_row() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        // The sentinel + the gateway's own DCC row share host/port.
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.version = Some(env!("CARGO_PKG_VERSION").into());
        r.register(sentinel).unwrap();

        // Self DCC row — same host/port as the gateway facade.
        let maya_self = ServiceEntry::new("maya", "127.0.0.1", 9765);
        r.register(maya_self).unwrap();

        // A second Maya instance on a different port — must survive.
        let maya_other = ServiceEntry::new("maya", "127.0.0.1", 18812);
        r.register(maya_other).unwrap();
    }

    let gs = test_gateway_state_with_own(registry.clone(), "127.0.0.1", 9765);
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(
        live.len(),
        1,
        "only the non-self maya row should remain; got {live:#?}"
    );
    assert_eq!(live[0].port, 18812);
}

/// Regression test for issue #419: `localhost` / `::1` / `0.0.0.0` must
/// all normalise to the same address so that a gateway bound on
/// `127.0.0.1` still filters out a self-row advertised as `localhost`
/// (DCC adapters vary in how they populate `ServiceEntry::host`).
#[tokio::test]
async fn test_live_instances_self_row_localhost_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        // Self row advertised as "localhost" — must still be filtered
        // when the gateway is bound to 127.0.0.1.
        let maya_self = ServiceEntry::new("maya", "localhost", 9765);
        r.register(maya_self).unwrap();
    }

    let gs = test_gateway_state_with_own(registry.clone(), "127.0.0.1", 9765);
    let live = gs.live_instances(registry.as_ref());
    assert!(
        live.is_empty(),
        "self row with localhost alias must be filtered; got {live:#?}"
    );
}

/// Issue #940: `ServiceStatus::Stale` is an immediate routing veto even
/// before the heartbeat crosses `stale_timeout`.
#[tokio::test]
async fn test_live_instances_excludes_status_stale_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut stale = ServiceEntry::new("maya", "127.0.0.1", 18812);
        stale.status = ServiceStatus::Stale;
        r.register(stale).unwrap();

        let photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 18813);
        r.register(photoshop).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(live.len(), 1, "only the non-stale row should remain");
    assert_eq!(live[0].dcc_type, "photoshop");
}

#[tokio::test]
async fn test_live_instances_excludes_unroutable_statuses_from_liveness_view() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        for (dcc, status, port) in [
            ("maya", ServiceStatus::Booting, 18812),
            ("blender", ServiceStatus::Unreachable, 18813),
            ("houdini", ServiceStatus::ShuttingDown, 18814),
            ("photoshop", ServiceStatus::Stale, 18815),
        ] {
            let mut entry = ServiceEntry::new(dcc, "127.0.0.1", port);
            entry.status = status;
            r.register(entry).unwrap();
        }
        r.register(ServiceEntry::new("zbrush", "127.0.0.1", 18816))
            .unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(live.len(), 1, "only the routable row should remain");
    assert_eq!(live[0].dcc_type, "zbrush");
}

#[tokio::test]
async fn test_live_instances_prefers_sidecar_for_same_dcc_pid() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut in_process = ServiceEntry::new("maya", "127.0.0.1", 18812).with_pid(4242);
        in_process.version = Some("2026".into());
        r.register(in_process).unwrap();

        let mut sidecar = ServiceEntry::new("maya", "127.0.0.1", 28812)
            .with_pid(31337)
            .with_host_pid(4242);
        sidecar.adapter_version = Some("0.3.3".into());
        sidecar
            .metadata
            .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
        r.register(sidecar).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let live = gs.live_instances(registry.as_ref());

    assert_eq!(live.len(), 1, "sidecar should replace same-pid adapter row");
    assert_eq!(live[0].port, 28812);
    assert_eq!(
        live[0].metadata.get("dcc_mcp_role").map(String::as_str),
        Some("per-dcc-sidecar")
    );
}

#[test]
fn test_entry_json_exposes_lifecycle_metadata_for_admin() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 28812)
        .with_pid(31337)
        .with_host_pid(4242);
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry.metadata.insert("sidecar_pid".into(), "31337".into());
    entry.metadata.insert(
        "restart_command".into(),
        "rez-env dcc_mcp_maya -- maya-sidecar".into(),
    );
    entry.metadata.insert(
        "install_root".into(),
        "C:\\rez\\packages\\dcc_mcp_maya".into(),
    );
    entry
        .metadata
        .insert("owner".into(), "release-smoke-test".into());
    entry.metadata.insert("session".into(), "test".into());
    entry
        .metadata
        .insert("dcc_mcp_instance_type".into(), "gui".into());
    entry.metadata.insert(
        "safe_stop_url".into(),
        "http://127.0.0.1:19000/safe-stop".into(),
    );

    let row = entry_to_json(&entry, Duration::from_secs(30), None);

    assert_eq!(row["lifecycle"]["role"], "per-dcc-sidecar");
    assert_eq!(row["lifecycle"]["owner"], "release-smoke-test");
    assert_eq!(row["lifecycle"]["session"], "test");
    assert_eq!(row["lifecycle"]["service_pid"], 31337);
    assert_eq!(row["lifecycle"]["host_pid"], 4242);
    assert_eq!(row["lifecycle"]["dcc_pid"], 4242);
    assert_eq!(row["lifecycle"]["host_bound"], true);
    assert_eq!(row["lifecycle"]["instance_type"], "gui");
    assert_eq!(row["lifecycle"]["sidecar_pid"], 31337);
    assert_eq!(row["lifecycle"]["supports_safe_stop"], true);
    assert_eq!(
        row["lifecycle"]["safe_stop_url"],
        "http://127.0.0.1:19000/safe-stop"
    );
    assert_eq!(row["lifecycle"]["restartable"], true);
    assert_eq!(
        row["lifecycle"]["restart_command"],
        "rez-env dcc_mcp_maya -- maya-sidecar"
    );
}

#[test]
fn test_entry_json_exposes_gateway_recovery_metadata() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 28812).with_pid(4242);
    entry
        .metadata
        .insert("gateway_runtime_mode".into(), "daemon-backed".into());
    entry
        .metadata
        .insert("gateway_guardian_enabled".into(), "true".into());

    let row = entry_to_json(&entry, Duration::from_secs(30), None);

    assert_eq!(row["gateway"]["runtime_mode"], "daemon-backed");
    assert_eq!(row["gateway"]["guardian_enabled"], true);
    assert_eq!(row["gateway"]["recovery_driver"], "daemon_guardian");
    assert_eq!(
        row["gateway"]["registration_refresh_mode"],
        "file_registry_heartbeat"
    );

    entry
        .metadata
        .insert("gateway_runtime_mode".into(), "embedded-fallback".into());
    entry
        .metadata
        .insert("gateway_guardian_enabled".into(), "false".into());
    let row = entry_to_json(&entry, Duration::from_secs(30), None);
    assert_eq!(row["gateway"]["recovery_driver"], "embedded_election");
}

#[test]
fn registered_adapter_with_failed_readiness_probe_is_not_dispatchable() {
    // #3119: a registered, process-alive adapter whose readiness endpoint is
    // unreachable must not be presented as dispatchable, and the probe reason
    // must be exposed separately from the declared dispatch status.
    let mut entry = ServiceEntry::new("painter", "127.0.0.1", 28812).with_pid(4242);
    entry.status = ServiceStatus::Available;
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:28812/mcp".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());

    let diag = InstanceDiagnostics {
        probe_failure: Some(ProbeFailure {
            kind: "unreachable".to_string(),
            message: "GET http://127.0.0.1:28812/v1/readyz failed: connection refused".to_string(),
            probed_url: "http://127.0.0.1:28812/v1/readyz".to_string(),
        }),
        ..Default::default()
    };

    let row = entry_to_json(&entry, Duration::from_secs(30), Some(&diag));
    assert_eq!(row["status"], "available", "registration stays distinct");
    assert_eq!(
        row["dispatch"]["status"], "ready",
        "declared claim is preserved"
    );
    assert_eq!(
        row["dispatch"]["ready"], false,
        "not usable while probe is red"
    );
    assert_eq!(row["dispatch"]["readiness_status"], "not_ready");
    assert!(
        row["dispatch"]["readiness_reason"]
            .as_str()
            .is_some_and(|r| r.contains("connection refused"))
    );
    assert_eq!(row["host_execution"]["status"], "unknown");
}

#[test]
fn registered_adapter_becomes_dispatchable_again_after_readiness_recovers() {
    // #3119: the same adapter must flip back into the usable set once the
    // readiness probe reports green again, with no registry mutation.
    let mut entry = ServiceEntry::new("painter", "127.0.0.1", 28812).with_pid(4242);
    entry.status = ServiceStatus::Available;
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:28812/mcp".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());

    let diag = InstanceDiagnostics {
        readiness: Some(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: true,
            main_thread_executor: true,
        }),
        ..Default::default()
    };
    let row = entry_to_json(&entry, Duration::from_secs(30), Some(&diag));
    assert_eq!(row["dispatch"]["ready"], true);
    assert_eq!(row["dispatch"]["readiness_status"], "ready");
    assert_eq!(row["host_execution"]["status"], "ready");
}

#[test]
fn test_entry_json_exposes_dispatch_contract_for_sidecars() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 28812).with_pid(4242);
    entry.status = ServiceStatus::Available;
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:28812/mcp".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());
    entry
        .metadata
        .insert("dispatch_ready_at_unix".into(), "1800000000".into());
    entry
        .metadata
        .insert("host_rpc_uri".into(), "commandport://127.0.0.1:6000".into());
    entry
        .metadata
        .insert("host_rpc_scheme".into(), "commandport".into());

    let row = entry_to_json(&entry, Duration::from_secs(30), None);

    assert_eq!(row["dispatch"]["reported"], true);
    assert_eq!(row["dispatch"]["status"], "ready");
    assert_eq!(row["dispatch"]["ready"], true);
    assert_eq!(row["dispatch"]["ready_at_unix"], "1800000000");
    assert_eq!(
        row["dispatch"]["host_rpc_uri"],
        "commandport://127.0.0.1:6000"
    );
    assert_eq!(row["dispatch"]["host_rpc_scheme"], "commandport");
}

#[test]
fn test_entry_json_distinguishes_registered_unavailable_sidecar() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 28812).with_pid(4242);
    entry.status = ServiceStatus::Booting;
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:28812/mcp".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "unavailable".into());
    entry
        .metadata
        .insert("failure_stage".into(), "host-rpc-connect".into());
    entry
        .metadata
        .insert("failure_reason".into(), "host-rpc connect failed".into());

    let row = entry_to_json(&entry, Duration::from_secs(30), None);

    assert_eq!(row["status"], "booting");
    assert_eq!(row["dispatch"]["reported"], true);
    assert_eq!(row["dispatch"]["status"], "unavailable");
    assert_eq!(row["dispatch"]["ready"], false);
    assert_eq!(row["dispatch"]["failure_stage"], "host-rpc-connect");
    assert_eq!(row["dispatch"]["failure_reason"], "host-rpc connect failed");
}

#[test]
fn test_entry_json_marks_dispatch_not_reported_for_in_process_servers() {
    let entry = ServiceEntry::new("houdini", "127.0.0.1", 18812).with_pid(4242);

    let row = entry_to_json(&entry, Duration::from_secs(30), None);

    assert_eq!(row["dispatch"]["reported"], false);
    assert_eq!(row["dispatch"]["status"], "not_reported");
    assert!(row["dispatch"]["ready"].is_null());
}

#[tokio::test]
async fn test_instance_json_reports_ui_control_availability_from_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut entry = ServiceEntry::new("python", "127.0.0.1", 18812);
    entry.instance_id = uuid::Uuid::parse_str("aaaaaaaa-0000-0000-0000-000000000001").unwrap();
    {
        let r = &registry;
        r.register(entry.clone()).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let record = crate::gateway::capability::CapabilityRecord::new(
        crate::gateway::capability::tool_slug("python", &entry.instance_id, "ui_control__snapshot"),
        "ui_control__snapshot".into(),
        "ui_control__snapshot".into(),
        Some("ui-control".into()),
        "Capture UI Control snapshot",
        vec!["ui-control".into()],
        "python".into(),
        entry.instance_id,
        true,
        true,
        None,
    );
    gs.capability_index.upsert_instance(
        entry.instance_id,
        vec![record],
        crate::gateway::capability::InstanceFingerprint(1),
    );

    let row = gs.instance_json(&entry);

    assert_eq!(row["diagnostics"]["ui_control"]["status"], "available");
    assert_eq!(
        row["diagnostics"]["ui_control"]["tools"][0],
        "ui_control__snapshot"
    );
}

#[tokio::test]
async fn test_instance_json_projects_indexed_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut entry = ServiceEntry::new("houdini", "127.0.0.1", 18812);
    entry.instance_id = uuid::Uuid::parse_str("bbbbbbbb-0000-0000-0000-000000000001").unwrap();
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:18812/mcp".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());
    {
        let r = &registry;
        r.register(entry.clone()).unwrap();
    }
    let gs = test_gateway_state(registry.clone());
    let make_record = |tool: &str, skill: &str, loaded: bool| {
        crate::gateway::capability::CapabilityRecord::new(
            crate::gateway::capability::tool_slug(&entry.dcc_type, &entry.instance_id, tool),
            tool.into(),
            tool.into(),
            Some(skill.into()),
            tool.into(),
            vec![],
            entry.dcc_type.clone(),
            entry.instance_id,
            true,
            loaded,
            None,
        )
    };
    gs.capability_index.upsert_instance(
        entry.instance_id,
        vec![
            make_record("run_python_file", "houdini-automation", true),
            make_record("save_hip", "houdini-automation", true),
            make_record("render_rop", "houdini-render", false),
        ],
        crate::gateway::capability::InstanceFingerprint(1),
    );

    let row = gs.instance_json(&entry);

    assert_eq!(row["dispatch"]["ready"], true);
    assert_eq!(row["dispatch_ready"], true);
    assert_eq!(row["transport"]["ready"], true);
    assert_eq!(
        row["capabilities"]["loaded_skills"],
        json!(["houdini-automation"])
    );
    assert_eq!(row["capabilities"]["loaded_skill_count"], 1);
    assert_eq!(row["capabilities"]["tool_count"], 2);
    assert_eq!(row["capabilities"]["source"], "capability_index");
}

#[test]
fn test_verbose_row_derives_endpoint_and_transport_readiness_for_busy_entry() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 28812);
    entry.status = ServiceStatus::Busy;
    entry.metadata.insert("mcp_url".into(), "   ".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());

    let gs = test_gateway_state(registry);
    let row = gs.instance_json(&entry);

    assert_eq!(row["mcp_url"], "http://127.0.0.1:28812/mcp");
    assert_eq!(row["status"], "busy");
    assert_eq!(row["dispatch"]["ready"], true);
    assert_eq!(row["dispatch_ready"], true);
    assert_eq!(row["transport"]["ready"], true);
    assert_eq!(row["transport"]["has_endpoint"], true);
}

#[tokio::test]
async fn test_instance_json_reports_ui_control_disabled_by_policy() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut entry = ServiceEntry::new("photoshop", "127.0.0.1", 18812);
    entry
        .metadata
        .insert("ui_control.status".into(), "disabled".into());
    entry.metadata.insert(
        "ui_control.reason".into(),
        "adapter policy denied UI automation".into(),
    );
    {
        let r = &registry;
        r.register(entry.clone()).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let row = gs.instance_json(&entry);

    assert_eq!(
        row["diagnostics"]["ui_control"]["status"],
        "disabled_by_policy"
    );
    assert_eq!(
        row["diagnostics"]["ui_control"]["reason"],
        "adapter policy denied UI automation"
    );
}

#[tokio::test]
async fn test_live_instances_stale_sidecar_does_not_hide_live_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let in_process = ServiceEntry::new("maya", "127.0.0.1", 18812).with_pid(4242);
        r.register(in_process).unwrap();

        let mut sidecar = ServiceEntry::new("maya", "127.0.0.1", 28812).with_pid(4242);
        sidecar.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(600);
        sidecar
            .metadata
            .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
        r.register(sidecar).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let live = gs.live_instances(registry.as_ref());

    assert_eq!(
        live.len(),
        1,
        "stale sidecar must not mask a live in-process adapter"
    );
    assert_eq!(live[0].port, 18812);
    assert!(!live[0].metadata.contains_key("dcc_mcp_role"));
}

#[tokio::test]
async fn test_resolve_instance_accepts_short_and_unique_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let instance_id = uuid::Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();

    {
        let r = &registry;
        let mut maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
        maya.instance_id = instance_id;
        r.register(maya).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let reg = &registry;
    assert_eq!(
        gs.resolve_instance(reg, Some("abcdef01"), None)
            .unwrap()
            .instance_id,
        instance_id
    );
    assert_eq!(
        gs.resolve_instance(reg, Some("abcd"), Some("maya"))
            .unwrap()
            .instance_id,
        instance_id
    );
}

#[tokio::test]
async fn test_resolve_instance_rejects_short_and_ambiguous_prefixes() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut a = ServiceEntry::new("maya", "127.0.0.1", 18812);
        a.instance_id = uuid::Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
        r.register(a).unwrap();
        let mut b = ServiceEntry::new("maya", "127.0.0.1", 18813);
        b.instance_id = uuid::Uuid::parse_str("abcdef9923456789abcdef0123456789").unwrap();
        r.register(b).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let reg = &registry;
    let too_short = gs.resolve_instance(reg, Some("ab"), None).unwrap_err();
    assert!(matches!(
        too_short,
        ResolveInstanceError::PrefixTooShort { .. }
    ));
    let ambiguous = gs.resolve_instance(reg, Some("abcdef"), None).unwrap_err();
    assert!(matches!(
        ambiguous,
        ResolveInstanceError::MultipleMatches { .. }
    ));
}

/// Issue #555: instances with `dcc_type == "unknown"` must be hidden from
/// `live_instances` when `allow_unknown_tools` is `false` (the default).
#[tokio::test]
async fn test_live_instances_hides_unknown_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let unknown = ServiceEntry::new("unknown", "127.0.0.1", 18812);
        r.register(unknown).unwrap();

        let maya = ServiceEntry::new("maya", "127.0.0.1", 18813);
        r.register(maya).unwrap();
    }

    let gs = test_gateway_state_with_own_and_unknown(registry.clone(), "127.0.0.1", 9765, false);
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(live.len(), 1, "only the maya row should be returned");
    assert_eq!(live[0].dcc_type, "maya");
    assert!(
        !live
            .iter()
            .any(|e| e.dcc_type.eq_ignore_ascii_case("unknown")),
        "unknown dcc_type must be filtered when allow_unknown_tools is false"
    );
}

/// Issue #555: when `allow_unknown_tools` is `true`, unknown instances
/// survive the filter.
#[tokio::test]
async fn test_live_instances_shows_unknown_when_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let unknown = ServiceEntry::new("unknown", "127.0.0.1", 18812);
        r.register(unknown).unwrap();

        let maya = ServiceEntry::new("maya", "127.0.0.1", 18813);
        r.register(maya).unwrap();
    }

    let gs = test_gateway_state_with_own_and_unknown(registry.clone(), "127.0.0.1", 9765, true);
    let live = gs.live_instances(registry.as_ref());
    assert_eq!(live.len(), 2, "both rows should be returned when allowed");
    assert!(
        live.iter()
            .any(|e| e.dcc_type.eq_ignore_ascii_case("unknown")),
        "unknown dcc_type must be present when allow_unknown_tools is true"
    );
}

/// Issue maya#138: `all_instances` keeps stale and `unknown` rows
/// (dropping only the gateway sentinel and the gateway's own
/// self-row) so the operator-facing `list_dcc_instances` tool can
/// surface a complete picture of the registry directory.
#[tokio::test]
async fn test_all_instances_keeps_stale_and_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        // The bookkeeping sentinel — must always be filtered.
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.version = Some("0.14.18".into());
        r.register(sentinel).unwrap();

        // The standalone server's "unknown" row — kept by all_instances
        // so operators can see why connect_to_dcc cannot route to it.
        let unknown = ServiceEntry::new("unknown", "127.0.0.1", 18900);
        r.register(unknown).unwrap();

        // A live Maya plugin.
        let maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
        r.register(maya).unwrap();

        // A stale Maya plugin (heartbeat 10 minutes ago).
        let mut stale = ServiceEntry::new("maya", "127.0.0.1", 18813);
        stale.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(600);
        r.register(stale).unwrap();
    }

    let gs = test_gateway_state_with_own_and_unknown(registry.clone(), "127.0.0.1", 9765, false);
    let all = gs.all_instances(registry.as_ref());

    assert_eq!(
        all.len(),
        3,
        "expected unknown + live maya + stale maya, got {all:?}"
    );
    assert!(
        !all.iter().any(|e| e.dcc_type == GATEWAY_SENTINEL_DCC_TYPE),
        "gateway sentinel must always be filtered from operator output"
    );
    assert!(
        all.iter().any(|e| e.dcc_type == "unknown"),
        "unknown row must be retained even when allow_unknown_tools is false"
    );
    assert!(
        all.iter().any(|e| e.is_stale(gs.stale_timeout)),
        "stale row must be retained for diagnostics"
    );
}

/// Issue maya#138: `entry_to_json` reports `status: "stale"` once a
/// row has aged past `stale_timeout`, regardless of the original
/// `ServiceStatus`, so callers can branch without a separate field.
#[test]
fn test_entry_to_json_status_stale_for_aged_row() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18812);
    e.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(600);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    assert_eq!(json["status"].as_str(), Some("stale"));
    assert_eq!(json["stale"].as_bool(), Some(true));
}

#[test]
fn test_entry_to_json_status_stale_for_marked_row() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18812);
    e.status = ServiceStatus::Stale;
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    assert_eq!(json["status"].as_str(), Some("stale"));
    assert_eq!(json["stale"].as_bool(), Some(true));
    assert_eq!(json["pool"]["available"].as_bool(), Some(false));
}

/// RFC-0007 §3.2: an envelope-stamped row must expose launch_id / parent_pid
/// / role / started_at through `entry_to_json`, which backs
/// `GET /admin/api/instances` and `gateway://instances`.
#[test]
fn test_entry_to_json_projects_identity_envelope() {
    let started_at = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_712_345_600);
    let e = ServiceEntry::new("maya", "127.0.0.1", 18812)
        .with_launch_id("launch-7f3c")
        .with_parent_pid(4242)
        .with_role("host")
        .with_started_at(started_at);

    let json = entry_to_json(&e, Duration::from_secs(30), None);
    assert_eq!(json["launch_id"].as_str(), Some("launch-7f3c"));
    assert_eq!(json["parent_pid"].as_u64(), Some(4242));
    assert_eq!(json["role"].as_str(), Some("host"));
    assert_eq!(json["started_at"].as_u64(), Some(1_712_345_600));
}

/// Rows from adapters that predate the envelope keep `null` identity fields
/// rather than gaining keys or being dropped from the projection.
#[test]
fn test_entry_to_json_nulls_identity_envelope_when_unstamped() {
    let e = ServiceEntry::new("photoshop", "127.0.0.1", 18813);

    let json = entry_to_json(&e, Duration::from_secs(30), None);
    for key in ["launch_id", "parent_pid", "role", "started_at"] {
        assert!(json[key].is_null(), "{key} must be null, got {}", json[key]);
    }
}

#[test]
fn test_entry_to_json_includes_pool_state() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18812).with_capacity(2);
    e.acquire_lease(
        "workflow-1",
        Some("job-1".to_string()),
        Some(std::time::SystemTime::now() + Duration::from_secs(60)),
    );

    let json = entry_to_json(&e, Duration::from_secs(30), None);

    assert_eq!(json["status"].as_str(), Some("busy"));
    assert_eq!(json["pool"]["capacity"].as_u64(), Some(2));
    assert_eq!(json["pool"]["lease_owner"].as_str(), Some("workflow-1"));
    assert_eq!(json["pool"]["current_job_id"].as_str(), Some("job-1"));
    assert_eq!(json["pool"]["available"].as_bool(), Some(false));
    assert!(json["pool"]["lease_expires_at"].as_u64().is_some());
}

// ── host_execution summary (issue #1331) ──────────────────────────────

#[test]
fn test_entry_to_json_host_execution_unknown_without_diagnostics() {
    let e = ServiceEntry::new("maya", "127.0.0.1", 18813);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    assert_eq!(json["host_execution"]["status"].as_str(), Some("unknown"));
    assert_eq!(
        json["host_execution"]["missing_bits"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
}

#[test]
fn test_entry_to_json_host_execution_ready_when_probe_green() {
    use crate::gateway::instance_diagnostics::InstanceDiagnostics;
    use dcc_mcp_skill_rest::ReadinessReport;

    let e = ServiceEntry::new("maya", "127.0.0.1", 18814);
    let diag = InstanceDiagnostics {
        readiness: Some(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: true,
            main_thread_executor: true,
        }),
        ..Default::default()
    };
    let json = entry_to_json(&e, Duration::from_secs(30), Some(&diag));
    assert_eq!(json["host_execution"]["status"].as_str(), Some("ready"));
}

#[test]
fn test_entry_to_json_host_execution_not_ready_lists_missing_bits() {
    use crate::gateway::instance_diagnostics::InstanceDiagnostics;
    use dcc_mcp_skill_rest::ReadinessReport;

    let e = ServiceEntry::new("maya", "127.0.0.1", 18815);
    let diag = InstanceDiagnostics {
        readiness: Some(ReadinessReport {
            process: true,
            dcc: false,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: false,
            main_thread_executor: true,
        }),
        ..Default::default()
    };
    let json = entry_to_json(&e, Duration::from_secs(30), Some(&diag));
    assert_eq!(json["host_execution"]["status"].as_str(), Some("not_ready"));
    let missing: Vec<&str> = json["host_execution"]["missing_bits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(missing, vec!["dcc", "host_execution_bridge"]);
}

// ── display_id (RFC #998 Addendum B) ───────────────────────────────────

/// `gateway://instances` carries the derived `{dcc}@{version}-{short8}`
/// label so MCP clients can render a single human-readable
/// disambiguation hint instead of stitching three fields together.
/// The full `instance_id` UUID stays the canonical machine handle and
/// is unaffected.
#[test]
fn test_entry_to_json_includes_display_id_with_version() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18812);
    e.version = Some("2026".to_string());
    let json = entry_to_json(&e, Duration::from_secs(30), None);

    let display = json["display_id"]
        .as_str()
        .expect("display_id must be present in entry_to_json output");
    assert!(
        display.starts_with("maya@2026-"),
        "display_id should start with dcc@version-, got {display}"
    );
    // The full UUID is still surfaced verbatim for machine paths.
    assert_eq!(
        json["instance_id"].as_str().unwrap(),
        e.instance_id.to_string()
    );
}

#[test]
fn test_entry_to_json_display_id_falls_back_to_unknown_version() {
    let mut e = ServiceEntry::new("figma", "127.0.0.1", 8765);
    e.version = None;
    let json = entry_to_json(&e, Duration::from_secs(30), None);

    let display = json["display_id"]
        .as_str()
        .expect("display_id must be present even when version is None");
    assert!(
        display.starts_with("figma@unknown-"),
        "display_id should fall back to 'unknown' when version is None, got {display}"
    );
}

// ── Issue #719: read_alive_instances ───────────────────────────────────

/// A row whose PID points at a live process survives the prune; a row
/// whose owning process has exited (simulated by dropping a separate
/// `FileRegistry` handle) is evicted — even if its heartbeat was
/// freshly written. Dead rows also disappear from the on-disk
/// `services.json`, not just from the returned slice.
#[tokio::test]
async fn test_read_alive_instances_prunes_dead_pid() {
    let dir = tempfile::tempdir().unwrap();

    // Reader handle represents the gateway process — keeps the
    // `live` row's sentinel lock held for the duration of the test.
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    let live_id;
    {
        let r = &registry;
        let mut live = ServiceEntry::new("maya", "127.0.0.1", 18812);
        live.pid = Some(std::process::id());
        live_id = live.instance_id;
        r.register(live).unwrap();
    }

    // Separate "writer" handle simulates a crashed DCC process: it
    // registers a row, then its `FileRegistry` is dropped which
    // releases the sentinel lock and leaves a ghost row on disk
    // for the reader handle to find.
    let dead_id = {
        let writer = FileRegistry::new(dir.path()).unwrap();
        let mut dead = ServiceEntry::new("blender", "127.0.0.1", 18813);
        dead.pid = Some(u32::MAX - 1);
        let dead_id = dead.instance_id;
        writer.register(dead).unwrap();
        dead_id
        // `writer` dropped here → its sentinel lock is released.
    };

    // On Windows the filesystem mtime granularity can be ~100ms or coarser.
    // If the reader's flush and the writer's flush land within the same
    // mtime quantum, `reload_if_stale()` will skip the reload because it
    // sees the same mtime it cached. A short sleep ensures the next
    // `read_alive` triggers a fresh reload.
    #[cfg(windows)]
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    let gs = test_gateway_state(registry.clone());
    let (alive, evicted) = gs
        .read_alive_instances(registry.as_ref())
        .expect("read_alive_instances must succeed");

    assert_eq!(evicted, 1, "exactly one dead row must be evicted");
    assert_eq!(alive.len(), 1, "only the live row survives");
    assert_eq!(alive[0].instance_id, live_id);
    assert_ne!(alive[0].instance_id, dead_id);

    // The dead row must also be gone from services.json — not just
    // filtered out of the returned slice.
    let raw = gs.all_instances(registry.as_ref());
    assert!(
        raw.iter().all(|e| e.instance_id != dead_id),
        "dead row must be purged from the on-disk registry after read_alive_instances",
    );
}

/// Fail-open guard (#227): a row without a `pid` is assumed alive and
/// must survive the prune — older registrations predate the pid field.
#[tokio::test]
async fn test_read_alive_instances_keeps_rows_without_pid() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        // `ServiceEntry::new` defaults pid to the current process; null
        // it out to simulate a legacy registration that predates the
        // pid field.
        let mut legacy = ServiceEntry::new("photoshop", "127.0.0.1", 18814);
        legacy.pid = None;
        r.register(legacy).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let (alive, evicted) = gs
        .read_alive_instances(registry.as_ref())
        .expect("read_alive_instances must succeed");

    assert_eq!(evicted, 0);
    assert_eq!(alive.len(), 1, "pid-less rows must survive (#227 contract)");
    assert_eq!(alive[0].dcc_type, "photoshop");
    assert!(
        alive[0].pid.is_none(),
        "pid must remain null after read_alive"
    );
}

/// Regression guard for maya#138 and #419: the PID-pruned path must
/// still filter out the bookkeeping `__gateway__` sentinel and the
/// gateway's own self-row. Otherwise a gateway that crashed and
/// re-bound would briefly expose its own sentinel to agents.
#[tokio::test]
async fn test_read_alive_instances_filters_sentinel_and_self() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;

        // Sentinel row — carries the current pid (looks alive) but
        // must still be excluded.
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.pid = Some(std::process::id());
        r.register(sentinel).unwrap();

        // Gateway's own plain-instance row (same host/port as the
        // facade under test).
        let mut self_row = ServiceEntry::new("maya", "127.0.0.1", 9765);
        self_row.pid = Some(std::process::id());
        r.register(self_row).unwrap();

        // A real, non-self Maya instance on another port — must
        // survive.
        let mut other = ServiceEntry::new("maya", "127.0.0.1", 18815);
        other.pid = Some(std::process::id());
        r.register(other).unwrap();
    }

    let gs = test_gateway_state_with_own(registry.clone(), "127.0.0.1", 9765);
    let (alive, evicted) = gs
        .read_alive_instances(registry.as_ref())
        .expect("read_alive_instances must succeed");

    assert_eq!(evicted, 0, "no rows were dead; nothing should be evicted");
    assert_eq!(
        alive.len(),
        1,
        "only the non-self non-sentinel maya row should remain; got {alive:#?}",
    );
    assert_eq!(alive[0].port, 18815);
    assert!(
        !alive
            .iter()
            .any(|e| e.dcc_type == GATEWAY_SENTINEL_DCC_TYPE),
        "sentinel must never appear in read_alive_instances output",
    );
}

#[tokio::test]
async fn gateway_instances_resource_lists_many_dcc_rows_without_gateway_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.version = Some(env!("CARGO_PKG_VERSION").into());
        r.register(sentinel).unwrap();

        for i in 0..10 {
            r.register(ServiceEntry::new("maya", "127.0.0.1", 18000 + i))
                .unwrap();
            r.register(ServiceEntry::new("houdini", "127.0.0.1", 18100 + i))
                .unwrap();
        }
    }

    let gs = test_gateway_state_with_own(registry.clone(), "127.0.0.1", 9765);
    let payload = crate::gateway::native_resources::instances::build_payload(
        &gs,
        &crate::gateway::native_resources::instances::Query::List {
            include_stale: true,
            include_dead: false,
            dcc_type: None,
            query: None,
            status: None,
            limit: 200,
            offset: 0,
            verbose: true,
        },
    )
    .await
    .expect("gateway://instances payload");

    assert_eq!(payload["total"], 20);
    assert_eq!(payload["by_source"]["file"], 20);
    let rows = payload["instances"].as_array().expect("instances array");
    assert_eq!(
        rows.iter()
            .filter(|row| row["dcc_type"] == serde_json::json!("maya"))
            .count(),
        10
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row["dcc_type"] == serde_json::json!("houdini"))
            .count(),
        10
    );
    assert!(
        rows.iter()
            .all(|row| row["dcc_type"] != serde_json::json!(GATEWAY_SENTINEL_DCC_TYPE)),
        "gateway://instances must expose only addressable DCC services"
    );
}

#[tokio::test]
async fn gateway_instances_resource_defaults_to_live_routable_rows() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        r.register(ServiceEntry::new("maya", "127.0.0.1", 18812))
            .unwrap();

        let mut unreal = ServiceEntry::new("unreal", "127.0.0.1", 18813);
        unreal.status = ServiceStatus::Unreachable;
        r.register(unreal).unwrap();

        let mut blender = ServiceEntry::new("blender", "127.0.0.1", 18814);
        blender.status = ServiceStatus::Booting;
        r.register(blender).unwrap();

        let mut houdini = ServiceEntry::new("houdini", "127.0.0.1", 18815);
        houdini.status = ServiceStatus::ShuttingDown;
        r.register(houdini).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let default_query = crate::gateway::native_resources::instances::parse(
        crate::gateway::native_resources::instances::ROOT_URI,
    )
    .expect("default gateway://instances query");
    let payload = crate::gateway::native_resources::instances::build_payload(&gs, &default_query)
        .await
        .expect("default gateway://instances payload");

    assert_eq!(payload["total"], 1);
    assert_eq!(payload["instances"][0]["dcc_type"], "maya");

    let diagnostics_query = crate::gateway::native_resources::instances::parse(
        "gateway://instances?include_stale=true",
    )
    .expect("diagnostic gateway://instances query");
    let diagnostics =
        crate::gateway::native_resources::instances::build_payload(&gs, &diagnostics_query)
            .await
            .expect("diagnostic gateway://instances payload");

    assert_eq!(
        diagnostics["total"], 4,
        "non-routable owner-alive rows remain available only through an explicit diagnostic view"
    );
}

#[tokio::test]
async fn gateway_instances_resource_rejects_ambiguous_instance_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut first = ServiceEntry::new("maya", "127.0.0.1", 18812);
        first.instance_id = uuid::Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
        r.register(first).unwrap();
        let mut second = ServiceEntry::new("houdini", "127.0.0.1", 18813);
        second.instance_id = uuid::Uuid::parse_str("abcdef9923456789abcdef0123456789").unwrap();
        r.register(second).unwrap();
    }

    let gs = test_gateway_state(registry.clone());
    let err = crate::gateway::native_resources::instances::build_payload(
        &gs,
        &crate::gateway::native_resources::instances::Query::Single {
            instance_id: "abcdef".to_string(),
        },
    )
    .await
    .expect_err("ambiguous resource prefix should be rejected");

    assert!(
        err.contains("multiple-instances-match"),
        "ambiguous prefix should produce the same resolver error as REST routing: {err}"
    );
}

// ── Sub-state view tests (issue #839) ──────────────────────────────────

/// The discovery view exposes exactly the subset a registry-facing
/// handler needs, and its liveness filter matches
/// [`GatewayState::live_instances`] byte-for-byte.
#[tokio::test]
async fn test_discovery_view_matches_gateway_state() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    {
        let r = &registry;
        let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
        sentinel.version = Some(env!("CARGO_PKG_VERSION").into());
        r.register(sentinel).unwrap();
        r.register(ServiceEntry::new("maya", "127.0.0.1", 18812))
            .unwrap();
    }

    let gs = test_gateway_state_with_own(registry.clone(), "127.0.0.1", 9765);
    let via_gs = gs.live_instances(registry.as_ref());
    let via_view = gs.discovery().live_instances(registry.as_ref());
    assert_eq!(via_gs.len(), via_view.len());
    assert_eq!(via_gs[0].dcc_type, via_view[0].dcc_type);
    assert_eq!(via_gs[0].port, via_view[0].port);

    // Discovery view holds exactly the agreed fields (SRP).
    let d = gs.discovery();
    assert_eq!(d.stale_timeout, gs.stale_timeout);
    assert_eq!(d.allow_unknown_tools, gs.allow_unknown_tools);
    assert_eq!(d.own_host, gs.own_host.as_str());
    assert_eq!(d.own_port, gs.own_port);
}

/// Each sub-state view exposes the documented responsibility and
/// nothing else — asserted via field-count sanity checks so growth of
/// the god object cannot silently leak back in.
#[tokio::test]
async fn test_sub_state_views_carry_only_their_responsibility() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let gs = test_gateway_state(registry);

    // Routing view — fields match the documented dispatch surface.
    let r = gs.routing();
    assert!(Arc::ptr_eq(r.resilience, &gs.resilience));
    assert_eq!(r.backend_timeout, gs.backend_timeout);
    assert_eq!(r.async_dispatch_timeout, gs.async_dispatch_timeout);
    assert_eq!(r.wait_terminal_timeout, gs.wait_terminal_timeout);

    // Events view — fields match the documented fan-out surface.
    let ev = gs.events();
    assert!(Arc::ptr_eq(ev.events_tx, &gs.events_tx));
    assert!(Arc::ptr_eq(
        ev.resource_subscriptions,
        &gs.resource_subscriptions
    ));
    assert!(Arc::ptr_eq(ev.capability_index, &gs.capability_index));
    assert!(Arc::ptr_eq(ev.event_log, &gs.event_log));

    // Server view — fields match the identity surface.
    let s = gs.server();
    assert_eq!(s.server_name, gs.server_name);
    assert_eq!(s.server_version, gs.server_version);
    assert!(Arc::ptr_eq(s.protocol_version, &gs.protocol_version));
    assert!(Arc::ptr_eq(s.yield_tx, &gs.yield_tx));
    assert_eq!(s.adapter_version, gs.adapter_version.as_deref());
    assert_eq!(s.adapter_dcc, gs.adapter_dcc.as_deref());
}

// ── ADR 018 instance_status tests ─────────────────────────────────────

#[test]
fn test_instance_status_for_available_ready() {
    let mut e = ServiceEntry::new("blender", "127.0.0.1", 9876);
    e.metadata = std::collections::HashMap::from([
        ("dispatch_status".to_string(), "ready".to_string()),
        (
            "mcp_url".to_string(),
            "http://127.0.0.1:9876/mcp".to_string(),
        ),
    ]);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    let is = &json["instance_status"];
    assert_eq!(is["status"].as_str(), Some("available"));
    assert_eq!(is["dispatch_status"].as_str(), Some("ready"));
    assert_eq!(is["retryable"].as_bool(), Some(true));
    assert!(is["recommended_next_action"].is_string());
}

#[test]
fn test_instance_status_for_stale_entry() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18812);
    e.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(600);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    let is = &json["instance_status"];
    assert_eq!(is["status"].as_str(), Some("stale"));
    assert_eq!(is["dispatch_status"].as_str(), Some("unknown"));
    assert_eq!(is["retryable"].as_bool(), Some(false));
    assert!(is["recommended_next_action"].is_string());
}

#[test]
fn test_instance_status_for_booting_pending() {
    let mut e = ServiceEntry::new("houdini", "127.0.0.1", 9878);
    e.status = ServiceStatus::Booting;
    e.metadata =
        std::collections::HashMap::from([("dispatch_status".to_string(), "pending".to_string())]);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    let is = &json["instance_status"];
    assert_eq!(is["status"].as_str(), Some("booting"));
    assert_eq!(is["dispatch_status"].as_str(), Some("pending"));
    assert_eq!(is["retryable"].as_bool(), Some(true));
}

#[test]
fn test_instance_status_for_failed_dispatch() {
    let mut e = ServiceEntry::new("maya", "127.0.0.1", 18813);
    e.metadata =
        std::collections::HashMap::from([("dispatch_status".to_string(), "failed".to_string())]);
    let json = entry_to_json(&e, Duration::from_secs(30), None);
    let is = &json["instance_status"];
    assert_eq!(is["status"].as_str(), Some("available"));
    assert_eq!(is["dispatch_status"].as_str(), Some("failed"));
    assert_eq!(is["retryable"].as_bool(), Some(false));
}

// ── RFC-0007 §3.1 acceptance behaviours ─────────────────────────────────────
//
// Two live Blender instances used to make every call that omitted
// `instance_id` fail with a list of UUIDs. These tests pin the six behaviours
// the issue promised, exercised through the real registry + `GatewayState`
// rather than the resolver alone.

/// Build a registry holding `n` live Blender instances with distinct ages.
fn seed_blenders(reg: &FileRegistry, specs: &[(&str, u64)]) -> Vec<uuid::Uuid> {
    let mut ids = Vec::new();
    for (id, age_secs) in specs {
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", 18812);
        entry.instance_id = uuid::Uuid::parse_str(id).expect("valid uuid");
        entry.registered_at =
            std::time::SystemTime::now() - std::time::Duration::from_secs(*age_secs);
        reg.register(entry).expect("register");
        ids.push(uuid::Uuid::parse_str(id).expect("valid uuid"));
    }
    ids
}

const BLENDER_A: &str = "0202de99-0000-0000-0000-000000000001";
const BLENDER_B: &str = "51e71dbf-0000-0000-0000-000000000002";

/// 1. A single Blender still resolves with no `instance_id` (regression guard).
#[tokio::test]
async fn test_single_instance_still_resolves_without_hint() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 10)]);

    let gs = test_gateway_state(registry.clone());
    let resolved = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-1"))
        .await
        .expect("single candidate resolves");

    assert_eq!(resolved.entry.instance_id, ids[0]);
    assert_eq!(resolved.via.as_str(), "single");
    assert!(resolved.previous_instance_id.is_none());
}

/// 2. Two Blenders: repeated unqualified calls land on the *same* instance.
#[tokio::test]
async fn test_two_instances_resolve_to_one_stable_target() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);

    let gs = test_gateway_state(registry.clone());
    let first = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-1"))
        .await
        .expect("resolves");
    // A second call in the same session must not bounce to the other Blender.
    for _ in 0..3 {
        let again = gs
            .resolve_instance_for_session(None, Some("blender"), Some("sess-1"))
            .await
            .expect("resolves");
        assert_eq!(again.entry.instance_id, first.entry.instance_id);
    }
    // Newest wins on the first pick; afterwards it is sticky.
    assert_eq!(first.via.as_str(), "newest");
}

/// 3. The response carries `resolved_instance` so the caller can see the target.
#[tokio::test]
async fn test_resolution_is_echoed_back_to_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);

    let gs = test_gateway_state(registry.clone());
    let resolved = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-1"))
        .await
        .expect("resolves");
    let json = resolved.to_json();

    assert_eq!(json["instance_id"], json!(ids[1].to_string()));
    assert_eq!(json["dcc_type"], json!("blender"));
    assert!(json["via"].as_str().is_some());
    assert_eq!(json["switched"], json!(false));
    assert!(json["instance_short"].as_str().unwrap().len() == 8);
}

/// 4. A different session does not inherit another session's binding.
#[tokio::test]
async fn test_sticky_binding_is_not_shared_between_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);

    let gs = test_gateway_state(registry.clone());
    // Session A pins the *older* Blender, which newest-wins would never pick.
    let older = ids[0];
    gs.instance_resolver
        .bind("sess-a", "blender", older, Some("main"));

    let a = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-a"))
        .await
        .expect("resolves");
    assert_eq!(a.entry.instance_id, older);
    assert_eq!(a.via.as_str(), "bound");

    // Session B has no binding and must get the newest, not A's instance.
    let b = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-b"))
        .await
        .expect("resolves");
    assert_eq!(b.entry.instance_id, ids[1]);
    assert_eq!(b.via.as_str(), "newest");

    // A headerless caller is never sticky, and never inherits a binding.
    let anonymous = gs
        .resolve_instance_for_session(None, Some("blender"), None)
        .await
        .expect("resolves");
    assert_eq!(anonymous.entry.instance_id, ids[1]);
    assert_eq!(anonymous.via.as_str(), "newest");
}

/// 5. Killing the bound instance re-resolves *and reports the switch*.
#[tokio::test]
async fn test_dead_target_re_resolves_and_reports_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);

    let gs = test_gateway_state(registry.clone());
    let doomed = ids[0];
    gs.instance_resolver.bind("sess-a", "blender", doomed, None);
    // Bind, then remove the bound row from the registry — the binding now
    // points at something that is no longer a live candidate.
    registry
        .deregister(&dcc_mcp_transport::discovery::types::ServiceKey {
            dcc_type: "blender".to_string(),
            instance_id: doomed,
        })
        .expect("deregister");

    let resolved = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-a"))
        .await
        .expect("re-resolves to the survivor");

    assert_eq!(resolved.entry.instance_id, ids[1]);
    assert_eq!(resolved.previous_instance_id, Some(doomed));
    assert_eq!(resolved.to_json()["switched"], json!(true));
}

/// 6. An genuinely ambiguous hint reports human labels, not bare UUIDs.
#[tokio::test]
async fn test_ambiguous_error_shows_human_labels() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);
    {
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", 18812);
        entry.instance_id = ids[0];
        entry.pid = Some(543_720);
        entry.scene = Some("C:/shots/lighting/shot_light.blend".to_string());
        registry.register(entry).expect("re-register with label");
    }

    let gs = test_gateway_state(registry.clone());

    // After this change two candidates with *no* hint resolve deterministically
    // (newest wins) instead of erroring — that is the point of the fix. The
    // `MultipleMatches` path is now only reachable through an ambiguous hint,
    // e.g. a prefix shared by two instances.
    let mut a = ServiceEntry::new("blender", "127.0.0.1", 18812);
    a.instance_id = uuid::Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    a.pid = Some(543_720);
    let mut b = ServiceEntry::new("blender", "127.0.0.1", 18813);
    b.instance_id = uuid::Uuid::parse_str("abcdef9923456789abcdef0123456789").unwrap();
    b.display_name = Some("Blender 5.1.1 — shot_light.blend".to_string());
    let err = resolve_instance_candidates(
        vec![a, b],
        Some("abcdef"),
        Some("blender"),
        None,
        Some(&gs.instance_resolver),
    )
    .expect_err("a prefix shared by two instances is genuinely ambiguous");
    let message = err.to_string();

    assert!(message.contains("multiple-instances-match"));
    // Human label first, short id still present so the caller can pick.
    assert!(message.contains("pid 543720"), "{message}");
    assert!(
        message.contains("Blender 5.1.1 — shot_light.blend"),
        "{message}"
    );
    // The full hyphenated UUID is gone; only the short prefix survives.
    assert!(!message.contains("abcdef01-2345-6789-abcd-ef0123456789"));
    // The escape hatch is advertised right where the user hit the wall.
    assert!(message.contains("bind_instance"), "{message}");
}

/// `bind_instance(alias = "main")` then calling with `instance_id = "main"`
/// must resolve — end to end, through `resolve_instance_for_session`.
///
/// Regression guard: the alias branch only fires when a session key reaches
/// the resolver. An earlier revision routed `bind_instance` through
/// `resolve_instance_async`, which hard-codes no session, so aliases could be
/// stored but never used.
#[tokio::test]
async fn test_alias_registered_by_bind_is_usable_as_instance_id() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let ids = seed_blenders(&registry, &[(BLENDER_A, 60), (BLENDER_B, 5)]);
    let older = ids[0];
    let newer = ids[1];

    let gs = test_gateway_state(registry.clone());

    // Step 1: bind_instance resolves the target by UUID, in a session.
    let bind_target = gs
        .resolve_instance_for_session(Some(BLENDER_A), Some("blender"), Some("sess-a"))
        .await
        .expect("UUID hint resolves");
    assert_eq!(bind_target.entry.instance_id, older);
    gs.instance_resolver
        .bind("sess-a", "blender", older, Some("main"));

    // Step 2: a later call addresses it by alias. Newest-wins would return the
    // *other* Blender, so hitting `older` proves the alias was honoured.
    let by_alias = gs
        .resolve_instance_for_session(Some("main"), Some("blender"), Some("sess-a"))
        .await
        .expect("alias resolves to a live instance");
    assert_eq!(by_alias.entry.instance_id, older);
    assert_eq!(by_alias.via.as_str(), "bound");

    // Step 3: a different session must not see the alias.
    assert!(
        gs.resolve_instance_for_session(Some("main"), Some("blender"), Some("sess-b"))
            .await
            .is_err()
    );

    // Step 4: unbind clears the alias, and the session falls back to newest.
    gs.instance_resolver.unbind("sess-a", Some("blender"));
    let after_unbind = gs
        .resolve_instance_for_session(None, Some("blender"), Some("sess-a"))
        .await
        .expect("resolves");
    assert_eq!(after_unbind.entry.instance_id, newer);
}
