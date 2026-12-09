use super::*;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::ServiceEntry;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{RwLock, broadcast, watch};
use tower::ServiceExt;
use uuid::Uuid;

fn test_gateway_state() -> GatewayState {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let (yield_tx, _) = watch::channel(false);
    let (events_tx, _) = broadcast::channel::<String>(8);
    GatewayState {
        instance_resolver: std::sync::Arc::new(
            crate::gateway::instance_resolver::InstanceResolver::new(),
        ),
        ingress: std::sync::Arc::new(crate::gateway::http_limits::GatewayIngressState::from_env()),
        resilience: std::sync::Arc::new(Default::default()),
        registry,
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
        server_name: "test-gateway".into(),
        server_version: env!("CARGO_PKG_VERSION").into(),
        own_host: "127.0.0.1".into(),
        own_port: 9765,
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
        allow_unknown_tools: false,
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
        middleware_chain: Arc::new(crate::gateway::middleware::MiddlewareChain::new()),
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

async fn request_json(
    app: axum::Router,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn register_heartbeat_and_deregister_remote_instance() {
    let state = test_gateway_state();
    let app = crate::gateway::build_gateway_router(state);
    let instance_id = "11111111-1111-4111-8111-111111111111";

    let (status, body) = request_json(
        app.clone(),
        "POST",
        "/v1/instances/register",
        json!({
            "instance_id": instance_id,
            "dcc_type": "maya",
            "mcp_url": "https://remote.example:9443/prefix/mcp",
            "capabilities_fingerprint": "fp-1",
            "adapter_version": "1.2.3",
            "scene": "shot-a.ma",
            "ttl_secs": 90
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["heartbeat_interval_secs"], 30);

    let (status, body) = request_json(app.clone(), "GET", "/v1/instances", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["by_source"]["file"], 0);
    assert_eq!(body["by_source"]["http"], 1);
    assert_eq!(body["by_source"]["mdns"], 0);
    assert_eq!(body["by_source"]["relay"], 0);
    assert_eq!(body["instances"][0]["instance_id"], instance_id);
    assert_eq!(body["instances"][0]["instance_short"], "11111111");
    assert_eq!(body["instances"][0]["source"], "http");
    assert!(
        body["instances"][0]["source_meta"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        body["instances"][0]["mcp_url"],
        "https://remote.example:9443/prefix/mcp"
    );

    let (status, _) = request_json(
        app.clone(),
        "POST",
        "/v1/instances/heartbeat",
        json!({
            "instance_id": instance_id,
            "capabilities_fingerprint": "fp-2",
            "scene": "shot-b.ma"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = request_json(app.clone(), "GET", "/v1/instances", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["instances"][0]["scene"], "shot-b.ma");
    assert_eq!(
        body["instances"][0]["metadata"]["capabilities_fingerprint"],
        "fp-2"
    );

    let (status, body) = request_json(
        app.clone(),
        "POST",
        "/v1/instances/deregister",
        json!({"instance_id": instance_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["operation"], "deregistered");

    let (status, body) = request_json(app, "GET", "/v1/instances", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 0);
}

#[tokio::test]
async fn instances_rest_rows_project_indexed_capabilities_per_instance() {
    let state = test_gateway_state();
    let maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 18813);
    state.registry.register(maya.clone()).unwrap();
    state.registry.register(photoshop.clone()).unwrap();

    let record = |entry: &ServiceEntry, skill: &str, tool: &str| {
        crate::gateway::capability::CapabilityRecord::new(
            crate::gateway::capability::tool_slug(&entry.dcc_type, &entry.instance_id, tool),
            tool.into(),
            tool.into(),
            Some(skill.into()),
            tool,
            Vec::new(),
            entry.dcc_type.clone(),
            entry.instance_id,
            true,
            true,
            None,
        )
    };
    state.capability_index.upsert_instance(
        maya.instance_id,
        vec![
            record(&maya, "maya-modeling", "create_sphere"),
            record(&maya, "maya-modeling", "move"),
        ],
        crate::gateway::capability::InstanceFingerprint(1),
    );
    state.capability_index.upsert_instance(
        photoshop.instance_id,
        vec![record(&photoshop, "ps_actions", "batch_render")],
        crate::gateway::capability::InstanceFingerprint(2),
    );

    let app = crate::gateway::build_gateway_router(state);
    let (status, body) = request_json(app, "GET", "/v1/instances", json!({})).await;

    assert_eq!(status, StatusCode::OK);
    let rows = body["instances"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let maya_row = rows
        .iter()
        .find(|row| row["instance_id"] == maya.instance_id.to_string())
        .unwrap();
    let photoshop_row = rows
        .iter()
        .find(|row| row["instance_id"] == photoshop.instance_id.to_string())
        .unwrap();
    assert_eq!(
        maya_row["capabilities"]["loaded_skills"],
        json!(["maya-modeling"])
    );
    assert_eq!(maya_row["capabilities"]["loaded_skill_count"], 1);
    assert_eq!(maya_row["capabilities"]["tool_count"], 2);
    assert_eq!(
        photoshop_row["capabilities"]["loaded_skills"],
        json!(["ps_actions"])
    );
    assert_eq!(photoshop_row["capabilities"]["tool_count"], 1);
    assert_eq!(maya_row["dispatch_ready"], maya_row["dispatch"]["ready"]);
    assert_eq!(
        photoshop_row["dispatch_ready"],
        photoshop_row["dispatch"]["ready"]
    );
}

#[tokio::test]
async fn http_registration_wins_over_file_row_for_same_instance_id() {
    let state = test_gateway_state();
    let instance_id = Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap();
    {
        let registry = &state.registry;
        let mut file_entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
        file_entry.instance_id = instance_id;
        file_entry.acquire_lease(
            "workflow-a",
            Some("job-a".to_string()),
            Some(std::time::SystemTime::now() + Duration::from_secs(60)),
        );
        file_entry.last_heartbeat = std::time::SystemTime::now() - Duration::from_secs(31);
        registry.register(file_entry).unwrap();
    }
    {
        let mut http_registry = state.http_instance_registry.write();
        http_registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: instance_id.to_string(),
                    dcc_type: "maya".to_string(),
                    mcp_url: "http://remote.example:28812/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: None,
                    scene: None,
                    ttl_secs: None,
                },
                std::time::SystemTime::now(),
            )
            .unwrap();
    }

    let registry = &state.registry;
    let live = state.live_instances(registry);
    assert_eq!(live.len(), 1);
    let row = state.instance_json(&live[0]);
    assert_eq!(row["source"], "http");
    assert_eq!(row["mcp_url"], "http://remote.example:28812/mcp");
    assert_eq!(row["pool"]["lease_owner"], "workflow-a");
    assert_eq!(row["pool"]["current_job_id"], "job-a");
    assert_eq!(row["status"], "busy");

    let key = dcc_mcp_transport::discovery::types::ServiceKey {
        dcc_type: "maya".to_string(),
        instance_id,
    };
    let mut expired = registry.get(&key).unwrap();
    expired.lease_expires_at = Some(std::time::SystemTime::now() - Duration::from_secs(1));
    registry.register(expired).unwrap();
    let live = state.live_instances(registry);
    let row = state.instance_json(&live[0]);
    assert_eq!(row["pool"]["lease_owner"], Value::Null);
    assert_eq!(row["pool"]["available"], true);
    assert_eq!(row["status"], "available");
}

#[tokio::test]
async fn register_rejects_non_mcp_url() {
    let app = crate::gateway::build_gateway_router(test_gateway_state());

    let (status, body) = request_json(
        app,
        "POST",
        "/v1/instances/register",
        json!({
            "instance_id": "33333333-3333-4333-8333-333333333333",
            "dcc_type": "houdini",
            "mcp_url": "http://127.0.0.1:8765/v1/search"
        }),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["kind"], "bad-request");
}

#[tokio::test]
async fn registered_private_source_http_target_is_blocked_by_proxy() {
    let state = test_gateway_state();
    let app = crate::gateway::build_gateway_router(state);
    let instance_id = "44444444-4444-4444-8444-444444444444";

    let (status, _) = request_json(
        app.clone(),
        "POST",
        "/v1/instances/register",
        json!({
            "instance_id": instance_id,
            "dcc_type": "maya",
            "mcp_url": "http://[::ffff:127.0.0.1]:8765/mcp"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/mcp/{instance_id}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["kind"], "unsafe-backend-target");
}

// ── #1365 — bearer-token + DCC-scope enforcement integration tests ──────────

fn test_gateway_state_with_auth(auth: crate::gateway::security::GatewayAuth) -> GatewayState {
    let mut state = test_gateway_state();
    state.auth = std::sync::Arc::new(auth);
    state
}

async fn request_json_with_headers(
    app: axum::Router,
    method: &str,
    uri: &str,
    body: serde_json::Value,
    headers: &[(&str, &str)],
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn register_rejects_request_without_bearer_when_auth_enabled() {
    let auth = crate::gateway::security::GatewayAuth {
        tokens: vec![crate::gateway::security::GatewayAuthToken::any_dcc(
            "studio-master",
        )],
    };
    let app = crate::gateway::build_gateway_router(test_gateway_state_with_auth(auth));

    let (status, body) = request_json(
        app,
        "POST",
        "/v1/instances/register",
        json!({
            "instance_id": "44444444-4444-4444-8444-444444444444",
            "dcc_type": "maya",
            "mcp_url": "http://127.0.0.1:8765/mcp"
        }),
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["kind"], "unauthorized");
}

#[tokio::test]
async fn register_rejects_dcc_scope_mismatch_with_structured_error() {
    let auth = crate::gateway::security::GatewayAuth {
        tokens: vec![crate::gateway::security::GatewayAuthToken::for_dcc(
            "maya-only",
            ["maya"],
        )],
    };
    let app = crate::gateway::build_gateway_router(test_gateway_state_with_auth(auth));

    let (status, body) = request_json_with_headers(
        app,
        "POST",
        "/v1/instances/register",
        json!({
            "instance_id": "55555555-5555-4555-8555-555555555555",
            "dcc_type": "photoshop",
            "mcp_url": "http://127.0.0.1:8765/mcp"
        }),
        &[("authorization", "Bearer maya-only")],
    )
    .await;

    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["kind"], "dcc_scope_mismatch");
    assert_eq!(body["error"]["dcc_type"], "photoshop");
}

#[tokio::test]
async fn register_accepts_valid_token_and_dcc() {
    let auth = crate::gateway::security::GatewayAuth {
        tokens: vec![crate::gateway::security::GatewayAuthToken::for_dcc(
            "studio-token",
            ["maya", "blender"],
        )],
    };
    let app = crate::gateway::build_gateway_router(test_gateway_state_with_auth(auth));

    // Cover at least two DCC families per AGENTS.md multi-DCC guardrails.
    for dcc in ["maya", "blender"] {
        let instance_id = format!("66666666-6666-4666-8666-{:012}", dcc.len());
        let (status, body) = request_json_with_headers(
            app.clone(),
            "POST",
            "/v1/instances/register",
            json!({
                "instance_id": instance_id,
                "dcc_type": dcc,
                "mcp_url": "http://127.0.0.1:8765/mcp"
            }),
            &[("authorization", "Bearer studio-token")],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{dcc} should be accepted");
        assert_eq!(body["ok"], true);
    }
}
