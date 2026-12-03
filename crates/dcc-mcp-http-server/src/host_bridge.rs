//! Bridge from [`dcc_mcp_host::DccDispatcher`] to
//! [`crate::executor::DccExecutorHandle`].
//!
//! # Why this exists
//!
//! The HTTP server already has a main-thread executor
//! ([`DccExecutorHandle`], driven by
//! [`crate::executor::DeferredExecutor::poll_pending`]). The portable,
//! cross-DCC dispatcher trait lives in `dcc-mcp-host`. Both solve the
//! same "tokio worker → DCC main thread" problem, with different
//! contracts and ownership stories. Rather than unify them into a
//! single trait — which would drag the server queue's `DccTaskFn`
//! string-return convention into the host-runtime abstraction — we
//! keep both and provide a one-directional adapter here.
//!
//! # Responsibility (SRP)
//!
//! This module is pure glue. It takes an [`Arc<dyn DccDispatcher>`]
//! and returns a [`DccExecutorHandle`] that forwards each type-erased
//! runnable through `dispatcher.post(...)`. Typed result channels are
//! captured by the runnable itself, so the bridge never serializes them.
//! It does not own the dispatcher, does not
//! own the executor, and does not touch `AppState` or the request
//! hot path.
//!
//! # SOLID
//!
//! - **SRP**: one tiny module, one job — forwarding.
//! - **OCP**: `sync_impl.rs::run_on_main_thread` consumes any
//!   `DccExecutorHandle` already; this adapter adds zero branches in
//!   the hot path.
//! - **LSP**: `QueueDispatcher`, `BlockingDispatcher`, and any future
//!   `BlenderHost` / `MayaHost` implementing `DccDispatcher` are all
//!   valid inputs.
//! - **DIP**: depends on the [`DccDispatcher`] trait, not on a
//!   concrete type.

use std::sync::Arc;
use std::time::Instant;

use dcc_mcp_host::{DccDispatcher, DccDispatcherExt};
use futures_util::stream::{FuturesUnordered, StreamExt};
use tokio::runtime::Handle;
use tokio::sync::mpsc;

use crate::executor::{DccExecutorHandle, DccTask};

/// Historical default bridge queue depth. Kept only as the fallback
/// used by [`dispatcher_to_executor_handle`] when the caller has no
/// `McpHttpConfig` in hand. Prefer
/// [`dispatcher_to_executor_handle_with_capacity`] so operators can
/// tune the depth via the HTTP config `bridge_queue_depth` /
/// `MCP_QUEUE_BRIDGE_CAP` (issue #715).
pub const DEFAULT_BRIDGE_QUEUE_DEPTH: usize = 16;

/// Convert any [`Arc<dyn DccDispatcher>`] into a [`DccExecutorHandle`]
/// the HTTP server can plug straight into its `with_executor` hook.
///
/// Uses [`DEFAULT_BRIDGE_QUEUE_DEPTH`] so existing call-sites see
/// identical behaviour to pre-#715. New code paths should prefer
/// [`dispatcher_to_executor_handle_with_capacity`] so operators can
/// tune the depth via the HTTP config `bridge_queue_depth`.
///
/// A single background tokio task (spawned on `runtime`) drains the
/// synthesized handle's mpsc and forwards each runnable into
/// `dispatcher.post(...)`.
#[must_use]
pub fn dispatcher_to_executor_handle(
    dispatcher: Arc<dyn DccDispatcher>,
    runtime: &Handle,
) -> DccExecutorHandle {
    dispatcher_to_executor_handle_with_capacity(dispatcher, runtime, DEFAULT_BRIDGE_QUEUE_DEPTH)
}

/// Like [`dispatcher_to_executor_handle`] but accepts an explicit
/// queue capacity (issue #715).
///
/// `capacity == 0` degrades gracefully to [`DEFAULT_BRIDGE_QUEUE_DEPTH`]
/// so misconfigured env-vars cannot silently disable backpressure.
#[must_use]
pub fn dispatcher_to_executor_handle_with_capacity(
    dispatcher: Arc<dyn DccDispatcher>,
    runtime: &Handle,
    capacity: usize,
) -> DccExecutorHandle {
    let depth = if capacity == 0 {
        DEFAULT_BRIDGE_QUEUE_DEPTH
    } else {
        capacity
    };
    let (tx, mut rx) = mpsc::channel::<DccTask>(depth);
    let handle = DccExecutorHandle::from_sender(tx, depth);
    let stats = Arc::clone(handle.stats());

    runtime.spawn(async move {
        let mut in_flight = FuturesUnordered::new();
        loop {
            tokio::select! {
                maybe_task = rx.recv(), if in_flight.len() < depth => {
                    let Some(DccTask { func }) = maybe_task else {
                        break;
                    };
                    stats.record_dequeue(Instant::now());
                    in_flight.push(dispatcher.post(func));
                }
                Some(result) = in_flight.next(), if !in_flight.is_empty() => {
                    if let Err(error) = result {
                        tracing::warn!(%error, "host dispatcher rejected HTTP executor task");
                    }
                }
            }
        }
    });

    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    use dcc_mcp_host::QueueDispatcher;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    /// Round-trip: submit a task through the synthesized handle, tick
    /// the dispatcher from a "main thread" helper, assert the oneshot
    /// returns the string the closure produced.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn round_trip_forwards_string_result() {
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle = dispatcher_to_executor_handle(dispatcher.clone(), &Handle::current());

        let dispatcher_tick = dispatcher.clone();
        let ticker = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                let outcome = dispatcher_tick.tick(16);
                if outcome.jobs_executed > 0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("ticker saw no jobs within deadline");
        });

        let got = handle
            .execute(Box::new(|| "hello".to_string()))
            .await
            .unwrap();
        assert_eq!(got, "hello");
        ticker.join().unwrap();
    }

    /// Panics close the typed task result channel.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn panic_closes_typed_result_channel() {
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle = dispatcher_to_executor_handle(dispatcher.clone(), &Handle::current());

        let dispatcher_tick = dispatcher.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            dispatcher_tick.tick(16);
        });

        let error = handle
            .execute(Box::new(|| panic!("boom in closure")))
            .await
            .unwrap_err();
        assert!(matches!(error, crate::executor::ExecutorError::Closed));
    }

    /// After dispatcher shutdown, typed task result channels close.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_closes_typed_result_channel() {
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle = dispatcher_to_executor_handle(dispatcher.clone(), &Handle::current());

        dispatcher.shutdown();

        let error = handle
            .execute(Box::new(|| "never runs".to_string()))
            .await
            .unwrap_err();
        assert!(matches!(error, crate::executor::ExecutorError::Closed));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_bridge_tasks_drain_in_single_host_tick() {
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle = dispatcher_to_executor_handle(dispatcher.clone(), &Handle::current());

        let mut futs = Vec::with_capacity(DEFAULT_BRIDGE_QUEUE_DEPTH);
        for i in 0..DEFAULT_BRIDGE_QUEUE_DEPTH {
            let h = handle.clone();
            futs.push(tokio::spawn(async move {
                h.execute(Box::new(move || format!("maya-{i}"))).await
            }));
        }

        // Wait until all 16 tasks have been concurrently posted into QueueDispatcher
        // before executing a single host tick.
        tokio::time::timeout(Duration::from_secs(2), async {
            while dispatcher.pending() < DEFAULT_BRIDGE_QUEUE_DEPTH {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("bridge concurrently enqueued full batch without waiting on tick");

        let outcome = dispatcher.tick(DEFAULT_BRIDGE_QUEUE_DEPTH);
        assert_eq!(outcome.jobs_executed, DEFAULT_BRIDGE_QUEUE_DEPTH);

        for (i, fut) in futs.into_iter().enumerate() {
            let res = fut.await.unwrap().unwrap();
            assert_eq!(res, format!("maya-{i}"));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn host_bridge_high_concurrency_stress() {
        const WORKERS: usize = 4;
        const PER_WORKER: usize = 100;
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle =
            dispatcher_to_executor_handle_with_capacity(dispatcher.clone(), &Handle::current(), 16);

        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_tick = stop.clone();
        let d_tick = dispatcher.clone();
        let ticker = std::thread::spawn(move || {
            while !stop_tick.load(Ordering::Acquire) || d_tick.has_pending() {
                let outcome = d_tick.tick(16);
                if outcome.jobs_executed == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });

        let mut join_handles = Vec::with_capacity(WORKERS);
        for w in 0..WORKERS {
            let h = handle.clone();
            let dcc = if w % 2 == 0 { "maya" } else { "blender" };
            join_handles.push(tokio::spawn(async move {
                for i in 0..PER_WORKER {
                    let expected = format!("{dcc}:{w}:{i}");
                    let ret = expected.clone();
                    let got = h.execute(Box::new(move || ret)).await.unwrap();
                    assert_eq!(got, expected);
                }
            }));
        }

        for j in join_handles {
            j.await.unwrap();
        }
        stop.store(true, Ordering::Release);
        ticker.join().unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bridge_stats_drain_cleanly_after_completed_tasks() {
        const TOTAL: usize = 100;
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle =
            dispatcher_to_executor_handle_with_capacity(dispatcher.clone(), &Handle::current(), 16);

        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_tick = stop.clone();
        let d_tick = dispatcher.clone();
        let ticker = std::thread::spawn(move || {
            while !stop_tick.load(Ordering::Acquire) || d_tick.has_pending() {
                let outcome = d_tick.tick(16);
                if outcome.jobs_executed == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });

        for i in 0..TOTAL {
            let expected = format!("task-{i}");
            let ret = expected.clone();
            let got = handle.execute(Box::new(move || ret)).await.unwrap();
            assert_eq!(got, expected);
        }

        stop.store(true, Ordering::Release);
        ticker.join().unwrap();

        let stats = handle.queue_stats();
        assert_eq!(stats.pending, 0, "drained bridge must have zero pending");
        assert_eq!(stats.total_enqueued, TOTAL as u64);
        assert_eq!(stats.total_dequeued, TOTAL as u64);
        assert!(
            stats.oldest_wait_ms.is_none(),
            "oldest_wait_ms must clear after bridge drain"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bridge_stats_stay_bounded_at_capacity_when_dispatcher_stalls() {
        const CAP: usize = 4;
        let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
        let handle = dispatcher_to_executor_handle_with_capacity(
            dispatcher.clone(),
            &Handle::current(),
            CAP,
        );

        // Drain 10 tasks first to verify prior completions do not inflate pending().
        let d_tick = dispatcher.clone();
        let ticker = std::thread::spawn(move || {
            for _ in 0..200 {
                if d_tick.tick(16).jobs_executed >= 10 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        for i in 0..10 {
            let out = handle
                .execute(Box::new(move || format!("ok-{i}")))
                .await
                .unwrap();
            assert_eq!(out, format!("ok-{i}"));
        }
        ticker.join().unwrap();
        assert_eq!(handle.queue_stats().pending, 0);

        // Now stall the dispatcher and fill in_flight (CAP) + mpsc channel (CAP).
        let mut stalled = Vec::with_capacity(CAP * 2);
        for i in 0..(CAP * 2) {
            let h = handle.clone();
            stalled.push(tokio::spawn(async move {
                h.execute(Box::new(move || format!("stall-{i}"))).await
            }));
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            while dispatcher.pending() < CAP || handle.queue_stats().pending < CAP {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("bridge filled in_flight and channel");

        let stats = handle.queue_stats();
        assert_eq!(stats.capacity, Some(CAP));
        assert!(
            stats.pending <= CAP,
            "pending ({}) must never exceed channel capacity ({CAP})",
            stats.pending
        );

        dispatcher.shutdown();
        for task in stalled {
            let _ = task.await;
        }
    }
}
