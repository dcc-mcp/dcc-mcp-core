//! Integration tests for instance-scoped lifecycle event bridging and
//! authoritative receipt reconciliation (`ScopedEventBridge`).

use std::time::{Duration, Instant};

use dcc_mcp_transport::{
    AuthoritativeReceipt, LifecycleCapability, LifecycleState, OperationIdentity,
    ReconciledOutcome, ScopedEventBridge, ScopedSubscriptionError,
};
use ipckit::event_stream::SlowConsumerPolicy;
use ipckit::{EventBus, EventBusConfig, event_types};
use serde_json::json;

const SHA_A: &str = "9ad7de7c72479a0e4351884f7e72e2aaae1ab7afe868423ce1a9ebab98f22d01";
const SHA_B: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn blender_bridge(bus: EventBus, instance_id: &str) -> ScopedEventBridge {
    ScopedEventBridge::new(
        bus,
        LifecycleCapability::authoritative(
            instance_id,
            "blender_owned_worker",
            "worker-status.json",
        ),
    )
}

#[test]
fn dual_authorized_subscribers_receive_same_event_and_unauthorized_rejected() {
    let bus = EventBus::new(EventBusConfig::default());
    let bridge = blender_bridge(bus, "blender-inst-1");
    let op = OperationIdentity::new("blender-inst-1", "job-42", SHA_A).with_scene_epoch(1);
    let other_op = OperationIdentity::new("blender-inst-1", "job-99", SHA_B).with_scene_epoch(1);

    assert_eq!(
        bridge
            .authorize_subscription("blender-inst-1", &op, false)
            .err(),
        Some(ScopedSubscriptionError::UnauthorizedInstance)
    );
    assert_eq!(
        bridge
            .authorize_subscription("blender-inst-other", &op, true)
            .err(),
        Some(ScopedSubscriptionError::UnauthorizedInstance)
    );
    assert_eq!(
        bridge
            .authorize_subscription(
                "blender-inst-1",
                &OperationIdentity::new("blender-inst-1", "j", "short"),
                true
            )
            .err(),
        Some(ScopedSubscriptionError::InvalidIdentity)
    );

    let mut sub1 = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("sub1 authorized");
    let mut sub2 = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("sub2 authorized");
    let mut unrelated = bridge
        .authorize_subscription("blender-inst-1", &other_op, true)
        .expect("other authorized");
    assert_eq!(bridge.active_subscription_count(), 3);

    let event_id = bridge
        .publish_lifecycle(&op, event_types::TASK_COMPLETED, json!({ "frames": 1 }))
        .expect("publish succeeds");

    let e1 = sub1
        .recv_timeout(Duration::from_secs(2))
        .expect("sub1 receives terminal");
    let e2 = sub2
        .recv_timeout(Duration::from_secs(2))
        .expect("sub2 receives terminal");
    assert_eq!(e1.id, event_id);
    assert_eq!(e1.id, e2.id);
    assert_eq!(e1.data["operation_id"], "job-42");
    assert_eq!(e1.data["request_sha256"], SHA_A);
    assert_eq!(e1.data["scene_epoch"], 1);
    assert!(
        unrelated.try_recv().is_none(),
        "unrelated operation scope must not receive another operation's event"
    );
}

#[test]
fn slow_subscriber_reconciles_missed_terminal_from_worker_status_receipt() {
    let bus = EventBus::new(EventBusConfig {
        history_size: 16,
        subscriber_buffer: 1,
        slow_consumer: SlowConsumerPolicy::DropOldest,
    });
    let bridge = blender_bridge(bus, "blender-inst-1");
    let op = OperationIdentity::new("blender-inst-1", "d34a8ffeda2641f29d33025d0e46a982", SHA_A)
        .with_scene_epoch(1);

    let mut fast = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("fast subscriber");
    let mut slow = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("slow subscriber");

    // Fill both 1-slot buffers with a progress event.
    bridge
        .publish_lifecycle(
            &op,
            event_types::TASK_PROGRESS,
            json!({ "detail": "render_pre" }),
        )
        .expect("publish progress");
    let fast_first = fast
        .recv_timeout(Duration::from_secs(2))
        .expect("fast sees progress");
    assert_eq!(fast_first.event_type, event_types::TASK_PROGRESS);

    // Emit terminal event while slow subscriber's 1-slot buffer is still full.
    let published_at = Instant::now();
    bridge
        .publish_lifecycle(
            &op,
            event_types::TASK_COMPLETED,
            json!({ "detail": "render_complete" }),
        )
        .expect("publish terminal");
    let fast_terminal = fast
        .recv_timeout(Duration::from_secs(2))
        .expect("fast sees terminal");
    assert_eq!(fast_terminal.event_type, event_types::TASK_COMPLETED);

    // Under ipckit DropOldest, the slow subscriber retains only progress and misses terminal.
    let slow_first = slow.try_recv().expect("slow retained progress");
    assert_eq!(slow_first.event_type, event_types::TASK_PROGRESS);
    assert!(slow.try_recv().is_none(), "slow missed terminal hint");

    // Reconcile from the authoritative worker-status.json shape without rerendering.
    let raw_receipt = json!({
        "job_id": op.operation_id,
        "kind": "render_probe",
        "status": "completed",
        "request_sha256": SHA_A,
        "artifact_path": "frame_0001.png"
    });
    let outcome = slow.reconcile_with(&bridge, |id| {
        AuthoritativeReceipt::from_worker_status_json(
            &id.instance_id,
            id.scene_epoch,
            &raw_receipt,
            false,
            true,
        )
    });
    let reconcile_latency = published_at.elapsed();
    assert!(
        reconcile_latency < Duration::from_secs(2),
        "reconcile latency unexpectedly high: {reconcile_latency:?}"
    );
    match outcome {
        ReconciledOutcome::Terminal { state, receipt } => {
            assert_eq!(state, LifecycleState::Completed);
            assert!(receipt.output_verified);
            assert_eq!(receipt.artifact_path.as_deref(), Some("frame_0001.png"));
        }
        other => panic!("expected terminal completed outcome, got {other:?}"),
    }

    // Replaying the same terminal receipt is idempotent.
    let replay = AuthoritativeReceipt::from_worker_status_json(
        &op.instance_id,
        op.scene_epoch,
        &raw_receipt,
        false,
        true,
    );
    assert_eq!(
        bridge.reconcile(&op, replay.as_ref()),
        ReconciledOutcome::DuplicateIgnored
    );
}

#[test]
fn progress_only_source_and_invalid_receipts_stay_indeterminate() {
    let bus = EventBus::new(EventBusConfig::default());
    let memory_bridge = ScopedEventBridge::new(
        bus.clone(),
        LifecycleCapability::progress_only(
            "blender-inst-1",
            "blender_memory_job",
            "start_render_job stores status only in process memory",
        ),
    );
    assert!(memory_bridge.capability().progress_only);
    assert!(!memory_bridge.capability().authoritative_receipt_supported);

    let op = OperationIdentity::new("blender-inst-1", "mem-job", SHA_A).with_scene_epoch(1);
    let receipt = AuthoritativeReceipt {
        identity: op.clone(),
        status: LifecycleState::Completed,
        process_observed: false,
        output_verified: false,
        artifact_path: None,
        error: None,
    };
    assert_eq!(
        memory_bridge.reconcile(&op, Some(&receipt)),
        ReconciledOutcome::Indeterminate {
            reason: "progress_only_source"
        }
    );

    let bridge = blender_bridge(bus, "blender-inst-1");
    assert_eq!(
        bridge.reconcile(&op, None),
        ReconciledOutcome::Indeterminate {
            reason: "missing_authoritative_receipt"
        }
    );

    let orphan = AuthoritativeReceipt {
        status: LifecycleState::Running,
        process_observed: false,
        ..receipt.clone()
    };
    assert_eq!(
        bridge.reconcile(&op, Some(&orphan)),
        ReconciledOutcome::Indeterminate {
            reason: "running_without_observed_process"
        }
    );

    let tampered = AuthoritativeReceipt {
        identity: OperationIdentity::new("blender-inst-1", "mem-job", SHA_B).with_scene_epoch(1),
        ..receipt
    };
    assert_eq!(
        bridge.reconcile(&op, Some(&tampered)),
        ReconciledOutcome::Indeterminate {
            reason: "request_sha256_mismatch"
        }
    );
}

#[test]
fn same_path_reopen_epoch_prevents_stale_event_revival_and_explicit_failures() {
    let bus = EventBus::new(EventBusConfig::default());
    let bridge = blender_bridge(bus, "blender-inst-1");

    let op_epoch_1 =
        OperationIdentity::new("blender-inst-1", "job-reopen", SHA_A).with_scene_epoch(1);
    let op_epoch_2 =
        OperationIdentity::new("blender-inst-1", "job-reopen", SHA_A).with_scene_epoch(2);

    let mut sub_epoch_2 = bridge
        .authorize_subscription("blender-inst-1", &op_epoch_2, true)
        .expect("epoch 2 sub");

    // Stale event from epoch 1 must be ignored by epoch 2 subscriber.
    bridge
        .publish_lifecycle(
            &op_epoch_1,
            event_types::TASK_COMPLETED,
            json!({ "stale": true }),
        )
        .expect("publish stale");
    assert!(sub_epoch_2.try_recv().is_none());

    // Advance scene epoch after same-process same-path reopen.
    bridge.advance_scene_epoch("blender-inst-1", "job-reopen", 2);
    let stale_receipt = AuthoritativeReceipt {
        identity: op_epoch_1.clone(),
        status: LifecycleState::Completed,
        process_observed: false,
        output_verified: true,
        artifact_path: None,
        error: None,
    };
    assert_eq!(
        bridge.reconcile(&op_epoch_1, Some(&stale_receipt)),
        ReconciledOutcome::Indeterminate {
            reason: "stale_scene_epoch"
        }
    );

    // Explicit failed and cancelled states remain distinct.
    let failed_op = OperationIdentity::new("blender-inst-1", "job-fail", SHA_A).with_scene_epoch(2);
    let failed_receipt = AuthoritativeReceipt {
        identity: failed_op.clone(),
        status: LifecycleState::Failed,
        process_observed: false,
        output_verified: false,
        artifact_path: None,
        error: Some("render exited with code 1".to_string()),
    };
    assert!(matches!(
        bridge.reconcile(&failed_op, Some(&failed_receipt)),
        ReconciledOutcome::Terminal {
            state: LifecycleState::Failed,
            ..
        }
    ));

    let cancel_op =
        OperationIdentity::new("blender-inst-1", "job-cancel", SHA_B).with_scene_epoch(2);
    let cancel_receipt = AuthoritativeReceipt {
        identity: cancel_op.clone(),
        status: LifecycleState::Cancelled,
        process_observed: false,
        output_verified: false,
        artifact_path: None,
        error: None,
    };
    assert!(matches!(
        bridge.reconcile(&cancel_op, Some(&cancel_receipt)),
        ReconciledOutcome::Terminal {
            state: LifecycleState::Cancelled,
            ..
        }
    ));
}

#[test]
fn revoke_and_stop_all_clean_owned_subscriptions() {
    let bus = EventBus::new(EventBusConfig::default());
    let bridge = blender_bridge(bus, "blender-inst-1");
    let op = OperationIdentity::new("blender-inst-1", "job-stop", SHA_A).with_scene_epoch(1);

    let mut sub1 = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("sub1");
    let mut sub2 = bridge
        .authorize_subscription("blender-inst-1", &op, true)
        .expect("sub2");
    assert_eq!(bridge.active_subscription_count(), 2);

    sub1.revoke();
    assert!(!sub1.is_active());
    assert_eq!(bridge.active_subscription_count(), 1);

    bridge
        .publish_lifecycle(&op, event_types::TASK_PROGRESS, json!({ "step": 1 }))
        .expect("publish");
    assert!(
        sub1.try_recv().is_none(),
        "revoked subscription yields nothing"
    );
    assert!(sub2.recv_timeout(Duration::from_secs(2)).is_some());

    bridge.stop_all();
    assert_eq!(bridge.active_subscription_count(), 0);
    assert!(!sub2.is_active());
    assert_eq!(
        sub2.reconcile_with(&bridge, |_| None),
        ReconciledOutcome::Indeterminate {
            reason: "subscription_revoked"
        }
    );
}
