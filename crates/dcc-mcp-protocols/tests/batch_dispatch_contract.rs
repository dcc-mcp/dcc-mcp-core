//! Contract tests for `dcc_mcp_protocols::batch_dispatch`.

use dcc_mcp_protocols::batch_dispatch::{
    BATCH_DISPATCH_SCHEMA_VERSION, BatchDispatchRequest, BatchDispatchResponse, BatchFailureMode,
    BatchOp, BatchOpResult, BatchOpStatus, BatchStatus, BatchSummary, BatchValidationError,
    StepOutcome, aggregate_batch_status, execute_batch,
};
use serde_json::json;

#[test]
fn contract_all_succeeded_roundtrips_json() {
    let req = BatchDispatchRequest::new(
        BatchFailureMode::StopOnError,
        vec![
            BatchOp::new("maya.scene.create_sphere", Some(json!({"radius": 1.5})))
                .with_id("create"),
            BatchOp::new("blender.render.preview", Some(json!({"samples": 16}))).with_id("render"),
        ],
    )
    .with_request_id("req-batch-001");

    let encoded_req = serde_json::to_string(&req).unwrap();
    let decoded_req: BatchDispatchRequest = serde_json::from_str(&encoded_req).unwrap();
    assert_eq!(decoded_req.schema_version, BATCH_DISPATCH_SCHEMA_VERSION);
    assert!(decoded_req.validate().is_ok());

    let resp = execute_batch(&decoded_req, |_idx, op| {
        StepOutcome::ok(Some(json!({"executed": op.op})))
    })
    .unwrap();
    let encoded_resp = serde_json::to_string(&resp).unwrap();
    let decoded_resp: BatchDispatchResponse = serde_json::from_str(&encoded_resp).unwrap();

    assert_eq!(decoded_resp.request_id.as_deref(), Some("req-batch-001"));
    assert_eq!(decoded_resp.status, BatchStatus::Succeeded);
    assert!(decoded_resp.ok);
    assert_eq!(
        decoded_resp.summary,
        BatchSummary {
            total: 2,
            succeeded: 2,
            failed: 0,
            not_executed: 0,
        }
    );
    assert!(decoded_resp.verify_integrity().is_ok());
}

#[test]
fn contract_stop_on_error_reports_partial_failure_and_not_executed_steps() {
    let raw = json!({
        "request_id": "req-stop-002",
        "mode": "stop_on_error",
        "ops": [
            {"id": "step-1", "op": "houdini.geo.create", "args": {}},
            {"id": "step-2", "op": "houdini.rop.cook", "args": {"frame": 10}},
            {"id": "step-3", "op": "photoshop.doc.export", "args": {"format": "png"}}
        ]
    });
    let req: BatchDispatchRequest = serde_json::from_value(raw).unwrap();
    let mut visited = Vec::new();
    let resp = execute_batch(&req, |index, _op| {
        visited.push(index);
        if index == 1 {
            StepOutcome::err("COOK_FAILED", "missing cache input")
                .with_rollback_hint("delete temporary node from step-1")
        } else {
            StepOutcome::ok(None)
        }
    })
    .unwrap();

    assert_eq!(visited, vec![0, 1]);
    assert_eq!(resp.status, BatchStatus::PartialFailure);
    assert!(!resp.ok);
    assert_eq!(resp.results[0].status, BatchOpStatus::Succeeded);
    assert_eq!(resp.results[1].status, BatchOpStatus::Failed);
    assert_eq!(resp.results[2].status, BatchOpStatus::NotExecuted);
    assert_eq!(
        resp.results[1].rollback_hint.as_deref(),
        Some("delete temporary node from step-1")
    );
    assert!(resp.verify_integrity().is_ok());
}

#[test]
fn contract_continue_mode_executes_all_and_rejects_forged_success() {
    let req = BatchDispatchRequest::new(
        BatchFailureMode::Continue,
        vec![
            BatchOp::new("maya.layer.create", None),
            BatchOp::new("maya.layer.assign", None),
            BatchOp::new("custom.studio.publish", None),
        ],
    );
    let resp = execute_batch(&req, |index, _op| {
        if index == 1 {
            StepOutcome::err("ACTION_FAILED", "target layer locked")
        } else {
            StepOutcome::ok(Some(json!({"step": index})))
        }
    })
    .unwrap();

    assert_eq!(resp.status, BatchStatus::PartialFailure);
    assert!(!resp.ok);
    assert_eq!(resp.summary.succeeded, 2);
    assert_eq!(resp.summary.failed, 1);
    assert_eq!(resp.summary.not_executed, 0);

    let forged = BatchDispatchResponse {
        status: BatchStatus::Succeeded,
        ok: true,
        ..resp
    };
    assert_eq!(
        forged.verify_integrity(),
        Err(BatchValidationError::AggregateStatusMismatch {
            expected: BatchStatus::PartialFailure,
            actual: BatchStatus::Succeeded,
        })
    );
}

#[test]
fn contract_rejects_empty_and_malformed_requests() {
    let empty_req: BatchDispatchRequest = serde_json::from_value(json!({"ops": []})).unwrap();
    assert_eq!(empty_req.validate(), Err(BatchValidationError::EmptyOps));

    let bad_args_req: BatchDispatchRequest = serde_json::from_value(json!({
        "ops": [{"op": "blender.object.add", "args": "not-an-object"}]
    }))
    .unwrap();
    assert_eq!(
        bad_args_req.validate(),
        Err(BatchValidationError::InvalidOpArgs {
            index: 0,
            actual_kind: "string",
        })
    );

    assert_eq!(
        aggregate_batch_status(&[BatchOpResult::failed(
            0,
            None,
            "custom.step",
            "ERR",
            "failed",
            None,
        )]),
        BatchStatus::Failed
    );
}
