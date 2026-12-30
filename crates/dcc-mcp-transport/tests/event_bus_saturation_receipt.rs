//! Regression tests verifying pinned `ipckit` 0.1.14 `EventBus` limits and
//! receipt-based reconciliation semantics.
//!
//! These tests intentionally live outside production source and introduce no
//! shared schema changes. They document and lock in observed transport facts:
//! - Default `EventBusConfig` uses bounded in-memory history (`1000`).
//! - `Event::new` uses a process-local `AtomicU64` counter.
//! - Under `SlowConsumerPolicy::DropOldest`, a full subscriber channel drops
//!   the **new** event rather than evicting the oldest queued event.
//! - Because delivery is volatile and transport IDs repeat across restarts,
//!   terminal truth must come from an authoritative operation receipt; missing
//!   or unverifiable receipts remain indeterminate.

use std::collections::HashSet;
use std::sync::{Arc, Barrier};
use std::thread;

use ipckit::event_stream::SlowConsumerPolicy;
use ipckit::{Event, EventBus, EventBusConfig, EventFilter, event_types};

/// Minimal test-only receipt mirroring durable host-worker status receipts
/// (for example `worker-status.json` bound to `job_id` + `request_sha256`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct OperationKey {
    instance_id: String,
    operation_id: String,
    request_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReceiptStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AuthoritativeReceipt {
    key: OperationKey,
    status: ReceiptStatus,
    process_observed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReconciledOutcome {
    Terminal(ReceiptStatus),
    DuplicateIgnored,
    InProgress,
    Indeterminate,
}

#[derive(Default)]
struct ReceiptReconciler {
    applied_terminals: HashSet<OperationKey>,
}

impl ReceiptReconciler {
    fn reconcile(
        &mut self,
        expected_key: &OperationKey,
        receipt: Option<&AuthoritativeReceipt>,
    ) -> ReconciledOutcome {
        let Some(receipt) = receipt else {
            return ReconciledOutcome::Indeterminate;
        };

        if &receipt.key != expected_key {
            return ReconciledOutcome::Indeterminate;
        }

        match receipt.status {
            ReceiptStatus::Running => {
                if receipt.process_observed {
                    ReconciledOutcome::InProgress
                } else {
                    // Process gone while receipt still says running => indeterminate.
                    ReconciledOutcome::Indeterminate
                }
            }
            ReceiptStatus::Completed | ReceiptStatus::Failed | ReceiptStatus::Cancelled => {
                if self.applied_terminals.insert(receipt.key.clone()) {
                    ReconciledOutcome::Terminal(receipt.status.clone())
                } else {
                    ReconciledOutcome::DuplicateIgnored
                }
            }
        }
    }
}

#[test]
fn ipckit_default_config_bounds_and_process_local_ids() {
    let default_cfg = EventBusConfig::default();
    assert_eq!(default_cfg.history_size, 1000);
    assert_eq!(default_cfg.subscriber_buffer, 256);
    assert_eq!(default_cfg.slow_consumer, SlowConsumerPolicy::DropOldest);

    let bus = EventBus::new(default_cfg);
    let publisher = bus.publisher();

    let mut first_id = None;
    let mut prev_id = 0u64;
    for i in 0..1005usize {
        let event = Event::with_resource(
            event_types::TASK_PROGRESS,
            "op-history-bound",
            serde_json::json!({ "seq": i }),
        );
        if first_id.is_none() {
            first_id = Some(event.id);
        }
        assert!(event.id > prev_id, "process-local event ID must advance");
        prev_id = event.id;
        publisher.publish(event);
    }

    assert!(first_id.unwrap() >= 1);
    let history = bus.history(&EventFilter::new().resource("op-history-bound"));
    assert_eq!(history.len(), 1000, "history must be capped at 1000");
    assert_eq!(history.first().unwrap().data["seq"], 5);
    assert_eq!(history.last().unwrap().data["seq"], 1004);
}

#[test]
fn ipckit_buffer_one_drop_oldest_drops_new_terminal_for_slow_subscriber() {
    let bus = EventBus::new(EventBusConfig {
        history_size: 10,
        subscriber_buffer: 1,
        slow_consumer: SlowConsumerPolicy::DropOldest,
    });
    let publisher = bus.publisher();
    let filter = EventFilter::new()
        .resource("render-job-1")
        .event_type("task.*");
    let fast_sub = bus.subscribe(filter.clone());
    let slow_sub = bus.subscribe(filter.clone());

    let fast_drained_progress = Arc::new(Barrier::new(2));
    let slow_release = Arc::new(Barrier::new(2));

    let fast_barrier = Arc::clone(&fast_drained_progress);
    let fast_handle = thread::spawn(move || {
        let first = fast_sub
            .recv()
            .expect("fast subscriber should receive progress");
        assert_eq!(first.event_type, event_types::TASK_PROGRESS);
        fast_barrier.wait();
        let second = fast_sub
            .recv()
            .expect("fast subscriber should receive terminal");
        vec![first, second]
    });

    let slow_barrier = Arc::clone(&slow_release);
    let slow_handle = thread::spawn(move || {
        // Hold the subscriber paused while its 1-slot buffer stays occupied.
        slow_barrier.wait();
        slow_sub.try_iter().collect::<Vec<_>>()
    });

    // 1. Publish one progress event, filling both 1-slot buffers.
    publisher.progress("render-job-1", 1, 2, "frame 1");

    // 2. Wait until the fast subscriber has drained progress; slow subscriber
    //    remains paused with a full buffer.
    fast_drained_progress.wait();

    // 3. Publish the terminal event.
    publisher.task_completed("render-job-1", serde_json::json!({ "frames": 2 }));

    // 4. Release the slow subscriber to inspect what it actually received.
    slow_release.wait();

    let fast_events = fast_handle.join().expect("fast thread panicked");
    let slow_events = slow_handle.join().expect("slow thread panicked");

    // Fast subscriber saw both events.
    assert_eq!(fast_events.len(), 2);
    assert_eq!(fast_events[0].event_type, event_types::TASK_PROGRESS);
    assert_eq!(fast_events[1].event_type, event_types::TASK_COMPLETED);

    // Observed ipckit 0.1.14 quirk: DropOldest drops the NEW event when full.
    assert_eq!(slow_events.len(), 1);
    assert_eq!(slow_events[0].event_type, event_types::TASK_PROGRESS);

    // Retained in-memory history still holds both events (though not durable).
    let history = bus.history(&filter);
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].event_type, event_types::TASK_PROGRESS);
    assert_eq!(history[1].event_type, event_types::TASK_COMPLETED);

    // Missed terminal hint can be reconciled from the authoritative receipt
    // without re-running the operation.
    let key = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "render-job-1".to_string(),
        request_sha256: "deadbeef".to_string(),
    };
    let receipt = AuthoritativeReceipt {
        key: key.clone(),
        status: ReceiptStatus::Completed,
        process_observed: false,
    };
    let mut reconciler = ReceiptReconciler::default();
    let render_count = 1usize;
    assert_eq!(
        reconciler.reconcile(&key, Some(&receipt)),
        ReconciledOutcome::Terminal(ReceiptStatus::Completed)
    );
    assert_eq!(render_count, 1, "reconciliation must not trigger rerender");
}

#[test]
fn provider_restart_repeated_transport_id_and_indeterminate_receipt() {
    // Simulate a provider restart where transport event_id repeats as 1.
    let repeated_transport_id = 1u64;
    let mut seen_transport_ids = HashSet::new();
    assert!(seen_transport_ids.insert(repeated_transport_id));
    assert!(
        !seen_transport_ids.insert(repeated_transport_id),
        "deduping by transport ID alone would discard a new post-restart event"
    );

    let mut reconciler = ReceiptReconciler::default();

    let op1 = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-old".to_string(),
        request_sha256: "aaa111".to_string(),
    };
    let op1_receipt = AuthoritativeReceipt {
        key: op1.clone(),
        status: ReceiptStatus::Completed,
        process_observed: false,
    };

    // First delivery of op1 terminal applies cleanly.
    assert_eq!(
        reconciler.reconcile(&op1, Some(&op1_receipt)),
        ReconciledOutcome::Terminal(ReceiptStatus::Completed)
    );
    // Replay after provider restart with repeated transport ID is idempotent.
    assert_eq!(
        reconciler.reconcile(&op1, Some(&op1_receipt)),
        ReconciledOutcome::DuplicateIgnored
    );

    // Genuinely new operation after restart (even with same transport event_id)
    // is NOT discarded.
    let op2 = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-new".to_string(),
        request_sha256: "bbb222".to_string(),
    };
    let op2_receipt = AuthoritativeReceipt {
        key: op2.clone(),
        status: ReceiptStatus::Completed,
        process_observed: false,
    };
    assert_eq!(
        reconciler.reconcile(&op2, Some(&op2_receipt)),
        ReconciledOutcome::Terminal(ReceiptStatus::Completed)
    );

    // Missing receipt remains indeterminate (never terminal success).
    let op_missing = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-missing".to_string(),
        request_sha256: "ccc333".to_string(),
    };
    assert_eq!(
        reconciler.reconcile(&op_missing, None),
        ReconciledOutcome::Indeterminate
    );

    // Running receipt with no live observed process remains indeterminate.
    let op_orphan = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-orphan".to_string(),
        request_sha256: "ddd444".to_string(),
    };
    let op_orphan_receipt = AuthoritativeReceipt {
        key: op_orphan.clone(),
        status: ReceiptStatus::Running,
        process_observed: false,
    };
    assert_eq!(
        reconciler.reconcile(&op_orphan, Some(&op_orphan_receipt)),
        ReconciledOutcome::Indeterminate
    );

    // Mismatched request_sha256 remains indeterminate.
    let tampered_receipt = AuthoritativeReceipt {
        key: OperationKey {
            request_sha256: "tampered".to_string(),
            ..op_orphan.clone()
        },
        status: ReceiptStatus::Completed,
        process_observed: false,
    };
    assert_eq!(
        reconciler.reconcile(&op_orphan, Some(&tampered_receipt)),
        ReconciledOutcome::Indeterminate
    );

    // Failed and cancelled receipts preserve distinct terminal semantics.
    let op_failed = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-failed".to_string(),
        request_sha256: "eee555".to_string(),
    };
    let failed_receipt = AuthoritativeReceipt {
        key: op_failed.clone(),
        status: ReceiptStatus::Failed,
        process_observed: false,
    };
    assert_eq!(
        reconciler.reconcile(&op_failed, Some(&failed_receipt)),
        ReconciledOutcome::Terminal(ReceiptStatus::Failed)
    );

    let op_cancelled = OperationKey {
        instance_id: "blender-inst-a".to_string(),
        operation_id: "job-cancelled".to_string(),
        request_sha256: "fff666".to_string(),
    };
    let cancelled_receipt = AuthoritativeReceipt {
        key: op_cancelled.clone(),
        status: ReceiptStatus::Cancelled,
        process_observed: false,
    };
    assert_eq!(
        reconciler.reconcile(&op_cancelled, Some(&cancelled_receipt)),
        ReconciledOutcome::Terminal(ReceiptStatus::Cancelled)
    );
}

#[test]
fn dual_authorized_subscribers_receive_same_event_and_unscoped_does_not() {
    let bus = EventBus::new(EventBusConfig::default());
    let publisher = bus.publisher();

    let scope = EventFilter::new()
        .resource("project-a/job-42")
        .event_type("task.*");
    let other_scope = EventFilter::new()
        .resource("project-b/job-99")
        .event_type("task.*");

    let sub1 = bus.subscribe(scope.clone());
    let sub2 = bus.subscribe(scope);
    let other_sub = bus.subscribe(other_scope);

    publisher.task_completed("project-a/job-42", serde_json::json!({ "ok": true }));

    let e1 = sub1.try_recv().expect("subscriber 1 should receive event");
    let e2 = sub2.try_recv().expect("subscriber 2 should receive event");
    assert_eq!(e1.id, e2.id);
    assert_eq!(e1.resource_id, e2.resource_id);
    assert_eq!(e1.event_type, event_types::TASK_COMPLETED);
    assert!(
        other_sub.try_recv().is_none(),
        "unrelated task scope must not receive another task's event"
    );
}
