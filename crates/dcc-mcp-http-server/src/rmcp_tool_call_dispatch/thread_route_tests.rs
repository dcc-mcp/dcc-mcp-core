use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_actions::{DispatchExecutionContext, ToolDispatcher};
use dcc_mcp_models::ThreadAffinity;
use dcc_mcp_skill_rest::InvocationCancellation;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::executor::DeferredExecutor;
use crate::rmcp_tool_call_dispatch::helpers::dispatch_err_result;

#[tokio::test(start_paused = true)]
async fn worker_dispatch_is_not_limited_by_cancellation_grace_period() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "slow_worker".into(),
        dcc: "test".into(),
        description: "slow worker probe".into(),
        thread_affinity: ThreadAffinity::Any,
        enabled: true,
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    dispatcher.register_handler("slow_worker", move |_| {
        started_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
        Ok(json!({"ok": true}))
    });

    let task = tokio::spawn(run_on_worker(WorkerDispatch {
        dispatcher,
        resolved_name: "slow_worker".into(),
        call_params: Value::Null,
        meta: None,
        exec_ctx: DispatchExecutionContext {
            host_dispatcher_attached: Some(false),
        },
        standalone_main_thread_execution: false,
        thread_affinity: ThreadAffinity::Any,
        cancellation: None,
        timeout: resolve_dispatch_timeout(None, crate::server_state::DEFAULT_REQUEST_TIMEOUT_MS),
    }));
    tokio::task::yield_now().await;
    started_rx.recv().unwrap();
    tokio::time::advance(crate::inflight::CANCEL_GRACE_PERIOD * 2).await;
    release_tx.send(()).unwrap();

    let result = task.await.unwrap().unwrap();
    assert_eq!(result.output["ok"], true);
}

#[test]
fn resolve_dispatch_timeout_prefers_positive_hint_then_request_timeout() {
    assert_eq!(
        resolve_dispatch_timeout(Some(5), 30_000),
        Some(Duration::from_secs(5))
    );
    assert_eq!(
        resolve_dispatch_timeout(Some(0), 30_000),
        Some(Duration::from_millis(30_000))
    );
    assert_eq!(
        resolve_dispatch_timeout(None, 30_000),
        Some(Duration::from_millis(30_000))
    );
    assert_eq!(resolve_dispatch_timeout(None, 0), None);
}

#[test]
fn resolve_dispatch_timeout_clamps_hint_and_respects_disabled_budget() {
    use super::MAX_DISPATCH_TIMEOUT_HINT_SECS;

    // A request_timeout_ms of 0 disables timeouts entirely — a skill hint
    // must not be able to re-enable one.
    assert_eq!(resolve_dispatch_timeout(Some(5), 0), None);
    assert_eq!(resolve_dispatch_timeout(Some(u32::MAX), 0), None);

    // A hint may extend the server budget but is capped at one hour.
    assert_eq!(
        resolve_dispatch_timeout(Some(3_600), 200),
        Some(Duration::from_secs(3_600))
    );
    assert_eq!(
        resolve_dispatch_timeout(Some(u32::MAX), 200),
        Some(Duration::from_secs(u64::from(
            MAX_DISPATCH_TIMEOUT_HINT_SECS
        )))
    );

    // A hint shorter than the server budget is honoured as-is.
    assert_eq!(
        resolve_dispatch_timeout(Some(1), 30_000),
        Some(Duration::from_secs(1))
    );
}

#[tokio::test(start_paused = true)]
async fn run_on_worker_respects_timeout_hint_secs_and_request_timeout() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "hung_worker".into(),
        dcc: "houdini".into(),
        thread_affinity: ThreadAffinity::Any,
        enabled: true,
        timeout_hint_secs: Some(1),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let started_tx = Arc::new(Mutex::new(started_tx));
    dispatcher.register_handler("hung_worker", move |_| {
        let _ = started_tx.lock().unwrap().send(());
        // Wait briefly on real wall-clock or until released; never block Runtime::drop indefinitely.
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(500));
        Ok(json!({"ok": true}))
    });

    let task1 = tokio::spawn(run_on_worker(WorkerDispatch {
        dispatcher: dispatcher.clone(),
        resolved_name: "hung_worker".into(),
        call_params: Value::Null,
        meta: None,
        exec_ctx: DispatchExecutionContext {
            host_dispatcher_attached: Some(false),
        },
        standalone_main_thread_execution: false,
        thread_affinity: ThreadAffinity::Any,
        cancellation: None,
        timeout: resolve_dispatch_timeout(Some(1), 30_000),
    }));
    tokio::task::yield_now().await;
    started_rx.recv().unwrap();
    tokio::time::advance(Duration::from_millis(1050)).await;
    let err = task1.await.unwrap().unwrap_err();
    assert!(
        matches!(err, DispatchError::HandlerError(ref m) if m.starts_with("TIMEOUT: ")),
        "expected TIMEOUT error, got {err:?}"
    );
    let _ = release_tx.send(());
    tokio::time::sleep(Duration::from_millis(10)).await;

    // Fallback to request_timeout_ms when hint is None / 0.
    let task2 = tokio::spawn(run_on_worker(WorkerDispatch {
        dispatcher,
        resolved_name: "hung_worker".into(),
        call_params: Value::Null,
        meta: None,
        exec_ctx: DispatchExecutionContext {
            host_dispatcher_attached: Some(false),
        },
        standalone_main_thread_execution: false,
        thread_affinity: ThreadAffinity::Any,
        cancellation: None,
        timeout: resolve_dispatch_timeout(Some(0), 250),
    }));
    tokio::task::yield_now().await;
    started_rx.recv().unwrap();
    tokio::time::advance(Duration::from_millis(300)).await;
    let err2 = task2.await.unwrap().unwrap_err();
    assert!(
        matches!(err2, DispatchError::HandlerError(ref m) if m.contains("250ms")),
        "expected 250ms TIMEOUT error, got {err2:?}"
    );
    let _ = release_tx.send(());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_on_worker_and_main_thread_cancel_immediately_via_select() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "blocked_main".into(),
        dcc: "maya".into(),
        thread_affinity: ThreadAffinity::Main,
        enabled: true,
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "blocked_worker".into(),
        dcc: "maya".into(),
        thread_affinity: ThreadAffinity::Any,
        enabled: true,
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    dispatcher.register_handler("blocked_main", |_| Ok(json!({"ok": true})));
    dispatcher.register_handler("blocked_worker", move |_| {
        let _ = release_rx.lock().unwrap().recv();
        Ok(json!({"ok": true}))
    });

    // Main-thread lane: DeferredExecutor is never pumped, so without select!
    // this would hang forever.
    let _exec = DeferredExecutor::new(4);
    let main_token = CancellationToken::new();
    let main_cancel = InvocationCancellation::new("job-main", main_token.clone());
    let d_main = dispatcher.clone();
    let exec_handle = _exec.handle();
    let main_fut = tokio::spawn(async move {
        dispatch_action_with_thread_routing_cancellable_with_timeout(
            ThreadRoutingDispatch {
                dispatcher: d_main,
                executor: Some(&exec_handle),
                resolved_name: "blocked_main",
                call_params: Value::Null,
                meta: None,
                thread_affinity: ThreadAffinity::Main,
                enforce_thread_affinity: false,
                standalone_main_thread_execution: false,
            },
            main_cancel,
            Some(Duration::from_secs(30)),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;
    main_token.cancel();
    let main_res = tokio::time::timeout(Duration::from_secs(2), main_fut)
        .await
        .expect("main lane cancelled promptly")
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(main_res, DispatchError::HandlerError(ref m) if m == "CANCELLED"),
        "expected CANCELLED, got {main_res:?}"
    );

    // Worker lane: blocking pool thread is parked on mpsc::recv, cancel_token
    // must unblock the caller immediately.
    let worker_token = CancellationToken::new();
    let worker_cancel = InvocationCancellation::new("job-worker", worker_token.clone());
    let worker_fut = tokio::spawn(async move {
        dispatch_action_with_thread_routing_cancellable_with_timeout(
            ThreadRoutingDispatch {
                dispatcher,
                executor: None,
                resolved_name: "blocked_worker",
                call_params: Value::Null,
                meta: None,
                thread_affinity: ThreadAffinity::Any,
                enforce_thread_affinity: false,
                standalone_main_thread_execution: false,
            },
            worker_cancel,
            Some(Duration::from_secs(30)),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;
    worker_token.cancel();
    let worker_res = tokio::time::timeout(Duration::from_secs(2), worker_fut)
        .await
        .expect("worker lane cancelled promptly")
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(worker_res, DispatchError::HandlerError(ref m) if m == "CANCELLED"),
        "expected CANCELLED, got {worker_res:?}"
    );
    let _ = release_tx.send(());
}

#[test]
fn dispatch_err_result_formats_timeout_envelope() {
    let result = dispatch_err_result(
        "maya__slow_op",
        "TIMEOUT: tool 'maya__slow_op' timed out after 500ms",
    );
    assert!(result.is_error);
    let structured = result
        .structured_content
        .expect("structured TIMEOUT envelope");
    assert_eq!(
        structured["code"],
        dcc_mcp_protocols::error_envelope::codes::TIMEOUT
    );
    assert!(structured["message"].as_str().unwrap().contains("500ms"));
}

#[test]
fn dispatch_err_result_formats_stringified_handler_timeout_envelope() {
    // The synchronous thread-routed path stringifies `DispatchError`, whose
    // `HandlerError` Display prefixes "handler error: ". The structured
    // envelope must still carry code=TIMEOUT on that real wire path.
    let err = DispatchError::HandlerError(format_timeout_error(
        "maya__slow_op",
        Some(Duration::from_millis(500)),
    ));
    let result = dispatch_err_result("maya__slow_op", err.to_string());
    assert!(result.is_error);
    let structured = result
        .structured_content
        .expect("structured TIMEOUT envelope from stringified DispatchError");
    assert_eq!(
        structured["code"],
        dcc_mcp_protocols::error_envelope::codes::TIMEOUT
    );
    assert!(structured["message"].as_str().unwrap().contains("500ms"));
}
