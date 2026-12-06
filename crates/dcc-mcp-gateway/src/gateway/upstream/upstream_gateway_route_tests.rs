//! Gateway-route tests: import → search → describe → call through the real
//! `/v1/*` handlers, using the mock Maya bridge as the upstream.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::config::UpstreamEntry;
use super::mock_bridge::{MockBridge, MockToolLevel, spawn_mock_bridge};
use super::registry::UpstreamHandle;
use crate::gateway::state::GatewayState;

pub(super) fn state_with_upstreams(config_dir: &std::path::Path) -> GatewayState {
    let mut state = crate::gateway::handlers::test_gateway_state("0.0.0");
    let handle = Arc::new(UpstreamHandle::new(
        config_dir.join("upstreams.json"),
        Duration::from_secs(5),
    ));
    handle.attach_index(state.capability_index.clone());
    state.upstreams = handle;
    state
}

pub(super) fn entry_for(mock: &MockBridge) -> UpstreamEntry {
    let mut headers = std::collections::BTreeMap::new();
    headers.insert("Authorization".to_string(), mock.authorization());
    UpstreamEntry {
        name: "maya-2027".to_string(),
        url: mock.url.clone(),
        dcc_type: "maya".to_string(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: Some(3600),
        enabled: true,
    }
}

/// Upstream admin router as seen by a loopback client.
pub(super) fn local_admin_router(state: &GatewayState) -> axum::Router {
    crate::gateway::handlers::build_upstream_admin_router(state.clone()).layer(
        axum::extract::connect_info::MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            40000,
        ))),
    )
}

pub(super) async fn post_json(app: axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let is_toon = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with(crate::gateway::response_codec::TOON_MIME));
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let value = if is_toon {
        toon_format::decode_default(&String::from_utf8_lossy(&bytes)).unwrap_or(Value::Null)
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

#[tokio::test]
async fn import_search_describe_and_call_a_native_bridge() {
    let mock = spawn_mock_bridge("route-token", MockToolLevel::ReadWrite).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    state.upstreams.upsert(entry_for(&mock)).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone())
        .merge(local_admin_router(&state));

    // Search warms the upstream and returns namespaced, provenance-tagged tools.
    let (status, body) = post_json(
        app.clone(),
        "/v1/search",
        json!({"query": "list scene objects", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hits = body["hits"]
        .as_array()
        .unwrap_or_else(|| panic!("body={body}"));
    let hit = hits
        .iter()
        .find(|hit| hit["origin"]["upstream"] == json!("maya-2027"))
        .unwrap_or_else(|| panic!("no federated hit: {body}"));
    assert_eq!(hit["origin"]["native"], json!(true));
    assert_eq!(hit["origin"]["kind"], json!("external_mcp"));
    let slug = hit["tool_slug"].as_str().unwrap().to_string();
    assert!(slug.ends_with("maya-2027__list_scene_objects"), "{slug}");

    // Describe returns the upstream's own schema.
    let (status, body) = post_json(app.clone(), "/v1/describe", json!({"tool_slug": slug})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tool"]["name"], json!("maya-2027__list_scene_objects"));
    assert_eq!(body["tool"]["inputSchema"]["type"], json!("object"));

    // Call routes to the vendor tool and preserves structuredContent + _meta.
    let (status, body) = post_json(
        app.clone(),
        "/v1/call",
        json!({"tool_slug": slug, "arguments": {}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "call failed: {body}");
    assert_eq!(
        body["structuredContent"]["objects"],
        json!(["persp", "pCube1", "pSphere1"]),
        "call body: {body}"
    );
    assert_eq!(body["_meta"]["maya"]["scene"], json!("untitled.ma"));
    // Upstream provenance is added alongside the vendor `_meta`, next to the
    // same `_meta.dcc` attribution adapter calls use.
    assert_eq!(body["_meta"]["upstream"]["name"], json!("maya-2027"));
    assert_eq!(body["_meta"]["upstream"]["native"], json!(true));
}

#[tokio::test]
async fn stale_token_surfaces_actionable_error_through_v1_call() {
    let mock = spawn_mock_bridge("real-token", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let mut entry = entry_for(&mock);
    entry
        .headers
        .insert("Authorization".to_string(), "Bearer stale".to_string());
    state.upstreams.upsert(entry).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone())
        .merge(local_admin_router(&state));
    let (status, body) = post_json(
        app,
        "/v1/search",
        json!({"query": "scene", "dcc_type": "maya"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], json!(0), "no tools without a valid token");
    assert!(
        !body.to_string().contains("stale"),
        "the rejected credential must never be echoed"
    );
}

#[tokio::test]
async fn upstream_test_endpoint_explains_expired_token() {
    let mock = spawn_mock_bridge("good-token", MockToolLevel::ReadOnly).await;
    let dir = tempfile::tempdir().unwrap();
    let state = state_with_upstreams(dir.path());
    let mut entry = entry_for(&mock);
    entry.headers.insert(
        "Authorization".to_string(),
        "Bearer expired-123".to_string(),
    );
    state.upstreams.upsert(entry).unwrap();

    let app = crate::gateway::router::build_gateway_router(state.clone())
        .merge(local_admin_router(&state));
    let (status, body) = post_json(app, "/v1/upstreams/maya-2027/test", json!({})).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["probe"]["kind"], json!("upstream-auth-expired"));
    let message = body["probe"]["message"].as_str().unwrap();
    assert!(message.contains("MCP preferences"), "{message}");
    assert!(!message.contains("expired-123"));
}
