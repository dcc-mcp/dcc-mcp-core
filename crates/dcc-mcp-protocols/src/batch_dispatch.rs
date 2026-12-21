//! Contract types, validation, and honest aggregation for ordered batch/macro dispatch.
//!
//! This module defines an additive, transport-neutral envelope for submitting an
//! ordered list of operations (`ops`) in a single request and reporting per-step
//! outcomes without masking partial failures.
//!
//! This slice is contract-only: it does not change gateway `/v1/call_batch`,
//! WebSocket bridge runtime wiring, or host adapter implementations.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current schema version for batch/macro dispatch envelopes.
pub const BATCH_DISPATCH_SCHEMA_VERSION: u32 = 1;

/// Default upper bound on operations per batch request, aligned with `/v1/call_batch`.
pub const DEFAULT_MAX_BATCH_OPS: usize = 25;

/// Execution policy when an operation in a batch fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchFailureMode {
    /// Abort on the first failed step and mark remaining steps as [`BatchOpStatus::NotExecuted`].
    #[default]
    StopOnError,
    /// Continue executing all remaining steps after a failure.
    Continue,
}

/// Execution status of a single operation within a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchOpStatus {
    /// The operation executed and succeeded.
    Succeeded,
    /// The operation executed and failed.
    Failed,
    /// The operation did not run (for example after an earlier failure in `stop_on_error` mode).
    NotExecuted,
}

/// Honest aggregate outcome across an entire batch dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Every operation executed and succeeded.
    Succeeded,
    /// At least one operation succeeded and at least one failed or was not executed.
    PartialFailure,
    /// Zero operations succeeded (all failed, all skipped, or empty results).
    Failed,
}

/// One ordered operation inside a [`BatchDispatchRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchOp {
    /// Optional caller-supplied identifier echoed onto the matching step result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Tool, action, or gateway slug to invoke. Must be non-empty after trimming.
    pub op: String,
    /// Optional JSON object arguments payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
}

impl BatchOp {
    /// Construct a new operation entry with optional object arguments.
    pub fn new(op: impl Into<String>, args: Option<Value>) -> Self {
        Self {
            id: None,
            op: op.into(),
            args,
        }
    }

    /// Attach a caller-supplied step correlation identifier.
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// Request envelope for an ordered batch/macro dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDispatchRequest {
    /// Envelope schema version (defaults to [`BATCH_DISPATCH_SCHEMA_VERSION`]).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Optional correlation identifier propagated across logs and responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Failure handling policy for ordered execution (defaults to `stop_on_error`).
    #[serde(default)]
    pub mode: BatchFailureMode,
    /// Ordered list of operations to execute. Must be non-empty.
    pub ops: Vec<BatchOp>,
}

impl BatchDispatchRequest {
    /// Construct a validated-shape request with default schema version and no `request_id`.
    pub fn new(mode: BatchFailureMode, ops: Vec<BatchOp>) -> Self {
        Self {
            schema_version: BATCH_DISPATCH_SCHEMA_VERSION,
            request_id: None,
            mode,
            ops,
        }
    }

    /// Attach a correlation `request_id`.
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// Validate this request using [`DEFAULT_MAX_BATCH_OPS`].
    pub fn validate(&self) -> Result<(), BatchValidationError> {
        self.validate_with_max_ops(DEFAULT_MAX_BATCH_OPS)
    }

    /// Validate this request with an explicit maximum operation count.
    pub fn validate_with_max_ops(&self, max_ops: usize) -> Result<(), BatchValidationError> {
        if self.schema_version != BATCH_DISPATCH_SCHEMA_VERSION {
            return Err(BatchValidationError::UnsupportedSchemaVersion {
                version: self.schema_version,
            });
        }
        if let Some(request_id) = &self.request_id
            && request_id.trim().is_empty()
        {
            return Err(BatchValidationError::InvalidRequestId);
        }
        if max_ops == 0 {
            return Err(BatchValidationError::InvalidMaxOps);
        }
        if self.ops.is_empty() {
            return Err(BatchValidationError::EmptyOps);
        }
        if self.ops.len() > max_ops {
            return Err(BatchValidationError::TooManyOps {
                count: self.ops.len(),
                max: max_ops,
            });
        }

        let mut seen_ids = HashSet::new();
        for (index, item) in self.ops.iter().enumerate() {
            if item.op.trim().is_empty() {
                return Err(BatchValidationError::InvalidOpName { index });
            }
            if let Some(id) = &item.id {
                if id.trim().is_empty() {
                    return Err(BatchValidationError::InvalidOpId { index });
                }
                if !seen_ids.insert(id.as_str()) {
                    return Err(BatchValidationError::DuplicateOpId {
                        index,
                        id: id.clone(),
                    });
                }
            }
            if let Some(args) = &item.args
                && !args.is_object()
            {
                return Err(BatchValidationError::InvalidOpArgs {
                    index,
                    actual_kind: value_kind(args),
                });
            }
        }

        Ok(())
    }
}

/// Structured error summary for a failed batch step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchOpError {
    /// Machine-readable error code (for example `"EXECUTION_FAILED"`).
    pub code: String,
    /// Concise human-readable failure summary.
    pub message: String,
}

/// Outcome reported for a single operation in a [`BatchDispatchResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchOpResult {
    /// Zero-based index matching the originating request `ops` entry.
    pub index: usize,
    /// Optional caller-supplied correlation identifier echoed from the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Echoed operation name from the request.
    pub op: String,
    /// Whether this step succeeded (`false` for both `failed` and `not_executed`).
    pub ok: bool,
    /// Explicit execution status for this step.
    pub status: BatchOpStatus,
    /// Optional structured result payload for a succeeded step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    /// Optional error summary for a failed step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<BatchOpError>,
    /// Optional hint describing how to compensate or roll back mutations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_hint: Option<String>,
}

impl BatchOpResult {
    /// Build a succeeded step result.
    pub fn succeeded(
        index: usize,
        id: Option<String>,
        op: impl Into<String>,
        output: Option<Value>,
    ) -> Self {
        Self {
            index,
            id,
            op: op.into(),
            ok: true,
            status: BatchOpStatus::Succeeded,
            output,
            error: None,
            rollback_hint: None,
        }
    }

    /// Build a failed step result with an error code, summary, and optional rollback hint.
    pub fn failed(
        index: usize,
        id: Option<String>,
        op: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
        rollback_hint: Option<String>,
    ) -> Self {
        Self {
            index,
            id,
            op: op.into(),
            ok: false,
            status: BatchOpStatus::Failed,
            output: None,
            error: Some(BatchOpError {
                code: code.into(),
                message: message.into(),
            }),
            rollback_hint,
        }
    }

    /// Build a result for a step that was not executed after an earlier abort.
    pub fn not_executed(
        index: usize,
        id: Option<String>,
        op: impl Into<String>,
        rollback_hint: Option<String>,
    ) -> Self {
        Self {
            index,
            id,
            op: op.into(),
            ok: false,
            status: BatchOpStatus::NotExecuted,
            output: None,
            error: None,
            rollback_hint,
        }
    }

    /// Returns `true` only when the step reports consistent success with no error payload.
    pub fn is_honest_success(&self) -> bool {
        self.ok && self.status == BatchOpStatus::Succeeded && self.error.is_none()
    }
}

/// Counts of step outcomes inside a [`BatchDispatchResponse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchSummary {
    /// Total number of operations represented in `results`.
    pub total: usize,
    /// Number of operations that strictly succeeded.
    pub succeeded: usize,
    /// Number of operations that failed (including inconsistent error payloads).
    pub failed: usize,
    /// Number of operations that were not executed.
    pub not_executed: usize,
}

/// Response envelope for an ordered batch/macro dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDispatchResponse {
    /// Envelope schema version (defaults to [`BATCH_DISPATCH_SCHEMA_VERSION`]).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Optional correlation identifier echoed from the originating request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Failure handling policy used for this execution.
    pub mode: BatchFailureMode,
    /// Honest aggregate outcome derived strictly from `results`.
    pub status: BatchStatus,
    /// Convenience flag: `true` if and only if `status == BatchStatus::Succeeded`.
    pub ok: bool,
    /// Outcome counts computed from `results`.
    pub summary: BatchSummary,
    /// Per-step results preserving the order of request `ops`.
    pub results: Vec<BatchOpResult>,
}

impl BatchDispatchResponse {
    /// Build a response envelope with honestly derived `status`, `ok`, and `summary`.
    pub fn from_results(
        request_id: Option<String>,
        mode: BatchFailureMode,
        results: Vec<BatchOpResult>,
    ) -> Self {
        let (status, summary) = summarize_results(&results);
        Self {
            schema_version: BATCH_DISPATCH_SCHEMA_VERSION,
            request_id,
            mode,
            status,
            ok: status == BatchStatus::Succeeded,
            summary,
            results,
        }
    }

    /// Verify internal consistency of a deserialized response envelope.
    ///
    /// Rejects forged aggregate statuses (for example `status: "succeeded"` when
    /// any step failed or was not executed), mismatched summaries, out-of-order
    /// indices, non-empty `output` on failed or not-executed steps, and steps
    /// executed after a failure in `stop_on_error` mode.
    pub fn verify_integrity(&self) -> Result<(), BatchValidationError> {
        if self.schema_version != BATCH_DISPATCH_SCHEMA_VERSION {
            return Err(BatchValidationError::UnsupportedSchemaVersion {
                version: self.schema_version,
            });
        }
        if let Some(request_id) = &self.request_id
            && request_id.trim().is_empty()
        {
            return Err(BatchValidationError::InvalidRequestId);
        }
        if self.results.is_empty() {
            return Err(BatchValidationError::EmptyOps);
        }

        let mut halted = false;
        for (expected_index, step) in self.results.iter().enumerate() {
            if step.index != expected_index {
                return Err(BatchValidationError::ResultIndexMismatch {
                    expected: expected_index,
                    actual: step.index,
                });
            }
            let consistent = match step.status {
                BatchOpStatus::Succeeded => step.ok && step.error.is_none(),
                BatchOpStatus::Failed => !step.ok && step.error.is_some() && step.output.is_none(),
                BatchOpStatus::NotExecuted => {
                    !step.ok && step.error.is_none() && step.output.is_none()
                }
            };
            if !consistent {
                return Err(BatchValidationError::InconsistentStepResult {
                    index: expected_index,
                });
            }
            if self.mode == BatchFailureMode::StopOnError {
                if halted && step.status != BatchOpStatus::NotExecuted {
                    return Err(BatchValidationError::InconsistentStepResult {
                        index: expected_index,
                    });
                }
                if step.status == BatchOpStatus::Failed {
                    halted = true;
                }
            }
        }

        let (expected_status, expected_summary) = summarize_results(&self.results);
        if self.summary != expected_summary {
            return Err(BatchValidationError::SummaryMismatch);
        }
        if self.status != expected_status || self.ok != (expected_status == BatchStatus::Succeeded)
        {
            return Err(BatchValidationError::AggregateStatusMismatch {
                expected: expected_status,
                actual: self.status,
            });
        }

        Ok(())
    }
}

/// Outcome returned by a step runner supplied to [`execute_batch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    /// Step executed successfully with an optional structured output value.
    Ok {
        /// Optional output payload.
        output: Option<Value>,
    },
    /// Step failed with a code, summary message, and optional rollback hint.
    Err {
        /// Machine-readable error code.
        code: String,
        /// Human-readable error summary.
        message: String,
        /// Optional rollback or compensation hint.
        rollback_hint: Option<String>,
    },
}

impl StepOutcome {
    /// Create a successful outcome.
    pub fn ok(output: Option<Value>) -> Self {
        Self::Ok { output }
    }

    /// Create a failed outcome without a rollback hint.
    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Err {
            code: code.into(),
            message: message.into(),
            rollback_hint: None,
        }
    }

    /// Attach a rollback hint when this outcome is [`StepOutcome::Err`].
    pub fn with_rollback_hint(mut self, hint: impl Into<String>) -> Self {
        if let Self::Err { rollback_hint, .. } = &mut self {
            *rollback_hint = Some(hint.into());
        }
        self
    }
}

/// Validation and integrity errors for batch/macro dispatch envelopes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchValidationError {
    /// `schema_version` does not match [`BATCH_DISPATCH_SCHEMA_VERSION`].
    UnsupportedSchemaVersion { version: u32 },
    /// `request_id` was provided as an empty or whitespace-only string.
    InvalidRequestId,
    /// Caller configured a zero `max_ops` limit.
    InvalidMaxOps,
    /// `ops` (or `results` in integrity verification) was empty.
    EmptyOps,
    /// `ops` exceeded the configured maximum length.
    TooManyOps { count: usize, max: usize },
    /// An operation name was empty or whitespace-only.
    InvalidOpName { index: usize },
    /// An operation `id` was empty or whitespace-only.
    InvalidOpId { index: usize },
    /// Two operations shared the same non-empty `id`.
    DuplicateOpId { index: usize, id: String },
    /// An operation `args` value was present but not a JSON object.
    InvalidOpArgs {
        index: usize,
        actual_kind: &'static str,
    },
    /// A step result index did not match its array position.
    ResultIndexMismatch { expected: usize, actual: usize },
    /// A step result violated `ok`/`status`/`error`/`output` or failure-mode invariants.
    InconsistentStepResult { index: usize },
    /// A response `summary` did not match its `results` counts.
    SummaryMismatch,
    /// A response `status` or `ok` flag contradicted its `results`.
    AggregateStatusMismatch {
        expected: BatchStatus,
        actual: BatchStatus,
    },
}

impl BatchValidationError {
    /// Return a stable machine-readable UPPER_SNAKE_CASE error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedSchemaVersion { .. } => "UNSUPPORTED_SCHEMA_VERSION",
            Self::InvalidRequestId => "INVALID_REQUEST_ID",
            Self::InvalidMaxOps => "INVALID_MAX_OPS",
            Self::EmptyOps => "EMPTY_OPS",
            Self::TooManyOps { .. } => "TOO_MANY_OPS",
            Self::InvalidOpName { .. } => "INVALID_OP_NAME",
            Self::InvalidOpId { .. } => "INVALID_OP_ID",
            Self::DuplicateOpId { .. } => "DUPLICATE_OP_ID",
            Self::InvalidOpArgs { .. } => "INVALID_OP_ARGS",
            Self::ResultIndexMismatch { .. } => "RESULT_INDEX_MISMATCH",
            Self::InconsistentStepResult { .. } => "INCONSISTENT_STEP_RESULT",
            Self::SummaryMismatch => "SUMMARY_MISMATCH",
            Self::AggregateStatusMismatch { .. } => "AGGREGATE_STATUS_MISMATCH",
        }
    }
}

impl fmt::Display for BatchValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion { version } => {
                write!(
                    f,
                    "unsupported batch dispatch schema_version {version} (expected {BATCH_DISPATCH_SCHEMA_VERSION})"
                )
            }
            Self::InvalidRequestId => write!(f, "request_id must not be empty or whitespace-only"),
            Self::InvalidMaxOps => write!(f, "max_ops must be greater than zero"),
            Self::EmptyOps => write!(f, "ops must not be empty"),
            Self::TooManyOps { count, max } => {
                write!(f, "batch has {count} ops, exceeding maximum {max}")
            }
            Self::InvalidOpName { index } => {
                write!(f, "op[{index}].op must not be empty or whitespace-only")
            }
            Self::InvalidOpId { index } => {
                write!(f, "op[{index}].id must not be empty or whitespace-only")
            }
            Self::DuplicateOpId { index, id } => {
                write!(f, "op[{index}].id duplicates an earlier op id: {id}")
            }
            Self::InvalidOpArgs { index, actual_kind } => {
                write!(
                    f,
                    "op[{index}].args must be a JSON object, got {actual_kind}"
                )
            }
            Self::ResultIndexMismatch { expected, actual } => {
                write!(
                    f,
                    "result index mismatch: expected {expected}, got {actual}"
                )
            }
            Self::InconsistentStepResult { index } => {
                write!(
                    f,
                    "result[{index}] violates step field or failure-mode invariants"
                )
            }
            Self::SummaryMismatch => write!(f, "batch summary counts do not match results"),
            Self::AggregateStatusMismatch { expected, actual } => {
                write!(
                    f,
                    "batch aggregate status mismatch: expected {expected:?}, got {actual:?}"
                )
            }
        }
    }
}

impl std::error::Error for BatchValidationError {}

/// Compute the honest aggregate [`BatchStatus`] for a slice of step results.
///
/// Guarantees:
/// - Returns [`BatchStatus::Succeeded`] only when `results` is non-empty and
///   every step is a consistent success (`ok == true`, `status == Succeeded`,
///   and `error.is_none()`).
/// - Returns [`BatchStatus::PartialFailure`] when at least one step succeeded
///   and at least one other step failed, carried an error, or was not executed.
/// - Returns [`BatchStatus::Failed`] when zero steps succeeded or `results` is empty.
pub fn aggregate_batch_status(results: &[BatchOpResult]) -> BatchStatus {
    summarize_results(results).0
}

/// Compute both the honest aggregate [`BatchStatus`] and [`BatchSummary`] counts.
pub fn summarize_results(results: &[BatchOpResult]) -> (BatchStatus, BatchSummary) {
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut not_executed = 0usize;

    for step in results {
        if step.is_honest_success() {
            succeeded += 1;
        } else if step.status == BatchOpStatus::NotExecuted && !step.ok && step.error.is_none() {
            not_executed += 1;
        } else {
            // Any failed step or contradictory payload counts as a failure so
            // partial/malformed results can never be reported as succeeded.
            failed += 1;
        }
    }

    let total = results.len();
    let status = if total > 0 && succeeded == total {
        BatchStatus::Succeeded
    } else if succeeded > 0 {
        BatchStatus::PartialFailure
    } else {
        BatchStatus::Failed
    };

    (
        status,
        BatchSummary {
            total,
            succeeded,
            failed,
            not_executed,
        },
    )
}

/// Validate and execute a batch request with [`DEFAULT_MAX_BATCH_OPS`].
///
/// In [`BatchFailureMode::StopOnError`] mode, execution stops at the first
/// failed operation and all remaining operations are recorded with
/// [`BatchOpStatus::NotExecuted`] without invoking `runner`.
/// In [`BatchFailureMode::Continue`] mode, `runner` is invoked for every
/// operation in order.
pub fn execute_batch<F>(
    request: &BatchDispatchRequest,
    runner: F,
) -> Result<BatchDispatchResponse, BatchValidationError>
where
    F: FnMut(usize, &BatchOp) -> StepOutcome,
{
    execute_batch_with_max_ops(request, DEFAULT_MAX_BATCH_OPS, runner)
}

/// Validate and execute a batch request with an explicit maximum operation count.
pub fn execute_batch_with_max_ops<F>(
    request: &BatchDispatchRequest,
    max_ops: usize,
    mut runner: F,
) -> Result<BatchDispatchResponse, BatchValidationError>
where
    F: FnMut(usize, &BatchOp) -> StepOutcome,
{
    request.validate_with_max_ops(max_ops)?;

    let mut results = Vec::with_capacity(request.ops.len());
    let mut halted = false;

    for (index, op) in request.ops.iter().enumerate() {
        if halted {
            results.push(BatchOpResult::not_executed(
                index,
                op.id.clone(),
                op.op.clone(),
                None,
            ));
            continue;
        }

        let outcome = runner(index, op);
        let step_result = match outcome {
            StepOutcome::Ok { output } => {
                BatchOpResult::succeeded(index, op.id.clone(), op.op.clone(), output)
            }
            StepOutcome::Err {
                code,
                message,
                rollback_hint,
            } => {
                if request.mode == BatchFailureMode::StopOnError {
                    halted = true;
                }
                BatchOpResult::failed(
                    index,
                    op.id.clone(),
                    op.op.clone(),
                    code,
                    message,
                    rollback_hint,
                )
            }
        };
        results.push(step_result);
    }

    Ok(BatchDispatchResponse::from_results(
        request.request_id.clone(),
        request.mode,
        results,
    ))
}

fn default_schema_version() -> u32 {
    BATCH_DISPATCH_SCHEMA_VERSION
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_ops() -> Vec<BatchOp> {
        vec![
            BatchOp::new("maya.create_sphere", Some(json!({"radius": 2.0}))).with_id("op-1"),
            BatchOp::new("blender.assign_material", Some(json!({"name": "mat"}))).with_id("op-2"),
            BatchOp::new("houdini.export_usd", Some(json!({"path": "out.usd"}))).with_id("op-3"),
        ]
    }

    #[test]
    fn all_steps_succeed_returns_succeeded() {
        for mode in [BatchFailureMode::StopOnError, BatchFailureMode::Continue] {
            let req = BatchDispatchRequest::new(mode, sample_ops()).with_request_id("req-all-ok");
            let resp = execute_batch(&req, |idx, op| {
                StepOutcome::ok(Some(json!({"index": idx, "op": op.op})))
            })
            .unwrap();

            assert_eq!(resp.status, BatchStatus::Succeeded);
            assert!(resp.ok);
            assert_eq!(resp.request_id.as_deref(), Some("req-all-ok"));
            assert_eq!(
                resp.summary,
                BatchSummary {
                    total: 3,
                    succeeded: 3,
                    failed: 0,
                    not_executed: 0,
                }
            );
            assert!(resp.verify_integrity().is_ok());
        }
    }

    #[test]
    fn stop_on_error_halts_and_marks_remaining_not_executed() {
        let req = BatchDispatchRequest::new(BatchFailureMode::StopOnError, sample_ops())
            .with_request_id("req-stop");
        let mut called = Vec::new();
        let resp = execute_batch(&req, |idx, op| {
            called.push(idx);
            if idx == 1 {
                StepOutcome::err("EXECUTION_FAILED", "material missing")
                    .with_rollback_hint("undo step op-1 or delete created sphere")
            } else {
                StepOutcome::ok(Some(json!({"op": op.op})))
            }
        })
        .unwrap();

        assert_eq!(called, vec![0, 1]);
        assert_eq!(resp.status, BatchStatus::PartialFailure);
        assert!(!resp.ok);
        assert_eq!(
            resp.summary,
            BatchSummary {
                total: 3,
                succeeded: 1,
                failed: 1,
                not_executed: 1,
            }
        );
        assert_eq!(resp.results[0].status, BatchOpStatus::Succeeded);
        assert!(resp.results[0].ok);
        assert_eq!(resp.results[1].status, BatchOpStatus::Failed);
        assert!(!resp.results[1].ok);
        assert_eq!(
            resp.results[1].error.as_ref().map(|e| e.code.as_str()),
            Some("EXECUTION_FAILED")
        );
        assert_eq!(
            resp.results[1].rollback_hint.as_deref(),
            Some("undo step op-1 or delete created sphere")
        );
        assert_eq!(resp.results[2].status, BatchOpStatus::NotExecuted);
        assert!(!resp.results[2].ok);
        assert!(resp.results[2].error.is_none());
        assert!(resp.verify_integrity().is_ok());
    }

    #[test]
    fn stop_on_error_first_step_failure_returns_failed() {
        let req = BatchDispatchRequest::new(BatchFailureMode::StopOnError, sample_ops());
        let mut called = Vec::new();
        let resp = execute_batch(&req, |idx, _op| {
            called.push(idx);
            StepOutcome::err("NO_ACTIVE_DOCUMENT", "no open document")
        })
        .unwrap();

        assert_eq!(called, vec![0]);
        assert_eq!(resp.status, BatchStatus::Failed);
        assert!(!resp.ok);
        assert_eq!(
            resp.summary,
            BatchSummary {
                total: 3,
                succeeded: 0,
                failed: 1,
                not_executed: 2,
            }
        );
        assert!(resp.verify_integrity().is_ok());
    }

    #[test]
    fn continue_mode_runs_all_steps_and_returns_partial_failure() {
        let req = BatchDispatchRequest::new(BatchFailureMode::Continue, sample_ops())
            .with_request_id("req-cont");
        let mut called = Vec::new();
        let resp = execute_batch(&req, |idx, op| {
            called.push(idx);
            if idx == 1 {
                StepOutcome::err("DCC_CMD_FAILED", "shader compile error")
                    .with_rollback_hint("revert material assignment")
            } else {
                StepOutcome::ok(Some(json!({"op": op.op})))
            }
        })
        .unwrap();

        assert_eq!(called, vec![0, 1, 2]);
        assert_eq!(resp.status, BatchStatus::PartialFailure);
        assert!(!resp.ok);
        assert_eq!(
            resp.summary,
            BatchSummary {
                total: 3,
                succeeded: 2,
                failed: 1,
                not_executed: 0,
            }
        );
        assert_eq!(resp.results[0].status, BatchOpStatus::Succeeded);
        assert_eq!(resp.results[1].status, BatchOpStatus::Failed);
        assert_eq!(resp.results[2].status, BatchOpStatus::Succeeded);
        assert!(resp.verify_integrity().is_ok());
    }

    #[test]
    fn continue_mode_all_failed_returns_failed() {
        let req = BatchDispatchRequest::new(BatchFailureMode::Continue, sample_ops());
        let resp = execute_batch(&req, |_, _| StepOutcome::err("TIMEOUT", "host busy")).unwrap();

        assert_eq!(resp.status, BatchStatus::Failed);
        assert!(!resp.ok);
        assert_eq!(resp.summary.failed, 3);
        assert_eq!(resp.summary.succeeded, 0);
        assert_eq!(resp.summary.not_executed, 0);
    }

    #[test]
    fn validation_rejects_empty_and_invalid_ops() {
        let empty = BatchDispatchRequest::new(BatchFailureMode::StopOnError, vec![]);
        assert_eq!(empty.validate(), Err(BatchValidationError::EmptyOps));

        let blank_op = BatchDispatchRequest::new(
            BatchFailureMode::StopOnError,
            vec![BatchOp::new("   ", None)],
        );
        assert_eq!(
            blank_op.validate(),
            Err(BatchValidationError::InvalidOpName { index: 0 })
        );

        let blank_id = BatchDispatchRequest::new(
            BatchFailureMode::StopOnError,
            vec![BatchOp::new("photoshop.flatten", None).with_id("  ")],
        );
        assert_eq!(
            blank_id.validate(),
            Err(BatchValidationError::InvalidOpId { index: 0 })
        );

        let dup_id = BatchDispatchRequest::new(
            BatchFailureMode::Continue,
            vec![
                BatchOp::new("photoshop.layer_add", None).with_id("dup"),
                BatchOp::new("photoshop.layer_rename", None).with_id("dup"),
            ],
        );
        assert_eq!(
            dup_id.validate(),
            Err(BatchValidationError::DuplicateOpId {
                index: 1,
                id: "dup".to_string()
            })
        );

        let non_object_args = BatchDispatchRequest::new(
            BatchFailureMode::StopOnError,
            vec![BatchOp::new("custom.run", Some(json!(["bad"])))],
        );
        assert_eq!(
            non_object_args.validate(),
            Err(BatchValidationError::InvalidOpArgs {
                index: 0,
                actual_kind: "array"
            })
        );

        let blank_req_id = BatchDispatchRequest::new(BatchFailureMode::StopOnError, sample_ops())
            .with_request_id("  ");
        assert_eq!(
            blank_req_id.validate(),
            Err(BatchValidationError::InvalidRequestId)
        );

        let mut bad_version =
            BatchDispatchRequest::new(BatchFailureMode::StopOnError, sample_ops());
        bad_version.schema_version = 99;
        assert_eq!(
            bad_version.validate(),
            Err(BatchValidationError::UnsupportedSchemaVersion { version: 99 })
        );

        let too_many_ops: Vec<BatchOp> = (0..=DEFAULT_MAX_BATCH_OPS)
            .map(|i| BatchOp::new(format!("custom.op_{i}"), None))
            .collect();
        let req_too_many = BatchDispatchRequest::new(BatchFailureMode::Continue, too_many_ops);
        assert_eq!(
            req_too_many.validate(),
            Err(BatchValidationError::TooManyOps {
                count: DEFAULT_MAX_BATCH_OPS + 1,
                max: DEFAULT_MAX_BATCH_OPS
            })
        );
    }

    #[test]
    fn aggregate_never_reports_succeeded_for_empty_skipped_or_inconsistent_results() {
        assert_eq!(aggregate_batch_status(&[]), BatchStatus::Failed);

        let skipped_only = vec![BatchOpResult::not_executed(0, None, "maya.a", None)];
        assert_eq!(aggregate_batch_status(&skipped_only), BatchStatus::Failed);

        let succeeded_plus_skipped = vec![
            BatchOpResult::succeeded(0, None, "maya.a", None),
            BatchOpResult::not_executed(1, None, "maya.b", None),
        ];
        assert_eq!(
            aggregate_batch_status(&succeeded_plus_skipped),
            BatchStatus::PartialFailure
        );

        let contradictory = vec![BatchOpResult {
            index: 0,
            id: None,
            op: "blender.b".to_string(),
            ok: true,
            status: BatchOpStatus::Succeeded,
            output: None,
            error: Some(BatchOpError {
                code: "ERR".to_string(),
                message: "hidden failure".to_string(),
            }),
            rollback_hint: None,
        }];
        assert_eq!(aggregate_batch_status(&contradictory), BatchStatus::Failed);
    }

    #[test]
    fn verify_integrity_detects_forged_success_and_index_mismatch() {
        let mut resp = BatchDispatchResponse::from_results(
            Some("req-1".to_string()),
            BatchFailureMode::Continue,
            vec![
                BatchOpResult::succeeded(0, None, "maya.create", None),
                BatchOpResult::failed(1, None, "blender.render", "FAIL", "boom", None),
            ],
        );
        assert!(resp.verify_integrity().is_ok());

        resp.status = BatchStatus::Succeeded;
        resp.ok = true;
        assert_eq!(
            resp.verify_integrity(),
            Err(BatchValidationError::AggregateStatusMismatch {
                expected: BatchStatus::PartialFailure,
                actual: BatchStatus::Succeeded,
            })
        );

        resp.status = BatchStatus::PartialFailure;
        resp.ok = false;
        resp.results[1].index = 3;
        assert_eq!(
            resp.verify_integrity(),
            Err(BatchValidationError::ResultIndexMismatch {
                expected: 1,
                actual: 3
            })
        );
    }

    #[test]
    fn verify_integrity_rejects_execution_after_stop_on_error_failure() {
        let failed_then_succeeded = BatchDispatchResponse::from_results(
            Some("req-stop-seq-1".to_string()),
            BatchFailureMode::StopOnError,
            vec![
                BatchOpResult::failed(0, None, "maya.create", "FAIL", "boom", None),
                BatchOpResult::succeeded(1, None, "blender.render", None),
            ],
        );
        assert_eq!(
            failed_then_succeeded.verify_integrity(),
            Err(BatchValidationError::InconsistentStepResult { index: 1 })
        );

        let failed_then_failed = BatchDispatchResponse::from_results(
            Some("req-stop-seq-2".to_string()),
            BatchFailureMode::StopOnError,
            vec![
                BatchOpResult::failed(0, None, "maya.create", "FAIL", "first", None),
                BatchOpResult::failed(1, None, "houdini.cook", "FAIL", "second", None),
            ],
        );
        assert_eq!(
            failed_then_failed.verify_integrity(),
            Err(BatchValidationError::InconsistentStepResult { index: 1 })
        );

        let continue_allows_after_failure = BatchDispatchResponse::from_results(
            Some("req-cont-seq".to_string()),
            BatchFailureMode::Continue,
            vec![
                BatchOpResult::failed(0, None, "maya.create", "FAIL", "boom", None),
                BatchOpResult::succeeded(1, None, "blender.render", None),
            ],
        );
        assert!(continue_allows_after_failure.verify_integrity().is_ok());

        let deserialized: BatchDispatchResponse = serde_json::from_value(json!({
            "schema_version": 1,
            "mode": "stop_on_error",
            "status": "partial_failure",
            "ok": false,
            "summary": { "total": 2, "succeeded": 1, "failed": 1, "not_executed": 0 },
            "results": [
                {
                    "index": 0,
                    "op": "maya.create",
                    "ok": false,
                    "status": "failed",
                    "error": { "code": "FAIL", "message": "boom" }
                },
                {
                    "index": 1,
                    "op": "blender.render",
                    "ok": true,
                    "status": "succeeded"
                }
            ]
        }))
        .unwrap();
        assert_eq!(
            deserialized.verify_integrity(),
            Err(BatchValidationError::InconsistentStepResult { index: 1 })
        );
    }

    #[test]
    fn verify_integrity_rejects_output_on_failed_or_not_executed_steps() {
        let failed_with_output: BatchDispatchResponse = serde_json::from_value(json!({
            "schema_version": 1,
            "mode": "continue",
            "status": "failed",
            "ok": false,
            "summary": { "total": 1, "succeeded": 0, "failed": 1, "not_executed": 0 },
            "results": [
                {
                    "index": 0,
                    "op": "houdini.cook",
                    "ok": false,
                    "status": "failed",
                    "output": { "partial": true },
                    "error": { "code": "COOK_FAILED", "message": "boom" }
                }
            ]
        }))
        .unwrap();
        assert_eq!(
            failed_with_output.verify_integrity(),
            Err(BatchValidationError::InconsistentStepResult { index: 0 })
        );

        let not_executed_with_output: BatchDispatchResponse = serde_json::from_value(json!({
            "schema_version": 1,
            "mode": "stop_on_error",
            "status": "failed",
            "ok": false,
            "summary": { "total": 2, "succeeded": 0, "failed": 1, "not_executed": 1 },
            "results": [
                {
                    "index": 0,
                    "op": "maya.create",
                    "ok": false,
                    "status": "failed",
                    "error": { "code": "FAIL", "message": "boom" }
                },
                {
                    "index": 1,
                    "op": "blender.render",
                    "ok": false,
                    "status": "not_executed",
                    "output": { "unexpected": 1 }
                }
            ]
        }))
        .unwrap();
        assert_eq!(
            not_executed_with_output.verify_integrity(),
            Err(BatchValidationError::InconsistentStepResult { index: 1 })
        );
    }

    #[test]
    fn json_roundtrip_and_defaults() {
        let decoded_req: BatchDispatchRequest = serde_json::from_value(json!({
            "ops": [
                {"op": "maya.get_selection"}
            ]
        }))
        .unwrap();
        assert_eq!(decoded_req.schema_version, BATCH_DISPATCH_SCHEMA_VERSION);
        assert_eq!(decoded_req.mode, BatchFailureMode::StopOnError);
        assert!(decoded_req.request_id.is_none());
        assert!(decoded_req.validate().is_ok());

        let minimal_json = serde_json::to_string(&decoded_req).unwrap();
        assert!(!minimal_json.contains("request_id"));
        assert!(!minimal_json.contains("\"args\""));

        let req = BatchDispatchRequest::new(BatchFailureMode::Continue, sample_ops())
            .with_request_id("req-json");
        let req_json = serde_json::to_string(&req).unwrap();
        let req_back: BatchDispatchRequest = serde_json::from_str(&req_json).unwrap();
        assert_eq!(req_back, req);

        let resp = execute_batch(&req, |idx, _| {
            if idx == 2 {
                StepOutcome::err("EXPORT_FAILED", "disk full")
                    .with_rollback_hint("remove partial usd file")
            } else {
                StepOutcome::ok(Some(json!({"step": idx})))
            }
        })
        .unwrap();
        let resp_json = serde_json::to_string(&resp).unwrap();
        assert!(resp_json.contains("\"status\":\"partial_failure\""));
        assert!(resp_json.contains("\"rollback_hint\":\"remove partial usd file\""));
        let resp_back: BatchDispatchResponse = serde_json::from_str(&resp_json).unwrap();
        assert_eq!(resp_back, resp);
        assert!(resp_back.verify_integrity().is_ok());
    }
}
