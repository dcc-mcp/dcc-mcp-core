use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use axum::Router;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::json;

use super::*;

#[test]
fn retry_policy_delay_applies_plus_minus_25_percent_jitter() {
    let policy =
        RegistrationRetryPolicy::new(5, Duration::from_millis(100), Duration::from_secs(10));
    let mut distinct = HashSet::new();
    for _ in 0..32 {
        let d = policy.delay_for_attempt(2); // base = 200ms -> [150ms, 250ms]
        let ms = d.as_millis();
        assert!(
            (150..=250).contains(&ms),
            "jittered delay {ms}ms outside ±25% bounds [150, 250]"
        );
        distinct.insert(ms);
    }
    assert!(
        distinct.len() > 2,
        "jittered delays should vary across attempts"
    );
}

#[test]
fn parse_retry_after_supports_integer_seconds_and_http_date_with_cap() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);

    let mut h_secs = HeaderMap::new();
    h_secs.insert(header::RETRY_AFTER, HeaderValue::from_static("3"));
    assert_eq!(
        parse_retry_after_headers(&h_secs, now),
        Some(Duration::from_secs(3))
    );

    let mut h_huge = HeaderMap::new();
    h_huge.insert(header::RETRY_AFTER, HeaderValue::from_static("999999"));
    assert_eq!(
        parse_retry_after_headers(&h_huge, now),
        Some(MAX_RETRY_AFTER)
    );

    let target = chrono::DateTime::<chrono::Utc>::from(now + Duration::from_secs(5));
    let rfc2822 = target.to_rfc2822();
    let mut h_date = HeaderMap::new();
    h_date.insert(
        header::RETRY_AFTER,
        HeaderValue::from_str(&rfc2822).unwrap(),
    );
    let parsed = parse_retry_after_headers(&h_date, now).expect("valid HTTP-date Retry-After");
    assert!((4..=5).contains(&parsed.as_secs()));
}

#[tokio::test]
async fn http_registration_client_honors_429_retry_after_delay() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let route_attempts = attempts.clone();
    let app = Router::new().route(
        "/v1/instances/heartbeat",
        post(move || {
            let attempts = route_attempts.clone();
            async move {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "1")]).into_response()
                } else {
                    axum::Json(json!({
                        "ok": true,
                        "success": true,
                        "operation": "heartbeat",
                        "instance_id": "11111111-1111-4111-8111-111111111111",
                        "instance_short": "11111111",
                        "registered_at": 1,
                        "heartbeat_interval_secs": 10
                    }))
                    .into_response()
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // Policy has tiny 5ms backoff so if elapsed >= 900ms we prove Retry-After: 1 was honored.
    let client = HttpRegistrationClient::new(format!("http://{addr}"))
        .unwrap()
        .with_retry_policy(RegistrationRetryPolicy::new(
            3,
            Duration::from_millis(5),
            Duration::from_millis(10),
        ));
    let start = Instant::now();
    client
        .heartbeat(&HttpInstanceHeartbeatRequest {
            instance_id: "11111111-1111-4111-8111-111111111111".into(),
            capabilities_fingerprint: None,
            scene: None,
        })
        .await
        .expect("heartbeat should succeed after 429 retry");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert!(
        start.elapsed() >= Duration::from_millis(850),
        "expected Retry-After: 1s sleep, took {:?}",
        start.elapsed()
    );
}
