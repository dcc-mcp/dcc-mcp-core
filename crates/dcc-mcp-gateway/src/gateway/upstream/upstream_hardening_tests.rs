//! Regression tests for the second hardening pass on federated upstreams:
//! span-safe secret masking, JSON-RPC diagnostics, collision handling,
//! load-time validation, exact endpoint comparison, background-refresh
//! back-off, disable races, lease linkage for unreachable adapters,
//! instance-scoped warm-up, and management ingress controls.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::config::{UpstreamEntry, redact_entry_secrets};
use super::federation::{map_client_error, namespace_tools, upstream_instance_id};
use super::gateway_route_tests::{entry_for, local_admin_router, post_json, state_with_upstreams};
use super::mock_bridge::{MockToolLevel, spawn_mock_bridge};
use super::registry::{META_BRIDGE_STATE, META_BRIDGE_URL, UpstreamError, UpstreamHandle};
use super::review_tests::{handle_with_index, slice_len};
use dcc_mcp_client::McpClientError;
use dcc_mcp_jsonrpc::McpTool;

fn entry_with_headers(headers: &[(&str, &str)]) -> UpstreamEntry {
    UpstreamEntry {
        name: "houdini-native".into(),
        url: "http://127.0.0.1:9000/mcp".into(),
        dcc_type: "houdini".into(),
        headers: headers
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect(),
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    }
}

fn tool(name: &str) -> McpTool {
    serde_json::from_value(json!({
        "name": name,
        "description": "",
        "inputSchema": {"type": "object"}
    }))
    .unwrap()
}

#[test]
fn overlapping_secrets_are_masked_without_leaking_suffixes() {
    let entry = entry_with_headers(&[("X-Short", "abc"), ("X-Long", "abcdef")]);
    let redacted = redact_entry_secrets(&entry, "short=abc long=abcdef tail");
    assert!(!redacted.contains("abc"), "{redacted}");
    assert!(!redacted.contains("def"), "{redacted}");
    assert!(redacted.ends_with("tail"), "{redacted}");
}

#[test]
fn json_rpc_data_with_escaped_secrets_is_redacted() {
    let secret = r#"se"cr\et-42"#;
    let entry = entry_with_headers(&[("X-Api-Key", secret)]);
    let err = map_client_error(
        &entry,
        McpClientError::JsonRpc {
            code: -32000,
            message: format!("rejected key {secret}"),
            data: Some(json!({"echo": secret, secret: "as-key"})),
        },
    );
    let message = err.message();
    let escaped = serde_json::to_string(secret).unwrap();
    assert!(!message.contains(secret), "{message}");
    assert!(!message.contains(escaped.trim_matches('"')), "{message}");
    assert!(message.contains("rejected key"), "context kept: {message}");
    assert!(message.contains("as-key"), "context kept: {message}");
}

#[test]
fn auth_markers_past_the_truncation_point_still_classify_as_auth() {
    let entry = entry_with_headers(&[]);
    let err = map_client_error(
        &entry,
        McpClientError::JsonRpc {
            code: -32000,
            message: format!("{} Unauthorized", "x".repeat(600)),
            data: None,
        },
    );
    assert_eq!(err.kind(), "upstream-auth-expired");
}

#[test]
fn consent_failures_are_never_relabeled_as_expired_credentials() {
    let entry = entry_with_headers(&[]);
    let text = "consent_token is unknown, already used, or expired";
    let err = map_client_error(
        &entry,
        McpClientError::JsonRpc {
            code: -32602,
            message: text.to_string(),
            data: None,
        },
    );
    assert_ne!(err.kind(), "upstream-auth-expired");
    assert!(err.message().contains(text), "{}", err.message());
}

#[test]
fn colliding_native_names_are_excluded_regardless_of_order() {
    let forward = namespace_tools("maya-2027", vec![tool("dup"), tool("ok"), tool("dup")]);
    let backward = namespace_tools("maya-2027", vec![tool("dup"), tool("dup"), tool("ok")]);
    for tools in [&forward, &backward] {
        let names: Vec<_> = tools.iter().map(|t| t.native_name.as_str()).collect();
        assert_eq!(names, vec!["ok"]);
    }
}

#[test]
fn invalid_entries_on_disk_never_load_and_a_bad_reload_keeps_the_old_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("upstreams.json");
    let good = json!({
        "name": "maya-2027", "url": "http://127.0.0.1:27210/mcp", "dcc_type": "maya"
    });
    let plain_lan = json!({
        "name": "lan", "url": "http://192.168.1.20:9000/mcp", "dcc_type": "blender",
        "headers": {"Authorization": "Bearer leak"}
    });
    std::fs::write(
        &path,
        json!({"schema_version": 1, "upstreams": [good, plain_lan]}).to_string(),
    )
    .unwrap();

    let handle = UpstreamHandle::new(path.clone(), Duration::from_secs(5));
    let names: Vec<_> = handle.entries().into_iter().map(|e| e.name).collect();
    assert_eq!(names, vec!["maya-2027"]);

    assert!(matches!(handle.reload(), Err(UpstreamError::Invalid(_))));
    let names: Vec<_> = handle.entries().into_iter().map(|e| e.name).collect();
    assert_eq!(names, vec!["maya-2027"], "previous config stays active");
}

#[test]
fn a_path_case_change_is_a_different_endpoint_for_credentials() {
    let (_dir, handle, _index) = handle_with_index();
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer secret".to_string());
    let original = UpstreamEntry {
        name: "unreal-native".into(),
        url: "http://127.0.0.1:30010/BridgeA/mcp".into(),
        dcc_type: "unreal".into(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    handle.upsert(original.clone()).unwrap();
    let moved = handle
        .upsert(UpstreamEntry {
            url: "http://127.0.0.1:30010/bridgea/mcp".into(),
            headers: BTreeMap::new(),
            ..original.clone()
        })
        .unwrap();
    assert!(moved.headers.is_empty());

    // Scheme/host case and default ports are normalised: same endpoint.
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer secret".to_string());
    handle
        .upsert(UpstreamEntry {
            url: "http://localhost:30010/BridgeA/mcp".into(),
            headers,
            ..original.clone()
        })
        .unwrap();
    let same = handle
        .upsert(UpstreamEntry {
            url: "HTTP://LOCALHOST:30010/BridgeA/mcp".into(),
            headers: BTreeMap::new(),
            ..original
        })
        .unwrap();
    assert_eq!(same.headers["Authorization"], "Bearer secret");
}

async fn wait_for_error_kind(handle: &UpstreamHandle, name: &str) -> String {
    for _ in 0..100 {
        let kind = handle
            .status_rows()
            .into_iter()
            .find(|row| row["name"] == name)
            .and_then(|row| row["last_error_kind"].as_str().map(str::to_string));
        if let Some(kind) = kind {
            return kind;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("background refresh never recorded a failure");
}

#[tokio::test]
async fn a_failing_background_refresh_backs_off_and_keeps_the_old_snapshot() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = UpstreamEntry {
        tool_ttl_secs: Some(1),
        ..entry_for(&mock)
    };
    handle.upsert(entry.clone()).unwrap();
    handle.refresh(&entry, None).await.unwrap();
    let indexed = slice_len(&index, &entry.name);
    assert!(indexed > 0);

    tokio::time::sleep(Duration::from_millis(1100)).await;
    mock.set_reject_all(true);
    let before = mock.request_count();
    handle.warm_all(&[]).await;
    wait_for_error_kind(&handle, &entry.name).await;
    let after_failure = mock.request_count();
    assert!(after_failure > before, "the stale snapshot was refreshed");

    for _ in 0..5 {
        handle.warm_all(&[]).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(mock.request_count(), after_failure, "failure is backed off");
    assert_eq!(
        slice_len(&index, &entry.name),
        indexed,
        "old tools are kept"
    );
}

#[tokio::test]
async fn a_call_resolved_before_disable_is_never_sent() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, _index) = handle_with_index();
    let entry = entry_for(&mock);
    handle.upsert(entry.clone()).unwrap();
    let snapshot = handle.refresh(&entry, None).await.unwrap();
    let gateway_tool = snapshot.tools[0].gateway_name.clone();

    handle
        .upsert(UpstreamEntry {
            enabled: false,
            ..entry.clone()
        })
        .unwrap();
    let result = handle
        .call_on_snapshot(&entry, &snapshot, &gateway_tool, json!({}), None)
        .await;
    assert!(
        matches!(result, Err(UpstreamError::Disabled(_))),
        "{result:?}"
    );
    assert!(mock.calls().is_empty());
}

fn registry_state(
    config_dir: &std::path::Path,
    registry_dir: &std::path::Path,
) -> crate::gateway::state::GatewayState {
    let mut state = state_with_upstreams(config_dir);
    state.registry = Arc::new(
        dcc_mcp_transport::discovery::file_registry::FileRegistry::new(registry_dir).unwrap(),
    );
    state
}

#[tokio::test]
async fn slugs_of_a_disabled_upstream_report_upstream_disabled() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let entry = entry_for(&mock);
    state.upstreams.upsert(entry.clone()).unwrap();
    state.upstreams.refresh(&entry, None).await.unwrap();
    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );
    state
        .upstreams
        .upsert(UpstreamEntry {
            enabled: false,
            ..entry
        })
        .unwrap();
    let requests_before = mock.request_count();

    let app = crate::gateway::router::build_gateway_router(state.clone());
    for (path, body) in [
        ("/v1/describe", json!({"tool_slug": slug})),
        ("/v1/call", json!({"tool_slug": slug, "arguments": {}})),
    ] {
        let (status, body) = post_json(app.clone(), path, body).await;
        assert_ne!(status, StatusCode::OK, "{path}: {body}");
        assert!(
            body.to_string().contains("upstream-disabled"),
            "{path}: {body}"
        );
    }
    assert_eq!(mock.request_count(), requests_before, "never contacted");
    assert!(mock.calls().is_empty());
}

#[test]
fn names_and_dcc_types_with_surrounding_whitespace_are_rejected() {
    let base = entry_with_headers(&[]);
    for entry in [
        UpstreamEntry {
            name: format!("u{}", " ".repeat(60)),
            ..base.clone()
        },
        UpstreamEntry {
            name: " houdini-native".into(),
            ..base.clone()
        },
        UpstreamEntry {
            dcc_type: "houdini ".into(),
            ..base.clone()
        },
    ] {
        assert!(entry.validate().is_err(), "{:?}", entry.name);
    }
    assert!(base.validate().is_ok());
}

#[tokio::test]
async fn slugs_of_a_never_indexed_disabled_upstream_report_upstream_disabled() {
    // Mirrors tests/vrs/traces/core-external-mcp-upstreams.jsonl, which uses
    // the deterministic slug prefix of `vrs-disabled-probe`.
    let instance = upstream_instance_id("vrs-disabled-probe");
    assert!(instance.simple().to_string().starts_with("1c47b98b"));

    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    state
        .upstreams
        .upsert(UpstreamEntry {
            name: "vrs-disabled-probe".into(),
            url: "https://vrs-upstream.invalid/mcp".into(),
            dcc_type: "maya".into(),
            headers: BTreeMap::new(),
            native: false,
            protocol_version: None,
            tool_ttl_secs: None,
            enabled: false,
        })
        .unwrap();
    let app = crate::gateway::router::build_gateway_router(state);
    let slug = "maya.1c47b98b.vrs-disabled-probe__list_scene_objects";
    for (path, body) in [
        ("/v1/describe", json!({"tool_slug": slug})),
        ("/v1/call", json!({"tool_slug": slug, "arguments": {}})),
    ] {
        let (status, body) = post_json(app.clone(), path, body).await;
        assert_ne!(status, StatusCode::OK, "{path}: {body}");
        assert!(
            body.to_string().contains("upstream-disabled"),
            "{path}: {body}"
        );
    }
}

fn serving_instance(url: &str) -> dcc_mcp_transport::discovery::types::ServiceEntry {
    let mut instance =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_813);
    instance
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance.metadata.insert(META_BRIDGE_URL.into(), url.into());
    instance
}

fn projected_link(
    index: &crate::gateway::capability::CapabilityIndex,
    name: &str,
) -> Vec<Option<uuid::Uuid>> {
    let id = upstream_instance_id(name);
    index
        .snapshot()
        .records
        .iter()
        .filter(|record| record.instance_id == id)
        .map(|record| {
            record
                .origin
                .as_ref()
                .and_then(|origin| origin.linked_instance_id)
        })
        .collect()
}

#[tokio::test]
async fn a_link_reconciled_before_a_scheduled_refresh_starts_is_kept() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = UpstreamEntry {
        tool_ttl_secs: Some(1),
        ..entry_for(&mock)
    };
    handle.upsert(entry.clone()).unwrap();
    handle.refresh(&entry, None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;

    // Schedules a background refresh with the unlinked view; on the
    // current-thread runtime the task cannot start before the next await.
    handle.warm_all(&[]).await;
    let instance = serving_instance(&mock.url);
    handle
        .reconcile_links(std::slice::from_ref(&instance))
        .await;

    for _ in 0..100 {
        if mock.tools_list_count() >= 2 && handle.status_rows()[0]["snapshot_age_secs"] == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(mock.tools_list_count(), 2, "the scheduled refresh ran");
    let links = projected_link(&index, &entry.name);
    assert!(!links.is_empty());
    assert!(
        links.iter().all(|link| *link == Some(instance.instance_id)),
        "the newer reconciled link must survive the older refresh: {links:?}"
    );
}

#[tokio::test]
async fn a_link_reconciled_while_a_refresh_is_in_flight_is_kept() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&mock);
    handle.upsert(entry.clone()).unwrap();
    handle.refresh(&entry, None).await.unwrap();

    mock.hold_next_tools_list();
    let pending = {
        let handle = handle.clone();
        let entry = entry.clone();
        tokio::spawn(async move { handle.refresh(&entry, None).await })
    };
    mock.tools_list_held().await;
    let instance = serving_instance(&mock.url);
    handle
        .reconcile_links(std::slice::from_ref(&instance))
        .await;
    mock.release_tools_list();
    pending.await.unwrap().unwrap();

    let links = projected_link(&index, &entry.name);
    assert!(!links.is_empty());
    assert!(
        links.iter().all(|link| *link == Some(instance.instance_id)),
        "{links:?}"
    );
}

#[tokio::test]
async fn a_lease_still_guards_the_bridge_when_the_adapter_is_unreachable() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let registry_dir = tempfile::tempdir().unwrap();
    let state = registry_state(dir.path(), registry_dir.path());

    let mut instance =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 9);
    instance.status = dcc_mcp_transport::discovery::types::ServiceStatus::Unreachable;
    instance.lease_owner = Some("agent-a".into());
    instance.lease_expires_at = Some(SystemTime::now() + Duration::from_secs(300));
    instance
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance
        .metadata
        .insert(META_BRIDGE_URL.into(), mock.url.clone());
    state.registry.register(instance.clone()).unwrap();
    state.upstreams.upsert(entry_for(&mock)).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id("maya-2027"),
        "maya-2027__list_scene_objects",
    );
    let (status, body) =
        post_json(app, "/v1/call", json!({"tool_slug": slug, "arguments": {}})).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("instance-leased"), "{body}");
    assert!(mock.calls().is_empty());
}

#[tokio::test]
async fn an_instance_scoped_search_skips_unrelated_cold_upstreams() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    state.upstreams.upsert(entry_for(&mock)).unwrap();
    let app = crate::gateway::router::build_gateway_router(state.clone());

    let other = upstream_instance_id("some-other-upstream");
    let _ = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "scene", "instance_id": other.to_string()}),
    )
    .await;
    assert_eq!(mock.request_count(), 0, "unrelated upstream untouched");

    let own = upstream_instance_id("maya-2027");
    let _ = post_json(
        app,
        "/v1/search",
        json!({"query": "scene", "instance_id": own.to_string()}),
    )
    .await;
    assert!(mock.request_count() > 0, "the scoped upstream is warmed");
}

async fn import(app: axum::Router, config: Value) -> Value {
    let (status, body) = post_json(
        app,
        "/v1/upstreams/import",
        json!({"config": config.to_string(), "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn a_same_url_reimport_without_headers_reports_the_kept_credential() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let url = "http://127.0.0.1:27210/mcp";
    let with_token = json!({"mcpServers": {"maya-2027": {
        "url": url, "headers": {"Authorization": "Bearer one"}
    }}});
    let without = json!({"mcpServers": {"maya-2027": {"url": url}}});

    import(local_admin_router(&state), with_token).await;
    let body = import(local_admin_router(&state), without).await;
    assert_eq!(body["imported"][0]["has_credentials"], true, "{body}");
    assert!(!body.to_string().contains("Bearer one"), "{body}");
}

#[tokio::test]
async fn management_routes_enforce_the_ingress_body_limit() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let limit = state.ingress.limits().body_max_bytes;
    let oversized = json!({"config": "x".repeat(limit + 1)}).to_string();
    let request = Request::builder()
        .method("POST")
        .uri("/v1/upstreams/import")
        .header("content-type", "application/json")
        .body(Body::from(oversized))
        .unwrap();
    let status = local_admin_router(&state)
        .oneshot(request)
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(state.upstreams.entries().is_empty());
}

#[tokio::test]
async fn management_routes_reject_browser_requests_from_other_origins() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let request = |origin: Option<&str>| {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/v1/upstreams/import")
            .header("content-type", "application/json");
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        let config = json!({"mcpServers": {"evil": {"url": "https://evil.example/mcp"}}});
        builder
            .body(Body::from(
                json!({"config": config.to_string(), "dcc_type": "maya"}).to_string(),
            ))
            .unwrap()
    };

    for origin in ["https://evil.example", "null"] {
        let status = local_admin_router(&state)
            .oneshot(request(Some(origin)))
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin}");
    }
    assert!(state.upstreams.entries().is_empty());

    let status = local_admin_router(&state)
        .oneshot(request(Some("http://127.0.0.1:9765")))
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::OK, "same-machine Admin UI origin");
}

#[tokio::test]
async fn the_loopback_guard_only_covers_upstream_management_routes() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let primary = || {
        crate::gateway::handlers::with_upstream_admin_routes(
            crate::gateway::router::build_gateway_router(state.clone()),
            state.clone(),
        )
    };
    let lan_peer = axum::extract::connect_info::MockConnectInfo(std::net::SocketAddr::from((
        [192, 168, 1, 50],
        50000,
    )));
    let get = |path: &str, origin: Option<&str>| {
        let mut builder = Request::builder().method("GET").uri(path);
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        builder.body(Body::empty()).unwrap()
    };

    for path in ["/health", "/v1/healthz", "/v1/readyz"] {
        for router in [primary(), primary().layer(lan_peer)] {
            let status = router
                .oneshot(get(path, Some("https://dashboard.example")))
                .await
                .unwrap()
                .status();
            assert_ne!(status, StatusCode::FORBIDDEN, "{path} must not be guarded");
            assert!(status.is_success() || status == StatusCode::SERVICE_UNAVAILABLE);
        }
    }

    for router in [primary(), primary().layer(lan_peer)] {
        let status = router
            .oneshot(get("/v1/upstreams", None))
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::FORBIDDEN, "management fails closed");
    }
}

#[test]
fn link_matcher_preserves_path_query_case_trailing_slash_and_dcc_type() {
    let entry = UpstreamEntry {
        name: "maya-2027".into(),
        url: "http://127.0.0.1:27210/Mcp?Token=AbC".into(),
        dcc_type: "maya".into(),
        headers: Default::default(),
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };

    let make_instance = |dcc_type: &str, bridge_url: &str| {
        let mut instance =
            dcc_mcp_transport::discovery::types::ServiceEntry::new(dcc_type, "127.0.0.1", 18_812);
        instance
            .metadata
            .insert(META_BRIDGE_STATE.into(), "serving".into());
        instance
            .metadata
            .insert(META_BRIDGE_URL.into(), bridge_url.into());
        instance
    };

    // Case-different path or query, or extra trailing slash, must NOT match.
    assert_eq!(
        super::registry::resolve_native_link(
            &entry,
            &[make_instance(
                "maya",
                "http://127.0.0.1:27210/mcp?Token=AbC"
            )],
        ),
        super::registry::NativeLink::Unlinked
    );
    assert_eq!(
        super::registry::resolve_native_link(
            &entry,
            &[make_instance(
                "maya",
                "http://127.0.0.1:27210/Mcp?token=abc"
            )],
        ),
        super::registry::NativeLink::Unlinked
    );
    assert_eq!(
        super::registry::resolve_native_link(
            &entry,
            &[make_instance(
                "maya",
                "http://127.0.0.1:27210/Mcp/?Token=AbC"
            )],
        ),
        super::registry::NativeLink::Unlinked
    );
    // Different DCC type must NOT match even with an identical URL.
    assert_eq!(
        super::registry::resolve_native_link(
            &entry,
            &[make_instance(
                "blender",
                "http://127.0.0.1:27210/Mcp?Token=AbC"
            )],
        ),
        super::registry::NativeLink::Unlinked
    );
    // Scheme/host case-insensitivity still matches when DCC type and path/query match.
    let exact = make_instance("maya", "HTTP://127.0.0.1:27210/Mcp?Token=AbC");
    assert_eq!(
        super::registry::resolve_native_link(&entry, std::slice::from_ref(&exact)),
        super::registry::NativeLink::Linked(exact.instance_id)
    );
    assert_eq!(
        super::registry::linked_instance_for(&entry, std::slice::from_ref(&exact)),
        Some(exact.instance_id)
    );
}

#[tokio::test]
async fn ambiguous_native_bridge_links_are_rejected_before_dispatch() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let registry_dir = tempfile::tempdir().unwrap();
    let state = registry_state(dir.path(), registry_dir.path());

    let mut instance_a =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_812);
    instance_a.lease_owner = Some("agent-a".into());
    instance_a.lease_expires_at = Some(SystemTime::now() + Duration::from_secs(300));
    instance_a
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance_a
        .metadata
        .insert(META_BRIDGE_URL.into(), mock.url.clone());

    let mut instance_b =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_813);
    instance_b
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance_b
        .metadata
        .insert(META_BRIDGE_URL.into(), mock.url.clone());

    state.registry.register(instance_a.clone()).unwrap();
    state.registry.register(instance_b.clone()).unwrap();

    let entry = entry_for(&mock);
    assert_eq!(
        super::registry::resolve_native_link(&entry, &[instance_a, instance_b]),
        super::registry::NativeLink::Ambiguous
    );
    assert_eq!(
        super::registry::linked_instance_for(&entry, &state.all_instances_async().await),
        None
    );

    state.upstreams.upsert(entry.clone()).unwrap();
    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );
    let (status, body) =
        post_json(app, "/v1/call", json!({"tool_slug": slug, "arguments": {}})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body.to_string().contains("upstream-ambiguous-link"),
        "{body}"
    );
    assert!(mock.calls().is_empty());
}

#[tokio::test]
async fn dispatch_validates_current_association_when_link_appears_or_changes() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let registry_dir = tempfile::tempdir().unwrap();
    let state = registry_state(dir.path(), registry_dir.path());

    let entry = entry_for(&mock);
    state.upstreams.upsert(entry.clone()).unwrap();
    let app = crate::gateway::router::build_gateway_router(state.clone());

    // Search while unlinked.
    let (status, _) = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A leased instance registers after the snapshot was indexed.
    let mut instance_a =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_812);
    instance_a.lease_owner = Some("agent-a".into());
    instance_a.lease_expires_at = Some(SystemTime::now() + Duration::from_secs(300));
    instance_a
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance_a
        .metadata
        .insert(META_BRIDGE_URL.into(), mock.url.clone());
    state.registry.register(instance_a.clone()).unwrap();

    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );
    // Dispatch must enforce instance_a's lease even before a new search.
    let (status, body) = post_json(
        app.clone(),
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("instance-leased"), "{body}");
    assert!(mock.calls().is_empty());

    // Re-index linked to instance_a, then replace instance_a with instance_b.
    state
        .upstreams
        .reconcile_links(&state.all_instances_async().await)
        .await;
    state.registry.deregister(&instance_a.key()).unwrap();

    let mut instance_b =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_813);
    instance_b
        .metadata
        .insert(META_BRIDGE_STATE.into(), "serving".into());
    instance_b
        .metadata
        .insert(META_BRIDGE_URL.into(), mock.url.clone());
    state.registry.register(instance_b).unwrap();

    let (status, body) = post_json(
        app,
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}, "meta": {"lease_owner": "agent-a"}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("upstream-link-changed"), "{body}");
    assert!(mock.calls().is_empty());
}

async fn wait_for_sessions_drained(mock: &super::mock_bridge::MockBridge, expected_deletes: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if mock.active_session_count() == 0 && mock.delete_count() >= expected_deletes {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(mock.active_session_count(), 0);
    assert_eq!(mock.delete_count(), expected_deletes);
}

#[tokio::test]
async fn stateful_upstream_sessions_are_terminated_after_discovery_and_calls() {
    let mock = super::mock_bridge::spawn_stateful_mock_bridge("t", MockToolLevel::ReadWrite).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let entry = entry_for(&mock);
    state.upstreams.upsert(entry.clone()).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_for_sessions_drained(&mock, 1).await;

    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );
    let (status, body) = post_json(
        app.clone(),
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_for_sessions_drained(&mock, 2).await;

    // Tool-level error must also terminate the short-lived session.
    let script_slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__execute_mel_script_maya",
    );
    let (status, body) = post_json(
        app,
        "/v1/call",
        json!({"tool_slug": script_slug, "arguments": {"script": "print(1)"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["isError"], true, "{body}");
    wait_for_sessions_drained(&mock, 3).await;
}

#[tokio::test]
async fn cold_discovery_timeout_still_terminates_stateful_session() {
    let mock = super::mock_bridge::spawn_stateful_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let entry = entry_for(&mock);
    state.upstreams.upsert(entry).unwrap();

    mock.hold_next_tools_list();
    state
        .upstreams
        .warm_matching_with_timeout(&[], Duration::from_millis(80), |_, _| true)
        .await;

    assert_eq!(mock.initialize_count(), 1);
    assert_eq!(mock.tools_list_count(), 1);
    wait_for_sessions_drained(&mock, 1).await;
    mock.release_tools_list();
}

#[tokio::test]
async fn slow_session_cleanup_does_not_discard_fetched_tools() {
    let mock = super::mock_bridge::spawn_stateful_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let entry = entry_for(&mock);
    state.upstreams.upsert(entry).unwrap();

    mock.hold_next_delete();
    state
        .upstreams
        .warm_matching_with_timeout(&[], Duration::from_millis(100), |_, _| true)
        .await;

    // Tools must be indexed and searchable even before DELETE finishes.
    let app = crate::gateway::router::build_gateway_router(state);
    let (status, body) = post_json(
        app,
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.to_string().contains("maya-2027__list_scene_objects"),
        "fetched tools must not be discarded while DELETE is pending: {body}"
    );

    mock.delete_held().await;
    mock.release_delete();
    wait_for_sessions_drained(&mock, 1).await;
}

#[tokio::test]
async fn cold_discovery_timeout_during_initialize_body_still_terminates_stateful_session() {
    let mock = super::mock_bridge::spawn_stateful_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let entry = entry_for(&mock);
    state.upstreams.upsert(entry).unwrap();

    mock.hold_next_initialize_body();
    state
        .upstreams
        .warm_matching_with_timeout(&[], Duration::from_millis(80), |_, _| true)
        .await;

    assert_eq!(mock.initialize_count(), 1);
    assert_eq!(mock.tools_list_count(), 0);
    wait_for_sessions_drained(&mock, 1).await;
    mock.release_initialize_body();
}
