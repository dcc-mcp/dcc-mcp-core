//! Thread-affinity routing for sidecar rows.
//!
//! A per-DCC sidecar forwards every call over one host-RPC channel; for Qt
//! hosts that channel runs on the DCC main thread, so anything routed there
//! queues behind main-thread work. These tests model that faithfully: the
//! mock sidecar executes every call on one dedicated "main" thread in arrival
//! order, while the mock in-process adapter server (`discovery_mcp_url`)
//! answers concurrently.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use uuid::Uuid;

use super::helpers::make_gateway_state;
use crate::gateway::capability::{
    CapabilityMetadata, CapabilityRecord, InstanceFingerprint, tool_slug,
};

const MAIN_THREAD: &str = "dcc-main";
const SLOW_MAIN_TOOL: &str = "maya_scene__bake_simulation";
const MAIN_TOOL: &str = "maya_scene__set_frame";
const ANY_TOOL: &str = "maya_geometry__file_exists";
const ASYNC_ANY_TOOL: &str = "maya_render__submit_batch";
const MAIN_CALL_DURATION: Duration = Duration::from_secs(6);

type MainJob = (String, tokio::sync::oneshot::Sender<String>);

/// Every call the sidecar executed: `(tool, thread name)`.
#[derive(Clone, Default)]
struct SidecarLog(Arc<Mutex<Vec<(String, String)>>>);

struct Backends {
    sidecar_url: String,
    sidecar_port: u16,
    in_process_url: String,
    sidecar_log: SidecarLog,
    in_process_calls: Arc<Mutex<Vec<String>>>,
    release_slow_call: Arc<AtomicBool>,
    /// Signalled once the main thread has dequeued the slow call.
    slow_call_started: Arc<tokio::sync::Notify>,
}

async fn serve(app: axum::Router) -> (String, u16) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.ok();
    });
    (format!("http://127.0.0.1:{port}/mcp"), port)
}

fn tool_result(id: Value, text: String) -> axum::Json<Value> {
    axum::Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {"content": [{"type": "text", "text": text}], "isError": false}
    }))
}

fn health_route() -> axum::routing::MethodRouter {
    axum::routing::get(|| async { axum::Json(json!({"ok": true})) })
}

/// One dedicated thread executes sidecar calls strictly in order, like a Qt
/// host's main thread.
fn spawn_main_thread(
    log: SidecarLog,
    release: Arc<AtomicBool>,
    slow_started: Arc<tokio::sync::Notify>,
) -> std::sync::mpsc::Sender<MainJob> {
    let (tx, rx) = std::sync::mpsc::channel::<MainJob>();
    std::thread::Builder::new()
        .name(MAIN_THREAD.into())
        .spawn(move || {
            for (tool, reply) in rx {
                if tool == SLOW_MAIN_TOOL {
                    slow_started.notify_one();
                    let started = Instant::now();
                    while started.elapsed() < MAIN_CALL_DURATION && !release.load(Ordering::SeqCst)
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let thread = std::thread::current().name().unwrap_or("?").to_string();
                log.0.lock().unwrap().push((tool.clone(), thread.clone()));
                let _ = reply.send(format!("{tool} ran on {thread}"));
            }
        })
        .unwrap();
    tx
}

async fn spawn_backends() -> Backends {
    let sidecar_log = SidecarLog::default();
    let release_slow_call = Arc::new(AtomicBool::new(false));
    let slow_call_started = Arc::new(tokio::sync::Notify::new());
    let main = Arc::new(Mutex::new(spawn_main_thread(
        sidecar_log.clone(),
        release_slow_call.clone(),
        slow_call_started.clone(),
    )));
    let sidecar = axum::Router::new().route("/health", health_route()).route(
        "/mcp",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let main = main.clone();
            async move {
                let id = body.get("id").cloned().unwrap_or(Value::Null);
                let tool = body
                    .pointer("/params/name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
                main.lock().unwrap().send((tool, reply_tx)).unwrap();
                tool_result(id, reply_rx.await.unwrap())
            }
        }),
    );

    let in_process_calls = Arc::new(Mutex::new(Vec::new()));
    let calls = in_process_calls.clone();
    // The gateway reaches the in-process adapter server through REST, which
    // echoes the `x-request-id` header as the response `request_id`.
    let in_process = axum::Router::new().route("/health", health_route()).route(
        "/v1/call",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = calls.clone();
                async move {
                    let tool = body
                        .get("tool_slug")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let request_id = headers
                        .get("x-request-id")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    calls.lock().unwrap().push(tool.clone());
                    axum::Json(json!({
                        "success": true,
                        "request_id": request_id,
                        "output": format!("{tool} ran in-process"),
                    }))
                }
            },
        ),
    );

    let (sidecar_url, sidecar_port) = serve(sidecar).await;
    let (in_process_url, _) = serve(in_process).await;
    Backends {
        sidecar_url,
        sidecar_port,
        in_process_url,
        sidecar_log,
        in_process_calls,
        release_slow_call,
        slow_call_started,
    }
}

fn record(instance_id: Uuid, tool: &str, affinity: &str, execution: &str) -> CapabilityRecord {
    let mut record = CapabilityRecord::new(
        tool_slug("maya", &instance_id, tool),
        tool.into(),
        tool.into(),
        Some("maya-scene".into()),
        tool,
        vec![],
        "maya".into(),
        instance_id,
        false,
        true,
        None,
    );
    record.metadata = Some(CapabilityMetadata {
        affinity: Some(affinity.into()),
        execution: Some(execution.into()),
        timeout_hint_secs: None,
        job_strategy: None,
        enforce_thread_affinity: None,
        risk: None,
        tool_role: None,
    });
    record
}

/// A sidecar row whose in-process server is published as `discovery_mcp_url`,
/// with the tool slice already indexed.
///
/// `call_capable` models the adapter's explicit opt-in: without it the
/// discovery endpoint only promises read-only discovery and tool calls must
/// keep using the sidecar.
async fn sidecar_gateway(
    backends: &Backends,
    discovery: bool,
    call_capable: bool,
) -> (crate::gateway::GatewayState, tempfile::TempDir, Uuid) {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(
        dcc_mcp_transport::discovery::file_registry::FileRegistry::new(dir.path()).unwrap(),
    );
    let mut entry = dcc_mcp_transport::discovery::types::ServiceEntry::new(
        "maya",
        "127.0.0.1",
        backends.sidecar_port,
    );
    entry.metadata.insert(
        crate::gateway::http_registration::MCP_URL_METADATA_KEY.into(),
        backends.sidecar_url.clone(),
    );
    if discovery {
        entry.metadata.insert(
            crate::gateway::http_registration::DISCOVERY_MCP_URL_METADATA_KEY.into(),
            backends.in_process_url.clone(),
        );
    }
    if call_capable {
        entry.metadata.insert(
            crate::gateway::http_registration::DISCOVERY_CALL_CAPABLE_METADATA_KEY.into(),
            "true".into(),
        );
    }
    entry.metadata.insert(
        crate::gateway::http_registration::ROLE_METADATA_KEY.into(),
        crate::gateway::http_registration::ROLE_PER_DCC_SIDECAR.into(),
    );
    let instance_id = entry.instance_id;
    registry.register(entry).unwrap();
    let gs = make_gateway_state(registry).await;
    gs.capability_index.upsert_instance(
        instance_id,
        vec![
            record(instance_id, SLOW_MAIN_TOOL, "main", "sync"),
            record(instance_id, MAIN_TOOL, "main", "sync"),
            record(instance_id, ANY_TOOL, "any", "sync"),
            record(instance_id, ASYNC_ANY_TOOL, "any", "async"),
        ],
        InstanceFingerprint(1),
    );
    (gs, dir, instance_id)
}

async fn call(gs: &crate::gateway::GatewayState, instance_id: Uuid, tool: &str) -> String {
    crate::gateway::capability_service::call_service(
        gs,
        &tool_slug("maya", &instance_id, tool),
        json!({}),
        None,
        None,
        None,
    )
    .await
    .unwrap_or_else(|err| panic!("{tool} failed: {err:?}"))
    .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn any_affinity_calls_do_not_queue_behind_a_main_thread_call() {
    let backends = spawn_backends().await;
    let (gs, _dir, instance_id) = sidecar_gateway(&backends, true, true).await;
    let gs = Arc::new(gs);

    let slow = {
        let gs = gs.clone();
        tokio::spawn(async move { call(&gs, instance_id, SLOW_MAIN_TOOL).await })
    };
    // Measure only once the main thread is really busy with the slow call.
    tokio::time::timeout(
        Duration::from_secs(5),
        backends.slow_call_started.notified(),
    )
    .await
    .expect("the main thread never started the slow call");
    assert!(!slow.is_finished(), "the main-thread call is still running");

    let started = Instant::now();
    let text = call(&gs, instance_id, ANY_TOOL).await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "affinity:any call took {elapsed:?} while the main thread was busy"
    );
    assert!(text.contains("ran in-process"), "{text}");
    assert!(
        !slow.is_finished(),
        "measured while the main thread was busy"
    );

    // The same holds through the public REST route.
    let app = crate::gateway::router::build_gateway_router((*gs).clone());
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/call")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"tool_slug": tool_slug("maya", &instance_id, ANY_TOOL), "arguments": {}})
                .to_string(),
        ))
        .unwrap();
    let started = Instant::now();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(String::from_utf8_lossy(&body).contains("ran in-process"));
    assert!(!slow.is_finished());

    backends.release_slow_call.store(true, Ordering::SeqCst);
    let slow_text = slow.await.unwrap();
    assert!(
        slow_text.contains(&format!("ran on {MAIN_THREAD}")),
        "{slow_text}"
    );
    assert_eq!(
        *backends.in_process_calls.lock().unwrap(),
        vec![ANY_TOOL.to_string(), ANY_TOOL.to_string()]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_main_affinity_calls_all_run_on_the_main_thread() {
    let backends = spawn_backends().await;
    let (gs, _dir, instance_id) = sidecar_gateway(&backends, true, true).await;
    let gs = Arc::new(gs);

    let calls: Vec<_> = (0..12)
        .map(|_| {
            let gs = gs.clone();
            tokio::spawn(async move { call(&gs, instance_id, MAIN_TOOL).await })
        })
        .collect();
    for handle in calls {
        let text = handle.await.unwrap();
        assert!(text.contains(&format!("ran on {MAIN_THREAD}")), "{text}");
    }
    let log = backends.sidecar_log.0.lock().unwrap().clone();
    assert_eq!(log.len(), 12, "every call succeeded through the sidecar");
    assert!(
        log.iter()
            .all(|(tool, thread)| tool == MAIN_TOOL && thread == MAIN_THREAD)
    );
    assert!(
        backends.in_process_calls.lock().unwrap().is_empty(),
        "main-thread tools never use the in-process route"
    );
}

#[tokio::test]
async fn async_any_tools_and_rows_without_a_discovery_endpoint_keep_the_sidecar_route() {
    let backends = spawn_backends().await;
    let (gs, _dir, instance_id) = sidecar_gateway(&backends, true, true).await;
    let text = call(&gs, instance_id, ASYNC_ANY_TOOL).await;
    assert!(text.contains(&format!("ran on {MAIN_THREAD}")), "{text}");

    let (gs, _dir, instance_id) = sidecar_gateway(&backends, false, false).await;
    let text = call(&gs, instance_id, ANY_TOOL).await;
    assert!(text.contains(&format!("ran on {MAIN_THREAD}")), "{text}");
    assert!(backends.in_process_calls.lock().unwrap().is_empty());
}

/// A discovery URL on its own is a read-only surface. Legacy adapters (and
/// the Maya supervisor contract) expose tools/list and describe there but do
/// not implement `POST /v1/call`. Until the adapter explicitly publishes
/// `native_mcp_call_capable`, `affinity: any` tools must keep using the
/// sidecar so an upgrade cannot turn a working call into a 404.
#[tokio::test]
async fn affinity_any_without_call_capability_keeps_the_sidecar_route() {
    let backends = spawn_backends().await;
    let (gs, _dir, instance_id) = sidecar_gateway(&backends, true, false).await;

    for tool in [ANY_TOOL, MAIN_TOOL, ASYNC_ANY_TOOL] {
        let text = call(&gs, instance_id, tool).await;
        assert!(text.contains(&format!("ran on {MAIN_THREAD}")), "{text}");
    }
    assert!(
        backends.in_process_calls.lock().unwrap().is_empty(),
        "a read-only discovery endpoint must never receive tool calls"
    );
}
