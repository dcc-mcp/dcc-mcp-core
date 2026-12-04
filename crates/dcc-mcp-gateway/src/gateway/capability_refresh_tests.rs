use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use serde_json::json;
use tokio::sync::Notify;
use uuid::Uuid;

use super::*;
use crate::gateway::aggregator::tests::helpers::make_gateway_state;
use crate::gateway::capability_service::{call_service, describe_tool_full};

async fn spawn_mock_dcc_backend(
    dcc: &'static str,
    action: &'static str,
    etag: Option<&'static str>,
    calls: Arc<AtomicUsize>,
) -> (u16, tokio::sync::oneshot::Sender<()>) {
    let app = Router::new()
        .route(
            "/health",
            axum::routing::get(|| async { Json(json!({"ok": true})) }),
        )
        .route(
            "/v1/search",
            post(move |headers: HeaderMap| {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    if let Some(expected_etag) = etag
                        && let Some(inm) = headers
                            .get(header::IF_NONE_MATCH)
                            .and_then(|v| v.to_str().ok())
                        && inm.trim() == expected_etag
                    {
                        return (StatusCode::NOT_MODIFIED, [(header::ETAG, expected_etag)])
                            .into_response();
                    }
                    let body = Json(json!({
                        "total": 1,
                        "hits": [{
                            "skill": format!("{dcc}-kit"),
                            "action": action,
                            "summary": format!("{action} on {dcc}"),
                            "loaded": true,
                            "has_schema": false
                        }]
                    }));
                    if let Some(tag) = etag {
                        (StatusCode::OK, [(header::ETAG, tag)], body).into_response()
                    } else {
                        (StatusCode::OK, body).into_response()
                    }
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
    (port, tx)
}

fn register_dcc(reg: &FileRegistry, dcc: &str, port: u16) -> Uuid {
    let mut entry = ServiceEntry::new(dcc, "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry.clone()).unwrap();
    entry.instance_id
}

#[tokio::test]
async fn single_flight_coalesces_concurrent_full_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let first_entered = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());
    let maya_calls = Arc::new(AtomicUsize::new(0));
    let ps_calls = Arc::new(AtomicUsize::new(0));

    let first_entered_route = first_entered.clone();
    let release_first_route = release_first.clone();
    let maya_calls_route = maya_calls.clone();
    let maya_app = Router::new().route(
        "/v1/search",
        post(move || {
            let calls = maya_calls_route.clone();
            let entered = first_entered_route.clone();
            let release = release_first_route.clone();
            async move {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    entered.notify_waiters();
                    release.notified().await;
                }
                Json(json!({
                    "total": 1,
                    "hits": [{"skill": "maya-geo", "action": "create_sphere", "summary": "sphere", "loaded": true}]
                }))
            }
        }),
    );
    let maya_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let maya_port = maya_listener.local_addr().unwrap().port();
    let (maya_tx, maya_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(maya_listener, maya_app)
            .with_graceful_shutdown(async {
                let _ = maya_rx.await;
            })
            .await
            .ok();
    });

    let (ps_port, ps_tx) =
        spawn_mock_dcc_backend("photoshop", "apply_lut", None, ps_calls.clone()).await;
    register_dcc(&reg, "maya", maya_port);
    register_dcc(&reg, "photoshop", ps_port);
    let gs = make_gateway_state(reg).await;

    let mut handles = Vec::new();
    for _ in 0..8 {
        let state = gs.clone();
        handles.push(tokio::spawn(async move {
            refresh_all_live_backends_now(&state, RefreshReason::Periodic).await;
        }));
    }
    first_entered.notified().await;
    // Queue another Periodic while the first flight is mid-flight -> coalesces cleanly.
    let extra_state = gs.clone();
    let extra = tokio::spawn(async move {
        refresh_all_live_backends_now(&extra_state, RefreshReason::Periodic).await;
    });
    tokio::task::yield_now().await;
    release_first.notify_waiters();

    for h in handles {
        h.await.unwrap();
    }
    extra.await.unwrap();

    assert_eq!(maya_calls.load(Ordering::SeqCst), 1);
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);

    // A ToolsListChanged arrival while mid-flight must trigger one trailing rerun.
    let n2_entered = Arc::new(Notify::new());
    let n2_release = Arc::new(Notify::new());
    let trailing_calls = Arc::new(AtomicUsize::new(0));
    let t_entered = n2_entered.clone();
    let t_release = n2_release.clone();
    let t_calls = trailing_calls.clone();
    let blender_app = Router::new().route(
        "/v1/search",
        post(move || {
            let calls = t_calls.clone();
            let entered = t_entered.clone();
            let release = t_release.clone();
            async move {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    entered.notify_waiters();
                    release.notified().await;
                }
                Json(json!({"total": 0, "hits": []}))
            }
        }),
    );
    let bl_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bl_port = bl_listener.local_addr().unwrap().port();
    let (bl_tx, bl_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(bl_listener, blender_app)
            .with_graceful_shutdown(async {
                let _ = bl_rx.await;
            })
            .await
            .ok();
    });
    register_dcc(&gs.registry, "blender", bl_port);

    let s1 = gs.clone();
    let f1 = tokio::spawn(async move {
        refresh_all_live_backends_now(&s1, RefreshReason::Periodic).await;
    });
    n2_entered.notified().await;
    let s2 = gs.clone();
    let f2 = tokio::spawn(async move {
        refresh_all_live_backends_now(&s2, RefreshReason::ToolsListChanged).await;
    });
    tokio::task::yield_now().await;
    n2_release.notify_waiters();
    f1.await.unwrap();
    f2.await.unwrap();
    assert_eq!(trailing_calls.load(Ordering::SeqCst), 2);

    let _ = maya_tx.send(());
    let _ = ps_tx.send(());
    let _ = bl_tx.send(());
}

#[tokio::test]
async fn buffer_unordered_caps_concurrent_backend_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut stops = Vec::new();

    for i in 0..20usize {
        let inf = inflight.clone();
        let pk = peak.clone();
        let app = Router::new().route(
            "/v1/search",
            post(move || {
                let inf = inf.clone();
                let pk = pk.clone();
                async move {
                    let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                    pk.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    inf.fetch_sub(1, Ordering::SeqCst);
                    Json(json!({
                        "total": 1,
                        "hits": [{"skill": "batch", "action": format!("op_{i}"), "summary": "op", "loaded": true}]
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
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
        entry.status = ServiceStatus::Available;
        reg.register(entry).unwrap();
    }

    let gs = make_gateway_state(reg).await;
    refresh_all_live_backends_now(&gs, RefreshReason::InstanceJoined).await;

    let observed_peak = peak.load(Ordering::SeqCst);
    assert!(
        (2..=MAX_CONCURRENT_BACKEND_REFRESHES).contains(&observed_peak),
        "peak concurrent backend refreshes {observed_peak} exceeded cap {MAX_CONCURRENT_BACKEND_REFRESHES}"
    );
    assert_eq!(gs.capability_index.instance_count(), 20);
    assert_eq!(gs.capability_index.total_records(), 40);
    for tx in stops {
        let _ = tx.send(());
    }
}

#[tokio::test]
async fn etag_304_not_modified_skips_index_upsert_and_preserves_revision() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let (port, stop) =
        spawn_mock_dcc_backend("photoshop", "apply_lut", Some("\"v1-etag\""), calls.clone()).await;
    let iid = register_dcc(&reg, "photoshop", port);
    let gs = make_gateway_state(reg).await;

    refresh_all_live_backends_now(&gs, RefreshReason::InstanceJoined).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let rev1 = gs.capability_index.current_revision();
    let gen1 = gs.capability_index.generation();
    assert_eq!(gs.capability_index.total_records(), 2);
    assert_eq!(
        gs.capability_index.etag_for(iid).as_deref(),
        Some("\"v1-etag\"")
    );

    refresh_all_live_backends_now(&gs, RefreshReason::ToolsListChanged).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(gs.capability_index.current_revision(), rev1);
    assert_eq!(gs.capability_index.generation(), gen1);
    assert_eq!(gs.capability_index.total_records(), 2);

    let _ = stop.send(());
}

#[tokio::test]
async fn targeted_slug_refresh_ignores_malformed_and_unrelated_dccs() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let maya_calls = Arc::new(AtomicUsize::new(0));
    let ps_calls = Arc::new(AtomicUsize::new(0));
    let (maya_port, maya_stop) =
        spawn_mock_dcc_backend("maya", "create_sphere", None, maya_calls.clone()).await;
    let (ps_port, ps_stop) =
        spawn_mock_dcc_backend("photoshop", "apply_lut", None, ps_calls.clone()).await;
    let _maya_id = register_dcc(&reg, "maya", maya_port);
    let ps_id = register_dcc(&reg, "photoshop", ps_port);
    let gs = make_gateway_state(reg).await;

    // Malformed slug triggers zero HTTP calls on refresh or describe/call.
    refresh_for_slug(&gs, "invalid_slug").await;
    let err = describe_tool_full(&gs, "invalid_slug").await.unwrap_err();
    assert_eq!(err.kind, "unknown-slug");
    assert_eq!(maya_calls.load(Ordering::SeqCst), 0);
    assert_eq!(ps_calls.load(Ordering::SeqCst), 0);

    // Targeted slug miss refreshes ONLY photoshop, not maya.
    let ps_id8 = ps_id.simple().to_string()[..8].to_string();
    refresh_for_slug(&gs, &format!("photoshop.{ps_id8}.apply_lut")).await;
    assert_eq!(ps_calls.load(Ordering::SeqCst), 1);
    assert_eq!(maya_calls.load(Ordering::SeqCst), 0);

    // 0-tool live instance slug must classify as unknown-slug (not instance-offline).
    let empty_app = Router::new().route(
        "/v1/search",
        post(|| async { Json(json!({"total": 0, "hits": []})) }),
    );
    let empty_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let empty_port = empty_listener.local_addr().unwrap().port();
    let (empty_tx, empty_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(empty_listener, empty_app)
            .with_graceful_shutdown(async {
                let _ = empty_rx.await;
            })
            .await
            .ok();
    });
    let empty_id = register_dcc(&gs.registry, "photoshop", empty_port);
    let empty_id8 = empty_id.simple().to_string()[..8].to_string();
    let empty_slug = format!("photoshop.{empty_id8}.missing_tool");
    let desc_err = describe_tool_full(&gs, &empty_slug).await.unwrap_err();
    assert_eq!(desc_err.kind, "unknown-slug");
    assert_eq!(desc_err.retryable, Some(false));
    let call_err = call_service(&gs, &empty_slug, json!({}), None, None, None)
        .await
        .unwrap_err();
    assert_eq!(call_err.kind, "unknown-slug");
    assert_eq!(call_err.retryable, Some(false));

    let _ = maya_stop.send(());
    let _ = ps_stop.send(());
    let _ = empty_tx.send(());
}
