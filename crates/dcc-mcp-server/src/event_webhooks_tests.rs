use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dcc_mcp_actions::EventBus;
use dcc_mcp_actions::events::EventEnvelope;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use super::{
    DEFAULT_MAX_CONCURRENT_DELIVERIES, DELIVERY_FAILED_EVENT, DeliveryConfig, EventWebhookRuntime,
    WebhookConfig, WebhookConfigDocument,
};

#[derive(Clone)]
struct SlowState {
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    completed: Arc<AtomicUsize>,
    delay: Duration,
}

async fn slow_endpoint(State(state): State<SlowState>, _body: String) -> &'static str {
    let cur = state.active.fetch_add(1, Ordering::SeqCst) + 1;
    state.peak.fetch_max(cur, Ordering::SeqCst);
    tokio::time::sleep(state.delay).await;
    state.active.fetch_sub(1, Ordering::SeqCst);
    state.completed.fetch_add(1, Ordering::SeqCst);
    "ok"
}

#[tokio::test]
async fn bounded_concurrency_caps_in_flight_deliveries() -> Result<()> {
    let slow_state = SlowState {
        active: Arc::new(AtomicUsize::new(0)),
        peak: Arc::new(AtomicUsize::new(0)),
        completed: Arc::new(AtomicUsize::new(0)),
        delay: Duration::from_millis(80),
    };
    let app = Router::new()
        .route("/slow", post(slow_endpoint))
        .with_state(slow_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let max_concurrency = 2;
    let config = WebhookConfigDocument {
        queue_capacity: 16,
        webhooks: vec![WebhookConfig {
            name: "bounded-maya-blender".to_string(),
            url: format!("http://{addr}/slow"),
            kind: None,
            events: vec!["tool.*".to_string()],
            headers: HashMap::new(),
            delivery: DeliveryConfig {
                attempts: 1,
                timeout_ms: 2_000,
                backoff_ms: vec![1],
                max_concurrency,
            },
            filters: Vec::new(),
            payload_template: None,
            message_template: None,
        }],
    };

    let bus = EventBus::new();
    let runtime = EventWebhookRuntime::from_document(bus.clone(), config)?;
    for i in 0..10 {
        let dcc = if i % 2 == 0 { "maya" } else { "blender" };
        let _ = bus.emit(
            "tool.completed",
            json!({"dcc_type": dcc}),
            json!({"seq": i}),
            json!({"tool_slug": format!("{dcc}.scene__save")}),
        );
    }

    for _ in 0..50 {
        if slow_state.completed.load(Ordering::SeqCst) == 10 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    assert_eq!(slow_state.completed.load(Ordering::SeqCst), 10);
    let peak = slow_state.peak.load(Ordering::SeqCst);
    assert!(
        peak <= max_concurrency,
        "peak concurrent requests ({peak}) exceeded max_concurrency ({max_concurrency})"
    );
    assert!(peak >= 1);

    drop(runtime);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn timeout_and_queue_backpressure_emit_delivery_failed_fast() -> Result<()> {
    let slow_state = SlowState {
        active: Arc::new(AtomicUsize::new(0)),
        peak: Arc::new(AtomicUsize::new(0)),
        completed: Arc::new(AtomicUsize::new(0)),
        delay: Duration::from_millis(500),
    };
    let app = Router::new()
        .route("/slow", post(slow_endpoint))
        .with_state(slow_state);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let bus = EventBus::new();
    let (fail_tx, mut fail_rx) = mpsc::channel::<EventEnvelope>(32);
    let _sub = bus.subscribe_event(DELIVERY_FAILED_EVENT.to_string(), move |ev| {
        let _ = fail_tx.try_send(ev.clone());
    });

    let config = WebhookConfigDocument {
        queue_capacity: 2,
        webhooks: vec![WebhookConfig {
            name: "timeout-unreal".to_string(),
            url: format!("http://{addr}/slow"),
            kind: None,
            events: vec!["tool.*".to_string()],
            headers: HashMap::new(),
            delivery: DeliveryConfig {
                attempts: 1,
                timeout_ms: 80,
                backoff_ms: vec![1],
                max_concurrency: 2,
            },
            filters: Vec::new(),
            payload_template: None,
            message_template: None,
        }],
    };

    let runtime = EventWebhookRuntime::from_document(bus.clone(), config)?;
    for i in 0..16 {
        let _ = bus.emit(
            "tool.completed",
            json!({"dcc_type": "unreal"}),
            json!({"seq": i}),
            json!({"tool_slug": "unreal.cook__run"}),
        );
    }

    let failed = tokio::time::timeout(Duration::from_secs(2), fail_rx.recv())
        .await
        .context("expected delivery_failed on timeout")?
        .context("delivery_failed channel closed")?;
    assert_eq!(failed.name, DELIVERY_FAILED_EVENT);
    assert_eq!(failed.attributes["webhook"], "timeout-unreal");

    drop(runtime);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn slow_webhook_does_not_block_healthy_webhook_and_drop_aborts_inflight() -> Result<()> {
    let slow_state = SlowState {
        active: Arc::new(AtomicUsize::new(0)),
        peak: Arc::new(AtomicUsize::new(0)),
        completed: Arc::new(AtomicUsize::new(0)),
        delay: Duration::from_secs(5),
    };
    let (fast_tx, mut fast_rx) = mpsc::channel::<Value>(16);
    let app = Router::new()
        .route("/slow", post(slow_endpoint))
        .with_state(slow_state.clone())
        .route(
            "/fast",
            post(
                |State(tx): State<mpsc::Sender<Value>>, body: String| async move {
                    let v = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let _ = tx.send(v).await;
                    "ok"
                },
            ),
        )
        .with_state(fast_tx);

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let config = WebhookConfigDocument {
        queue_capacity: 4,
        webhooks: vec![
            WebhookConfig {
                name: "stalled-unreal".to_string(),
                url: format!("http://{addr}/slow"),
                kind: None,
                events: vec!["tool.*".to_string()],
                headers: HashMap::new(),
                delivery: DeliveryConfig {
                    attempts: 1,
                    timeout_ms: 4_000,
                    backoff_ms: vec![1],
                    max_concurrency: 1,
                },
                filters: Vec::new(),
                payload_template: None,
                message_template: None,
            },
            WebhookConfig {
                name: "healthy-maya".to_string(),
                url: format!("http://{addr}/fast"),
                kind: None,
                events: vec!["tool.*".to_string()],
                headers: HashMap::new(),
                delivery: DeliveryConfig {
                    attempts: 1,
                    timeout_ms: 1_000,
                    backoff_ms: vec![1],
                    max_concurrency: DEFAULT_MAX_CONCURRENT_DELIVERIES,
                },
                filters: vec![HashMap::from([(
                    "source.dcc_type".to_string(),
                    Value::String("maya".to_string()),
                )])],
                payload_template: None,
                message_template: None,
            },
        ],
    };

    let bus = EventBus::new();
    let runtime = EventWebhookRuntime::from_document(bus.clone(), config)?;

    // Emit in two batches of 4 so healthy-maya drains its bounded queue while stalled-unreal
    // stays saturated on its 5s request + queue=4 without blocking healthy-maya.
    for batch in 0..2 {
        for i in 0..4 {
            let _ = bus.emit(
                "tool.completed",
                json!({"dcc_type": "maya"}),
                json!({"i": batch * 4 + i}),
                json!({"tool_slug": "maya.mesh__smooth"}),
            );
        }
        for _ in 0..4 {
            let payload = tokio::time::timeout(Duration::from_secs(1), fast_rx.recv())
                .await
                .context("healthy webhook was blocked by stalled webhook")?
                .context("fast webhook channel closed")?;
            assert_eq!(payload["source"]["dcc_type"], "maya");
        }
    }

    // Dropping runtime must abort stalled in-flight deliveries promptly.
    drop(runtime);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(slow_state.completed.load(Ordering::SeqCst), 0);

    server.abort();
    Ok(())
}

#[test]
fn delivery_policy_rejects_zero_max_concurrency() {
    let err = super::DeliveryPolicy::from_config(DeliveryConfig {
        attempts: 1,
        timeout_ms: 500,
        backoff_ms: vec![10],
        max_concurrency: 0,
    })
    .unwrap_err();
    assert!(err.to_string().contains("max_concurrency"));
}
