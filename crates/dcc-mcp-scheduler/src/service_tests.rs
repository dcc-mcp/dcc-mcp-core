//! Unit tests for the scheduler service.

use super::*;
use crate::sink::RecordingSink;
use chrono::TimeZone;
use std::sync::Arc;

fn cron_spec(id: &str, expr: &str) -> ScheduleSpec {
    ScheduleSpec {
        id: id.into(),
        workflow: "w".into(),
        inputs: serde_json::Value::Null,
        trigger: TriggerSpec::Cron {
            expression: expr.into(),
            timezone: "UTC".into(),
            jitter_secs: 0,
        },
        enabled: true,
        max_concurrent: 1,
    }
}

#[test]
fn rejects_duplicate_ids() {
    let a = cron_spec("same", "* * * * * *");
    let b = cron_spec("same", "*/5 * * * * *");
    let err = SchedulerConfig::from_specs(vec![a, b]).unwrap_err();
    assert!(matches!(err, SchedulerError::DuplicateId { .. }));
}

#[test]
fn accepts_six_field_cron() {
    let s = cron_spec("every_sec", "* * * * * *");
    SchedulerConfig::from_specs(vec![s]).unwrap();
}

#[test]
fn concurrency_tracker_respects_max() {
    let t = ConcurrencyTracker::default();
    assert!(t.try_acquire("s", 2));
    assert!(t.try_acquire("s", 2));
    assert!(!t.try_acquire("s", 2));
    t.release("s");
    assert!(t.try_acquire("s", 2));
}

#[test]
fn concurrency_tracker_unlimited_when_zero() {
    let t = ConcurrencyTracker::default();
    for _ in 0..10 {
        assert!(t.try_acquire("s", 0));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cron_every_second_fires_multiple_times() {
    let cfg = SchedulerConfig::from_specs(vec![cron_spec("tick", "* * * * * *")]).unwrap();
    let sink = Arc::new(RecordingSink::new());
    let (handle, _router) = SchedulerService::new(cfg, sink.clone()).start();
    // Release the concurrency gate each time — the schedule has
    // max_concurrent=1 so we need to mark_terminal to allow subsequent fires.
    let handle_clone = handle.clone();
    let releaser = tokio::spawn(async move {
        for _ in 0..6 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            handle_clone.mark_terminal("tick");
        }
    });
    tokio::time::sleep(Duration::from_millis(2500)).await;
    handle.shutdown();
    let _ = releaser.await;
    let n = sink.len();
    assert!(n >= 2, "expected at least 2 fires in 2.5s window, got {n}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_concurrent_skips_when_not_released() {
    let cfg = SchedulerConfig::from_specs(vec![cron_spec("hold", "* * * * * *")]).unwrap();
    let sink = Arc::new(RecordingSink::new());
    let (handle, _router) = SchedulerService::new(cfg, sink.clone()).start();
    // Do NOT call mark_terminal — in-flight stays at 1 so subsequent
    // fires are skipped.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    handle.shutdown();
    let n = sink.len();
    assert_eq!(n, 1, "expected exactly 1 fire with no release, got {n}");
}

#[test]
fn jitter_seeded_is_deterministic() {
    let tz_date = chrono_tz::UTC
        .with_ymd_and_hms(2030, 1, 1, 0, 0, 0)
        .unwrap();
    let a = jitter_duration(120, Some(42), "id", tz_date);
    let b = jitter_duration(120, Some(42), "id", tz_date);
    assert_eq!(a, b);
    let c = jitter_duration(120, Some(43), "id", tz_date);
    assert_ne!(a, c);
}

#[test]
fn jitter_within_bounds() {
    let tz_date = chrono_tz::UTC
        .with_ymd_and_hms(2030, 1, 1, 0, 0, 0)
        .unwrap();
    for i in 0..20 {
        let d = jitter_duration(5, Some(i), "id", tz_date);
        assert!(d <= Duration::from_secs(5));
    }
}

fn webhook_spec(id: &str, path: &str) -> ScheduleSpec {
    ScheduleSpec {
        id: id.into(),
        workflow: format!("wf-{id}"),
        inputs: serde_json::Value::Null,
        trigger: TriggerSpec::Webhook {
            path: path.into(),
            secret_env: None,
        },
        enabled: true,
        max_concurrent: 0,
    }
}

fn padded_webhook_json(dcc: &str, target_bytes: usize) -> String {
    let mut body = json!({
        "dcc": dcc,
        "padding": ""
    });
    let overhead = body.to_string().len();
    let pad = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    body["padding"] = json!("x".repeat(pad));
    let encoded = body.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

async fn spawn_webhook_server(
    max_body_bytes: Option<usize>,
) -> (
    std::net::SocketAddr,
    SchedulerHandle,
    tokio::task::JoinHandle<()>,
) {
    let cfg = SchedulerConfig::from_specs(vec![webhook_spec("hook", "/hooks/dcc")]).unwrap();
    let sink = Arc::new(RecordingSink::new());
    let mut svc = SchedulerService::new(cfg, sink);
    if let Some(limit) = max_body_bytes {
        svc = svc.with_max_request_body_bytes(limit);
    }
    let (handle, router) = svc.start();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind webhook listener");
    let addr = listener.local_addr().unwrap();
    let join = tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve webhook");
    });
    (addr, handle, join)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webhook_boundary_1024_enforces_413() {
    let limit = 1024;
    let (addr, handle, join) = spawn_webhook_server(Some(limit)).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = format!("http://{addr}/hooks/dcc");

    let ok_resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body(padded_webhook_json("maya", limit))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::ACCEPTED);

    let err_resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body(padded_webhook_json("maya", limit + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(err_resp.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);

    handle.shutdown();
    join.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webhook_default_4mib_accepts_over_2mib_and_rejects_4mib_plus_1() {
    assert_eq!(DEFAULT_MAX_REQUEST_BODY_BYTES, 4 * 1024 * 1024);
    let (addr, handle, join) = spawn_webhook_server(None).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = format!("http://{addr}/hooks/dcc");

    let two_point_five_mib = 2 * 1024 * 1024 + 512 * 1024;
    let ok_resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body(padded_webhook_json("blender", two_point_five_mib))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::ACCEPTED);

    let payload = padded_webhook_json("blender", DEFAULT_MAX_REQUEST_BODY_BYTES + 1);
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /hooks/dcc HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    tokio::io::AsyncWriteExt::write_all(&mut writer, header.as_bytes())
        .await
        .unwrap();
    let write_task = tokio::spawn(async move {
        let _ = tokio::io::AsyncWriteExt::write_all(&mut writer, payload.as_bytes()).await;
    });
    let mut resp_buf = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut resp_buf)
        .await
        .unwrap();
    write_task.abort();
    let status_line = String::from_utf8_lossy(&resp_buf);
    assert!(
        status_line.starts_with("HTTP/1.1 413 "),
        "expected HTTP/1.1 413, got: {}",
        status_line.lines().next().unwrap_or("")
    );

    handle.shutdown();
    join.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webhook_chunked_streaming_over_limit_returns_413() {
    let limit = 1024;
    let (addr, handle, join) = spawn_webhook_server(Some(limit)).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = format!("http://{addr}/hooks/dcc");

    for bytes in [limit, limit + 1] {
        let payload = padded_webhook_json("photoshop", bytes);
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = payload
            .into_bytes()
            .chunks(128)
            .map(|c| Ok(c.to_vec()))
            .collect();
        let resp = client
            .post(&url)
            .header("content-type", "application/json")
            .body(reqwest::Body::wrap_stream(futures_util::stream::iter(
                chunks,
            )))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            if bytes > limit {
                reqwest::StatusCode::PAYLOAD_TOO_LARGE
            } else {
                reqwest::StatusCode::ACCEPTED
            },
            "chunked webhook body of {bytes} bytes"
        );
    }

    handle.shutdown();
    join.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn webhook_concurrent_multi_dcc_stress_test() {
    let limit = 2048;
    let (addr, handle, join) = spawn_webhook_server(Some(limit)).await;
    let client = Arc::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap(),
    );
    let url = format!("http://{addr}/hooks/dcc");
    let dccs = ["maya", "blender", "photoshop"];

    let mut tasks = Vec::new();
    for i in 0..36usize {
        let client = Arc::clone(&client);
        let url = url.clone();
        let dcc = dccs[i % dccs.len()];
        let oversized = i % 2 == 1;
        tasks.push(tokio::spawn(async move {
            let size = if oversized { limit + 64 } else { 512 };
            let resp = client
                .post(&url)
                .header("content-type", "application/json")
                .body(padded_webhook_json(dcc, size))
                .send()
                .await
                .unwrap();
            (oversized, resp.status())
        }));
    }

    for task in tasks {
        let (oversized, status) = task.await.unwrap();
        if oversized {
            assert_eq!(status, reqwest::StatusCode::PAYLOAD_TOO_LARGE);
        } else {
            assert_eq!(status, reqwest::StatusCode::ACCEPTED);
        }
    }

    handle.shutdown();
    join.abort();
}
