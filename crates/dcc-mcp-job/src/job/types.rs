//! Data structures for [`crate::job`] — the in-process job tracker.
//!
//! Carries `JobStatus`, `JobProgress`, `Job`, and the `JobEvent` /
//! `JobSubscriber` transport types used by the notification layer.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Transparent `serde` adapter for `Option<Arc<serde_json::Value>>` so
/// `Job::clone` and `PersistedJob::from_job` share payloads by refcount without
/// enabling the workspace-wide `serde/rc` feature.
pub(crate) mod serde_opt_arc_value {
    use std::sync::Arc;

    use serde::{Serialize, Serializer};
    use serde_json::Value;

    pub fn serialize<S>(value: &Option<Arc<Value>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(arc) => arc.as_ref().serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// Event emitted whenever a job transitions between [`JobStatus`] values.
///
/// Subscribers receive a snapshot of the job **after** the transition.
/// The transport layer ([`crate::notifications::JobNotifier`]) converts
/// these events into MCP `notifications/progress` and the
/// `notifications/$/dcc.jobUpdated` vendor-extension channel (#326).
#[derive(Debug, Clone)]
pub struct JobEvent {
    /// Job id.
    pub id: String,
    /// Fully-qualified tool name (e.g. `scene.get_info`).
    pub tool_name: String,
    /// New status after the transition.
    pub status: JobStatus,
    /// Last-known progress (may be `None` for `Pending`).
    pub progress: Option<JobProgress>,
    /// Error message attached when `status == Failed`.
    pub error: Option<String>,
    /// Wall-clock time of the transition.
    pub updated_at: DateTime<Utc>,
    /// Wall-clock time when the job was created.
    pub created_at: DateTime<Utc>,
    /// Wall-clock time when execution began.
    pub started_at: Option<DateTime<Utc>>,
    /// Wall-clock time when the job entered a terminal state.
    pub completed_at: Option<DateTime<Utc>>,
}

/// Boxed subscriber callback. See [`crate::job::JobManager::subscribe`].
pub type JobSubscriber = Arc<dyn Fn(JobEvent) + Send + Sync + 'static>;

/// Lifecycle state of a tracked [`Job`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    /// Created but not yet picked up for execution.
    Pending,
    /// Currently executing.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
    /// Cancelled by a client or supervisor.
    Cancelled,
    /// Reserved for crash / restart recovery (issue #328).
    Interrupted,
}

impl JobStatus {
    /// Returns `true` if the job is in a terminal state.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStatus::Completed
                | JobStatus::Failed
                | JobStatus::Cancelled
                | JobStatus::Interrupted
        )
    }
}

/// Coarse progress indicator emitted by the tool handler.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobProgress {
    pub current: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Where a job's outputs land, captured when the job is launched.
///
/// `complete()` is the only transition that carries a result, so a `Running`
/// job has no result to read `output_dir` from. Recording the declared output
/// target at launch lets progress reconcile against disk while the job is
/// still running, which is the shape #2262 actually describes (frames already
/// on disk, counter still reporting zero).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOutputTarget {
    /// Directory the job writes its outputs into.
    pub dir: String,
    /// Extensions that count as outputs. Empty means "every file".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
}

/// A tracked async tool invocation.
#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub tool_name: String,
    pub status: JobStatus,
    /// Parent job id (issue #318 — workflow nesting / cascading cancel).
    ///
    /// When set, this job is a child of another tracked job. The child's
    /// `cancel_token` is derived via [`CancellationToken::child_token`] from
    /// the parent's, so cancelling the parent cancels every descendant
    /// within one cooperative checkpoint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<JobProgress>,
    /// Where this job writes its outputs, captured from the launch arguments.
    ///
    /// Deliberately process-local: it is only consulted while the job runs,
    /// and recovery rewrites every in-flight row to `Interrupted`, so a
    /// rehydrated job never needs it. Terminal jobs keep carrying their
    /// output directory in [`Self::result`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<JobOutputTarget>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serde_opt_arc_value::serialize"
    )]
    pub result: Option<Arc<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    /// Cooperative cancellation signal for the running tool.
    ///
    /// Not serialised — clients observe cancellation through `status`.
    /// For child jobs this is a child token of the parent's, so parent
    /// cancellation propagates automatically.
    #[serde(skip)]
    pub cancel_token: CancellationToken,
}

impl Job {
    pub(crate) fn new(
        tool_name: String,
        parent_job_id: Option<String>,
        cancel_token: CancellationToken,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            tool_name,
            status: JobStatus::Pending,
            parent_job_id,
            progress: None,
            output: None,
            result: None,
            error: None,
            created_at: now,
            started_at: None,
            completed_at: None,
            updated_at: now,
            cancel_token,
        }
    }

    /// Wall-clock duration in milliseconds.
    ///
    /// `None` until the job starts; once running it is the elapsed time so
    /// far, and for a terminal job it is the frozen
    /// `completed_at - started_at`. Clamped at `0` so a clock adjustment
    /// between the two timestamps cannot produce a negative duration.
    ///
    /// This is derived — there is no `duration_ms` field to drift out of
    /// sync with the timestamps it comes from.
    #[must_use]
    pub fn duration_ms(&self) -> Option<i64> {
        let started = self.started_at?;
        let end = self.completed_at.unwrap_or(self.updated_at);
        let ms = (end - started).num_milliseconds();
        Some(ms.max(0))
    }

    /// Build a lightweight [`JobEvent`] snapshot without cloning `result` or `output`.
    #[must_use]
    pub fn to_event(&self) -> JobEvent {
        JobEvent {
            id: self.id.clone(),
            tool_name: self.tool_name.clone(),
            status: self.status,
            progress: self.progress.clone(),
            error: self.error.clone(),
            updated_at: self.updated_at,
            created_at: self.created_at,
            started_at: self.started_at,
            completed_at: self.completed_at,
        }
    }

    /// JSON status snapshot used by `jobs_get_status` (#319) and the async
    /// dispatch envelope returned by `tools/call` (#318).
    pub fn to_status_json(&self) -> serde_json::Value {
        serde_json::json!({
            "job_id": self.id,
            "tool_name": self.tool_name,
            "status": self.status,
            "parent_job_id": self.parent_job_id,
            "progress": self.progress,
            "result": self.result.as_deref(),
            "error": self.error,
            "created_at": self.created_at,
            "started_at": self.started_at,
            "completed_at": self.completed_at,
            "duration_ms": self.duration_ms(),
            "updated_at": self.updated_at,
        })
    }
}
