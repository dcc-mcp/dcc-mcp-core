//! Regression tests for the hardening pass on federated upstreams:
//! disable semantics, credential handling, routing, naming, import
//! atomicity, config concurrency, snapshot invalidation, refresh/removal
//! ordering, policy re-checks, leases, loopback-only management, and the
//! non-blocking search warm-up.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::http::StatusCode;
use serde_json::json;
use tower::ServiceExt;

use super::config::{UpstreamEntry, redact_entry_secrets};
use super::federation::{namespaced_tool_name, upstream_instance_id};
use super::gateway_route_tests::{entry_for, local_admin_router, post_json, state_with_upstreams};
use super::import::{UpstreamImportError, import_mcp_client_config};
use super::mock_bridge::{MockToolLevel, spawn_mock_bridge};
use super::registry::{UpstreamError, UpstreamHandle};
use crate::gateway::capability::CapabilityIndex;

pub(super) fn handle_with_index() -> (tempfile::TempDir, UpstreamHandle, Arc<CapabilityIndex>) {
    let dir = tempfile::tempdir().unwrap();
    let handle = UpstreamHandle::new(dir.path().join("upstreams.json"), Duration::from_secs(5));
    let index = Arc::new(CapabilityIndex::new());
    handle.attach_index(index.clone());
    (dir, handle, index)
}

pub(super) fn slice_len(index: &CapabilityIndex, name: &str) -> usize {
    let id = upstream_instance_id(name);
    index
        .snapshot()
        .records
        .iter()
        .filter(|record| record.instance_id == id)
        .count()
}

#[tokio::test]
async fn disabling_an_upstream_drops_its_slice_and_blocks_routing() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&mock);
    handle.upsert(entry.clone()).unwrap();
    handle.refresh(&entry, None).await.unwrap();
    assert!(slice_len(&index, &entry.name) > 0);

    handle
        .upsert(UpstreamEntry {
            enabled: false,
            ..entry.clone()
        })
        .unwrap();
    assert_eq!(slice_len(&index, &entry.name), 0, "disabled slice must go");
    assert!(!handle.is_upstream_instance(upstream_instance_id(&entry.name)));
    assert!(matches!(
        handle.routable_entry(&entry.name),
        Err(UpstreamError::Disabled(_))
    ));
    let disabled = handle.entry(&entry.name).unwrap();
    assert!(matches!(
        handle.snapshot(&disabled, None).await,
        Err(UpstreamError::Disabled(_))
    ));
    assert!(mock.calls().is_empty());
}

#[test]
fn stored_credentials_do_not_follow_a_changed_url() {
    let (_dir, handle, _index) = handle_with_index();
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer secret".to_string());
    let original = UpstreamEntry {
        name: "maya-2027".into(),
        url: "http://127.0.0.1:27210/mcp".into(),
        dcc_type: "maya".into(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    handle.upsert(original.clone()).unwrap();

    // Same URL, no headers: the stored token is kept.
    let same = handle
        .upsert(UpstreamEntry {
            headers: BTreeMap::new(),
            ..original.clone()
        })
        .unwrap();
    assert_eq!(same.headers["Authorization"], "Bearer secret");

    // New URL, no headers: the token must not be forwarded.
    let moved = handle
        .upsert(UpstreamEntry {
            url: "http://127.0.0.1:27211/mcp".into(),
            headers: BTreeMap::new(),
            ..original
        })
        .unwrap();
    assert!(moved.headers.is_empty());
}

#[test]
fn plain_http_is_only_accepted_for_loopback_hosts() {
    let entry = |url: &str| UpstreamEntry {
        name: "remote".into(),
        url: url.into(),
        dcc_type: "blender".into(),
        headers: BTreeMap::new(),
        native: false,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    assert!(entry("http://bridge.example/mcp").validate().is_err());
    assert!(entry("http://192.168.1.20:9000/mcp").validate().is_err());
    assert!(entry("https://bridge.example/mcp").validate().is_ok());
    assert!(entry("http://127.0.0.1:27210/mcp").validate().is_ok());
    assert!(entry("http://localhost:27210/mcp").validate().is_ok());
    assert!(entry("http://[::1]:27210/mcp").validate().is_ok());
}

#[test]
fn configured_header_values_are_masked_in_error_text() {
    let mut headers = BTreeMap::new();
    headers.insert("X-Api-Key".to_string(), "k-123456".to_string());
    headers.insert("Authorization".to_string(), "Bearer tok-abc".to_string());
    let entry = UpstreamEntry {
        name: "houdini-native".into(),
        url: "http://127.0.0.1:9000/mcp".into(),
        dcc_type: "houdini".into(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    let text = "denied key=k-123456 token=tok-abc auth=Bearer other-secret";
    let redacted = redact_entry_secrets(&entry, text);
    assert!(!redacted.contains("k-123456"), "{redacted}");
    assert!(!redacted.contains("tok-abc"), "{redacted}");
    assert!(!redacted.contains("other-secret"), "{redacted}");
}

#[tokio::test]
async fn echoed_non_bearer_credentials_never_reach_the_agent() {
    let mock = spawn_mock_bridge("good", MockToolLevel::ReadOnly).await;
    let mut entry = entry_for(&mock);
    entry
        .headers
        .insert("Authorization".to_string(), "Bearer stale-xyz".to_string());
    entry
        .headers
        .insert("X-Api-Key".to_string(), "api-key-987".to_string());
    let (_dir, handle, _index) = handle_with_index();
    handle.upsert(entry.clone()).unwrap();
    let err = handle.refresh(&entry, None).await.unwrap_err();
    assert_eq!(err.kind(), "upstream-auth-expired");
    let message = err.message();
    assert!(!message.contains("stale-xyz"), "{message}");
    assert!(!message.contains("api-key-987"), "{message}");
}

#[test]
fn upstream_names_cannot_contain_the_namespace_separator() {
    let entry = UpstreamEntry {
        name: "a__b".into(),
        url: "http://127.0.0.1:9000/mcp".into(),
        dcc_type: "maya".into(),
        headers: BTreeMap::new(),
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    assert!(entry.validate().is_err());

    // Names are capped so `<upstream>__<tool>` always fits the tool-name limit.
    let long = UpstreamEntry {
        name: "u".repeat(super::config::MAX_UPSTREAM_NAME_LEN + 1),
        ..entry.clone()
    };
    assert!(long.validate().is_err());
    let longest = "u".repeat(super::config::MAX_UPSTREAM_NAME_LEN);
    let tool = namespaced_tool_name(&longest, &"t".repeat(80));
    assert!(dcc_mcp_naming::validate_tool_name(&tool).is_ok(), "{tool}");
}

#[tokio::test]
async fn a_stale_entry_clone_cannot_refresh_or_restore_tools() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&mock);

    // Never configured: nothing is sent and nothing is indexed.
    assert!(matches!(
        handle.refresh(&entry, None).await,
        Err(UpstreamError::NotFound(_))
    ));
    assert_eq!(mock.request_count(), 0);

    // Configured, then removed: a clone taken before the removal is stale.
    handle.upsert(entry.clone()).unwrap();
    let stale = handle.entry(&entry.name).unwrap();
    handle.remove(&entry.name).unwrap();
    assert!(matches!(
        handle.refresh(&stale, None).await,
        Err(UpstreamError::NotFound(_))
    ));

    // Edited: the pre-edit clone is stale too.
    handle.upsert(entry.clone()).unwrap();
    let before_edit = handle.entry(&entry.name).unwrap();
    handle
        .upsert(UpstreamEntry {
            tool_ttl_secs: Some(42),
            ..entry.clone()
        })
        .unwrap();
    assert!(matches!(
        handle.refresh(&before_edit, None).await,
        Err(UpstreamError::NotFound(_))
    ));
    assert_eq!(
        mock.request_count(),
        0,
        "stale clones never contact the upstream"
    );
    assert_eq!(slice_len(&index, &entry.name), 0);
}

#[test]
fn long_native_names_with_a_shared_prefix_stay_distinct() {
    let shared = "x".repeat(70);
    let first = format!("{shared}_alpha");
    let second = format!("{shared}_beta");
    let a = namespaced_tool_name("maya-2027", &first);
    let b = namespaced_tool_name("maya-2027", &second);
    assert_ne!(a, b);
    for name in [&a, &b] {
        assert!(name.len() <= dcc_mcp_naming::MAX_TOOL_NAME_LEN, "{name}");
        assert!(dcc_mcp_naming::validate_tool_name(name).is_ok(), "{name}");
        assert!(name.starts_with("maya-2027__"));
    }
    // Stable across calls (slugs survive restarts).
    assert_eq!(a, namespaced_tool_name("maya-2027", &first));
}

#[test]
fn multi_server_imports_reject_name_override_and_duplicates() {
    let raw = r#"{"mcpServers": {
        "a": {"url": "http://127.0.0.1:9001/mcp"},
        "b": {"url": "http://127.0.0.1:9002/mcp"}
    }}"#;
    assert_eq!(
        import_mcp_client_config(raw, Some("one"), Some("maya")).unwrap_err(),
        UpstreamImportError::AmbiguousNameOverride(2)
    );
    assert_eq!(
        import_mcp_client_config(raw, None, Some("maya"))
            .unwrap()
            .len(),
        2
    );

    let (_dir, handle, _index) = handle_with_index();
    let duplicate = import_mcp_client_config(raw, None, Some("maya"))
        .unwrap()
        .into_iter()
        .map(|item| UpstreamEntry {
            name: "same".into(),
            ..item.entry
        })
        .collect();
    assert!(matches!(
        handle.upsert_many(duplicate),
        Err(UpstreamError::Invalid(_))
    ));
    assert!(
        handle.entries().is_empty(),
        "a rejected batch writes nothing"
    );
}

#[test]
fn concurrent_upserts_never_drop_each_others_entries() {
    let (_dir, handle, _index) = handle_with_index();
    std::thread::scope(|scope| {
        for n in 0..16u16 {
            let handle = handle.clone();
            scope.spawn(move || {
                handle
                    .upsert(UpstreamEntry {
                        name: format!("up-{n}"),
                        url: format!("http://127.0.0.1:{}/mcp", 20000 + n),
                        dcc_type: "maya".into(),
                        headers: BTreeMap::new(),
                        native: false,
                        protocol_version: None,
                        tool_ttl_secs: None,
                        enabled: true,
                    })
                    .unwrap();
            });
        }
    });
    assert_eq!(handle.entries().len(), 16);
    handle.reload().unwrap();
    assert_eq!(handle.entries().len(), 16, "every write reached disk");
}

#[tokio::test]
async fn changing_an_upstream_url_invalidates_its_cached_snapshot() {
    let first = spawn_mock_bridge("t1", MockToolLevel::ReadOnly).await;
    let second = spawn_mock_bridge("t2", MockToolLevel::ReadWrite).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&first);
    handle.upsert(entry.clone()).unwrap();
    let before = handle.snapshot(&entry, None).await.unwrap();
    assert!(
        before
            .tools
            .iter()
            .all(|t| t.native_name != "set_frame_range")
    );

    let moved = handle.upsert(entry_for(&second)).unwrap();
    assert_eq!(
        slice_len(&index, &moved.name),
        0,
        "old tools leave the index"
    );
    let after = handle.snapshot(&moved, None).await.unwrap();
    assert!(
        after
            .tools
            .iter()
            .any(|t| t.native_name == "set_frame_range")
    );
    assert_eq!(second.tools_list_count(), 1);
}

#[tokio::test]
async fn a_refresh_finishing_after_removal_does_not_restore_tools() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&mock);
    handle.upsert(entry.clone()).unwrap();

    mock.hold_next_tools_list();
    let pending = {
        let handle = handle.clone();
        let entry = entry.clone();
        tokio::spawn(async move { handle.refresh(&entry, None).await })
    };
    mock.tools_list_held().await;
    handle.remove(&entry.name).unwrap();
    mock.release_tools_list();

    let result = pending.await.unwrap();
    assert!(
        matches!(result, Err(UpstreamError::NotFound(_))),
        "{result:?}"
    );
    assert_eq!(slice_len(&index, &entry.name), 0);
}

#[tokio::test]
async fn a_refresh_of_an_entry_removed_before_it_starts_sends_nothing() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let (_dir, handle, index) = handle_with_index();
    let entry = entry_for(&mock);
    handle.upsert(entry.clone()).unwrap();
    let stale = handle.entry(&entry.name).unwrap();
    handle.remove(&entry.name).unwrap();

    let result = handle.refresh(&stale, None).await;
    assert!(
        matches!(result, Err(UpstreamError::NotFound(_))),
        "{result:?}"
    );
    assert_eq!(mock.request_count(), 0, "no request for a removed upstream");
    assert_eq!(slice_len(&index, &entry.name), 0);
}

#[tokio::test]
async fn a_dead_upstream_does_not_stall_every_search() {
    let mock = spawn_mock_bridge("good", MockToolLevel::ReadOnly).await;
    let (_dir, handle, _index) = handle_with_index();
    let mut entry = entry_for(&mock);
    entry
        .headers
        .insert("Authorization".to_string(), "Bearer wrong".to_string());
    handle.upsert(entry).unwrap();

    // A DCC filter that excludes the bucket skips the upstream entirely.
    handle
        .warm_matching(&[], |entry, _| entry.dcc_type == "blender")
        .await;
    assert_eq!(mock.request_count(), 0, "filtered-out upstream untouched");

    handle.warm_all(&[]).await;
    let attempts = mock.request_count();
    assert_eq!(attempts, 1);

    let started = Instant::now();
    for _ in 0..5 {
        handle.warm_all(&[]).await;
    }
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(
        mock.request_count(),
        attempts,
        "failed upstream is backed off"
    );
}

#[tokio::test]
async fn read_only_policy_uses_the_definition_that_is_dispatched() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_with_upstreams(dir.path());
    state.policy = Arc::new(crate::gateway::GatewayPolicy {
        read_only: true,
        ..Default::default()
    });
    let entry = UpstreamEntry {
        tool_ttl_secs: Some(1),
        ..entry_for(&mock)
    };
    state.upstreams.upsert(entry.clone()).unwrap();
    state.upstreams.refresh(&entry, None).await.unwrap();
    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );

    // The vendor flips the tool to mutating after it was indexed read-only.
    mock.set_scene_list_read_only(false);
    tokio::time::sleep(Duration::from_millis(1100)).await;

    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) =
        post_json(app, "/v1/call", json!({"tool_slug": slug, "arguments": {}})).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("policy-denied"), "{body}");
    assert!(mock.calls().is_empty(), "the mutating tool must not run");
}

#[tokio::test]
async fn native_calls_honour_the_linked_instance_lease() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let registry_dir = tempfile::tempdir().unwrap();
    let mut state = state_with_upstreams(dir.path());
    state.registry = Arc::new(
        dcc_mcp_transport::discovery::file_registry::FileRegistry::new(registry_dir.path())
            .unwrap(),
    );

    let mut instance =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 18_812);
    instance.lease_owner = Some("agent-a".into());
    instance.lease_expires_at = Some(SystemTime::now() + Duration::from_secs(300));
    state.registry.register(instance.clone()).unwrap();

    let entry = entry_for(&mock);
    state.upstreams.upsert(entry.clone()).unwrap();
    state
        .upstreams
        .refresh(&entry, Some(instance.instance_id))
        .await
        .unwrap();
    let slug = crate::gateway::capability::tool_slug(
        "maya",
        &upstream_instance_id(&entry.name),
        "maya-2027__list_scene_objects",
    );

    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) = post_json(
        app.clone(),
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}}),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("instance-leased"), "{body}");
    assert!(mock.calls().is_empty());

    let (status, body) = post_json(
        app,
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}, "meta": {"lease_owner": "agent-a"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.calls().len(), 1);
}

#[tokio::test]
async fn policy_hidden_dcc_upstreams_are_never_contacted() {
    let mock = spawn_mock_bridge("t", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_with_upstreams(dir.path());
    state.policy = Arc::new(crate::gateway::GatewayPolicy {
        allowed_dcc_types: vec!["blender".into()],
        ..Default::default()
    });
    state.upstreams.upsert(entry_for(&mock)).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone());
    let (status, body) = post_json(app, "/v1/search", json!({"query": "scene"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        mock.request_count(),
        0,
        "credentials must not be sent to an upstream whose DCC the policy hides"
    );
}

#[tokio::test]
async fn management_routes_reject_non_loopback_peers() {
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let request = || {
        axum::http::Request::builder()
            .method("GET")
            .uri("/v1/upstreams")
            .body(axum::body::Body::empty())
            .unwrap()
    };

    let lan = crate::gateway::handlers::build_upstream_admin_router(state.clone()).layer(
        axum::extract::connect_info::MockConnectInfo(std::net::SocketAddr::from((
            [192, 168, 1, 50],
            50000,
        ))),
    );
    assert_eq!(
        lan.oneshot(request()).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let unknown = crate::gateway::handlers::build_upstream_admin_router(state.clone());
    assert_eq!(
        unknown.oneshot(request()).await.unwrap().status(),
        StatusCode::FORBIDDEN,
        "missing peer info fails closed"
    );

    let local = local_admin_router(&state);
    assert_eq!(
        local.oneshot(request()).await.unwrap().status(),
        StatusCode::OK
    );
}
