use std::sync::Arc;

use axum::Router;
use axum::routing::post;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::*;
use crate::gateway::aggregator::tests::helpers::make_gateway_state;
use crate::gateway::handlers::mcp_impl::JsonRpcRequest;

fn subscribe_req(client_uri: &str) -> JsonRpcRequest {
    JsonRpcRequest {
        jsonrpc: Some("2.0".to_string()),
        id: Some(json!(42)),
        method: "resources/subscribe".to_string(),
        params: Some(json!({ "uri": client_uri })),
    }
}

async fn spawn_slow_subscribe_backend(
    entered: Arc<Notify>,
    release: Arc<Notify>,
    fail_subscribe: bool,
) -> (u16, tokio::sync::oneshot::Sender<()>) {
    let app = Router::new()
        .route(
            "/mcp",
            post(move |axum::Json(body): axum::Json<Value>| {
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                    let id = body.get("id").cloned().unwrap_or(json!(1));
                    match method {
                        "initialize" => (
                            [("Mcp-Session-Id", "backend-sess-1")],
                            axum::Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                            })),
                        )
                            .into_response(),
                        "notifications/initialized" => {
                            axum::http::StatusCode::ACCEPTED.into_response()
                        }
                        "resources/subscribe" => {
                            entered.notify_waiters();
                            release.notified().await;
                            if fail_subscribe {
                                axum::Json(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": {"code": -32000, "message": "backend rejected subscribe"}
                                }))
                                .into_response()
                            } else {
                                axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                                    .into_response()
                            }
                        }
                        _ => axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/mcp",
            axum::routing::get(|| async {
                let stream = futures::stream::pending::<Result<axum::response::sse::Event, std::convert::Infallible>>();
                axum::response::sse::Sse::new(stream).into_response()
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

#[tokio::test]
async fn resource_subscription_rolls_back_both_stores_on_backend_error_and_cancellation() {
    // Case 1: Backend returns JSON-RPC error -> both subscriber route & gs.resource_subscriptions stay clean.
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (port, stop) = spawn_slow_subscribe_backend(entered.clone(), release.clone(), true).await;

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry.clone()).unwrap();
    let gs = make_gateway_state(reg.clone()).await;

    let id8 = entry.instance_id.simple().to_string()[..8].to_string();
    let backend_url = crate::gateway::http_registration::entry_discovery_mcp_url(&entry);
    let client_uri = format!("file://{id8}/scene.ma");
    let req = subscribe_req(&client_uri);

    // Pre-release immediately for error case
    release.notify_waiters();
    let gs_err = gs.clone();
    let resp_task = tokio::spawn(async move {
        handle_resource_subscription(&gs_err, json!(1), &req, "client-sess-err", true).await
    });
    entered.notified().await;
    release.notify_waiters();
    let resp = resp_task.await.unwrap();
    assert!(resp.get("error").is_some());
    assert!(gs.resource_subscriptions.read().await.is_empty());
    assert!(
        !gs.subscriber
            .inner
            .resource_subscriptions
            .contains_key(&(backend_url.clone(), "file://scene.ma".to_string()))
    );
    let _ = stop.send(());

    // Case 2: Caller cancels/drops future mid-.await -> RAII guard unbinds subscriber route & resource_subscriptions stays empty.
    let entered2 = Arc::new(Notify::new());
    let release2 = Arc::new(Notify::new());
    let (port2, stop2) =
        spawn_slow_subscribe_backend(entered2.clone(), release2.clone(), false).await;
    let mut entry2 = ServiceEntry::new("photoshop", "127.0.0.1", port2);
    entry2.status = ServiceStatus::Available;
    reg.register(entry2.clone()).unwrap();

    let id8_2 = entry2.instance_id.simple().to_string()[..8].to_string();
    let backend_url2 = crate::gateway::http_registration::entry_discovery_mcp_url(&entry2);
    let client_uri2 = format!("file://{id8_2}/doc.psd");
    let req2 = subscribe_req(&client_uri2);

    tokio::select! {
        _ = handle_resource_subscription(&gs, json!(2), &req2, "client-sess-cancel", true) => {
            panic!("backend was supposed to stay blocked until cancellation");
        }
        _ = entered2.notified() => {}
    }

    assert!(
        gs.resource_subscriptions
            .read()
            .await
            .get("client-sess-cancel")
            .is_none(),
        "resource_subscriptions must not leak after cancelled subscribe"
    );
    assert!(
        !gs.subscriber
            .inner
            .resource_subscriptions
            .contains_key(&(backend_url2, "file://doc.psd".to_string())),
        "RAII guard must unbind subscriber resource route on future drop"
    );
    release2.notify_waiters();
    let _ = stop2.send(());
}

#[tokio::test]
async fn duplicate_resource_subscribe_failure_and_cancellation_keep_active_subscription() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let sub_calls = Arc::new(AtomicUsize::new(0));
    let cancel_entered = Arc::new(Notify::new());
    let cancel_release = Arc::new(Notify::new());

    let sub_calls_route = sub_calls.clone();
    let cancel_entered_route = cancel_entered.clone();
    let cancel_release_route = cancel_release.clone();
    let app = Router::new()
        .route(
            "/mcp",
            post(move |axum::Json(body): axum::Json<Value>| {
                let sub_calls = sub_calls_route.clone();
                let cancel_entered = cancel_entered_route.clone();
                let cancel_release = cancel_release_route.clone();
                async move {
                    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                    let id = body.get("id").cloned().unwrap_or(json!(1));
                    match method {
                        "initialize" => (
                            [("Mcp-Session-Id", "backend-sess-dup")],
                            axum::Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                            })),
                        )
                            .into_response(),
                        "notifications/initialized" => {
                            axum::http::StatusCode::ACCEPTED.into_response()
                        }
                        "resources/subscribe" => {
                            let n = sub_calls.fetch_add(1, Ordering::SeqCst) + 1;
                            match n {
                                1 | 3 => axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                                    .into_response(),
                                2 => axum::Json(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": {"code": -32000, "message": "transient duplicate subscribe failure"}
                                }))
                                .into_response(),
                                _ => {
                                    cancel_entered.notify_waiters();
                                    cancel_release.notified().await;
                                    axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                                        .into_response()
                                }
                            }
                        }
                        _ => axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/mcp",
            axum::routing::get(|| async {
                let stream = futures::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >();
                axum::response::sse::Sse::new(stream).into_response()
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry.clone()).unwrap();
    let gs = make_gateway_state(reg).await;

    let id8 = entry.instance_id.simple().to_string()[..8].to_string();
    let backend_url = crate::gateway::http_registration::entry_discovery_mcp_url(&entry);
    let client_uri = format!("file://{id8}/scene.ma");
    let route_key = (backend_url.clone(), "file://scene.ma".to_string());

    // 1. Initial subscribe succeeds and binds route.
    let resp1 = handle_resource_subscription(
        &gs,
        json!(1),
        &subscribe_req(&client_uri),
        "client-dup",
        true,
    )
    .await;
    assert!(
        resp1.get("error").is_none(),
        "initial subscribe failed: {resp1}"
    );
    assert!(
        gs.subscriber
            .inner
            .resource_subscriptions
            .contains_key(&route_key)
    );

    // 2. Duplicate subscribe fails -> existing active route MUST stay bound!
    let resp2 = handle_resource_subscription(
        &gs,
        json!(2),
        &subscribe_req(&client_uri),
        "client-dup",
        true,
    )
    .await;
    assert!(
        resp2.get("error").is_some(),
        "expected backend error on retry"
    );
    assert!(
        gs.subscriber
            .inner
            .resource_subscriptions
            .get(&route_key)
            .is_some_and(|set| set.iter().any(|r| r.client_session_id == "client-dup")),
        "failed duplicate subscribe must NOT unbind existing active subscription"
    );
    assert!(
        gs.resource_subscriptions
            .read()
            .await
            .get("client-dup")
            .is_some_and(|uris| uris.contains(&client_uri)),
        "resource_subscriptions must keep active URI"
    );

    // 3. Duplicate subscribe succeeds -> existing active route MUST stay bound!
    let resp3 = handle_resource_subscription(
        &gs,
        json!(3),
        &subscribe_req(&client_uri),
        "client-dup",
        true,
    )
    .await;
    assert!(
        resp3.get("error").is_none(),
        "retry subscribe failed: {resp3}"
    );
    assert!(
        gs.subscriber
            .inner
            .resource_subscriptions
            .get(&route_key)
            .is_some_and(|set| set.iter().any(|r| r.client_session_id == "client-dup")),
        "successful duplicate subscribe must NOT unbind existing active subscription"
    );

    // 4. Duplicate subscribe cancelled mid-.await -> existing active route MUST stay bound!
    let req4 = subscribe_req(&client_uri);
    tokio::select! {
        _ = handle_resource_subscription(&gs, json!(4), &req4, "client-dup", true) => {
            panic!("backend was supposed to block until cancellation");
        }
        _ = cancel_entered.notified() => {}
    }
    assert!(
        gs.subscriber
            .inner
            .resource_subscriptions
            .get(&route_key)
            .is_some_and(|set| set.iter().any(|r| r.client_session_id == "client-dup")),
        "cancelled duplicate subscribe must NOT unbind existing active subscription"
    );

    cancel_release.notify_waiters();
    let _ = stop.send(());
}

#[tokio::test]
async fn concurrent_duplicate_resource_subscribe_race_keeps_active_subscription() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let sub_calls = Arc::new(AtomicUsize::new(0));
    let req_a_entered = Arc::new(Notify::new());
    let req_a_release = Arc::new(Notify::new());

    let sub_calls_route = sub_calls.clone();
    let req_a_entered_route = req_a_entered.clone();
    let req_a_release_route = req_a_release.clone();
    let app = Router::new()
        .route(
            "/mcp",
            post(move |axum::Json(body): axum::Json<Value>| {
                let sub_calls = sub_calls_route.clone();
                let req_a_entered = req_a_entered_route.clone();
                let req_a_release = req_a_release_route.clone();
                async move {
                    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                    let id = body.get("id").cloned().unwrap_or(json!(1));
                    match method {
                        "initialize" => (
                            [("Mcp-Session-Id", "backend-sess-race")],
                            axum::Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                            })),
                        )
                            .into_response(),
                        "notifications/initialized" => {
                            axum::http::StatusCode::ACCEPTED.into_response()
                        }
                        "resources/subscribe" => {
                            let n = sub_calls.fetch_add(1, Ordering::SeqCst) + 1;
                            if n == 1 {
                                // Req A pauses mid-.await while Req B completes first.
                                req_a_entered.notify_waiters();
                                req_a_release.notified().await;
                            }
                            axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                                .into_response()
                        }
                        _ => axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/mcp",
            axum::routing::get(|| async {
                let stream = futures::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >();
                axum::response::sse::Sse::new(stream).into_response()
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry.clone()).unwrap();
    let gs = make_gateway_state(reg).await;

    let id8 = entry.instance_id.simple().to_string()[..8].to_string();
    let backend_url = crate::gateway::http_registration::entry_discovery_mcp_url(&entry);
    let client_uri = format!("file://{id8}/scene.ma");
    let route_key = (backend_url.clone(), "file://scene.ma".to_string());

    // Spawn Req A and wait until it is blocked inside backend `resources/subscribe`.
    let gs_a = gs.clone();
    let req_a = subscribe_req(&client_uri);
    let mut task_a = tokio::spawn(async move {
        handle_resource_subscription(&gs_a, json!(1), &req_a, "sess-race", true).await
    });
    req_a_entered.notified().await;

    // Concurrent Req B arrives for the same session & URI and completes Ok({}).
    let resp_b = handle_resource_subscription(
        &gs,
        json!(2),
        &subscribe_req(&client_uri),
        "sess-race",
        true,
    )
    .await;
    assert!(resp_b.get("error").is_none(), "Req B failed: {resp_b}");

    // Cancel/drop Req A while it is still paused mid-.await; active route MUST survive.
    task_a.abort();
    let _ = (&mut task_a).await;

    assert!(
        gs.resource_subscriptions
            .read()
            .await
            .get("sess-race")
            .is_some_and(|uris| uris.contains(&client_uri)),
        "gs.resource_subscriptions must keep active URI after Req A cancellation"
    );
    assert!(
        gs.subscriber
            .inner
            .resource_subscriptions
            .get(&route_key)
            .is_some_and(|set| set.iter().any(|r| r.client_session_id == "sess-race")),
        "gs.subscriber must keep active route after Req A cancellation"
    );

    req_a_release.notify_waiters();
    let _ = stop.send(());
}

#[tokio::test]
async fn concurrent_failing_resource_subscribes_clean_up_completely() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let both_entered = Arc::new(Notify::new());
    let release_both = Arc::new(Notify::new());
    let entered_count = Arc::new(AtomicUsize::new(0));

    let entered_count_route = entered_count.clone();
    let both_entered_route = both_entered.clone();
    let release_both_route = release_both.clone();
    let app = Router::new()
        .route(
            "/mcp",
            post(move |axum::Json(body): axum::Json<Value>| {
                let entered_count = entered_count_route.clone();
                let both_entered = both_entered_route.clone();
                let release_both = release_both_route.clone();
                async move {
                    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                    let id = body.get("id").cloned().unwrap_or(json!(1));
                    match method {
                        "initialize" => (
                            [("Mcp-Session-Id", "backend-sess-fail2")],
                            axum::Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                            })),
                        )
                            .into_response(),
                        "notifications/initialized" => {
                            axum::http::StatusCode::ACCEPTED.into_response()
                        }
                        "resources/subscribe" => {
                            if entered_count.fetch_add(1, Ordering::SeqCst) + 1 == 2 {
                                both_entered.notify_waiters();
                            }
                            release_both.notified().await;
                            axum::Json(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32000, "message": "backend error"}
                            }))
                            .into_response()
                        }
                        _ => axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": {}}))
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/mcp",
            axum::routing::get(|| async {
                let stream = futures::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >();
                axum::response::sse::Sse::new(stream).into_response()
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });

    let mut entry = ServiceEntry::new("houdini", "127.0.0.1", port);
    entry.status = ServiceStatus::Available;
    reg.register(entry.clone()).unwrap();
    let gs = make_gateway_state(reg).await;

    let id8 = entry.instance_id.simple().to_string()[..8].to_string();
    let backend_url = crate::gateway::http_registration::entry_discovery_mcp_url(&entry);
    let client_uri = format!("file://{id8}/shot.hip");
    let route_key = (backend_url, "file://shot.hip".to_string());

    let gs_a = gs.clone();
    let gs_b = gs.clone();
    let req_a = subscribe_req(&client_uri);
    let req_b = subscribe_req(&client_uri);
    let task_a = tokio::spawn(async move {
        handle_resource_subscription(&gs_a, json!(1), &req_a, "sess-both-fail", true).await
    });
    let task_b = tokio::spawn(async move {
        handle_resource_subscription(&gs_b, json!(2), &req_b, "sess-both-fail", true).await
    });

    both_entered.notified().await;
    release_both.notify_waiters();

    let (resp_a, resp_b) = tokio::join!(task_a, task_b);
    assert!(resp_a.unwrap().get("error").is_some());
    assert!(resp_b.unwrap().get("error").is_some());

    assert!(
        gs.resource_subscriptions
            .read()
            .await
            .get("sess-both-fail")
            .is_none(),
        "resource_subscriptions must be empty when both concurrent attempts fail"
    );
    assert!(
        !gs.subscriber
            .inner
            .resource_subscriptions
            .contains_key(&route_key),
        "subscriber route must be unbound once all concurrent attempts fail"
    );

    let _ = stop.send(());
}
