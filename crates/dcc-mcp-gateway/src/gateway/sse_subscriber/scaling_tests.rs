use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

#[tokio::test]
async fn ensure_subscribed_is_atomic_under_concurrent_calls() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/mcp",
            axum::routing::get(|| async {
                let stream = futures::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >();
                axum::response::sse::Sse::new(stream)
            }),
        );
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .ok();
    });

    let mgr = SubscriberManager::default();
    let url = format!("http://127.0.0.1:{port}/mcp");
    let mut tasks = Vec::new();
    for _ in 0..32 {
        let m = mgr.clone();
        let u = url.clone();
        tasks.push(tokio::spawn(async move {
            m.ensure_subscribed(&u);
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(mgr.inner.backends.len(), 1);
    mgr.prune_unlisted(&[]);
    let _ = stop_tx.send(());
}

#[test]
fn bind_job_route_enforces_per_session_cap_atomically_under_concurrency() {
    let mgr = SubscriberManager::with_limits(reqwest::Client::new(), Duration::from_secs(60), 4);
    let successes = Arc::new(AtomicUsize::new(0));
    let mut threads = Vec::new();
    for i in 0..24usize {
        let m = mgr.clone();
        let ok = successes.clone();
        threads.push(std::thread::spawn(move || {
            let res = m.bind_job_route(
                &format!("job-{i}"),
                "sess-shared",
                "http://127.0.0.1:9999/mcp",
                "render_frame",
                None,
            );
            if res.is_ok() {
                ok.fetch_add(1, Ordering::SeqCst);
            }
        }));
    }
    for t in threads {
        t.join().unwrap();
    }

    assert_eq!(successes.load(Ordering::SeqCst), 4);
    assert_eq!(mgr.route_count(), 4);
    let live = mgr
        .inner
        .session_jobs
        .get("sess-shared")
        .map(|s| s.len())
        .unwrap_or(0);
    assert_eq!(live, 4);
}
