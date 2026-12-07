//! MCP Tasks transport backed by the existing DCC job lifecycle.

use dcc_mcp_job::job::{Job, JobStatus};
use dcc_mcp_jsonrpc::error_codes;
use rmcp::model::{DetailedTask, GetTaskResult, Task, TaskPayload, TaskStatus};
use serde_json::{Map, Value, json};

use crate::server_state::ServerState;

pub(crate) fn project_task(task_id: String, job: &Job, status: TaskStatus) -> Task {
    let task = Task::new(
        task_id,
        status,
        job.created_at.to_rfc3339(),
        job.updated_at.to_rfc3339(),
    )
    .with_poll_interval_ms(250);
    match job
        .progress
        .as_ref()
        .and_then(|progress| progress.message.as_ref())
    {
        Some(message) => task.with_status_message(message),
        None => task,
    }
}

fn task_snapshot(task_id: String, job: &Job) -> DetailedTask {
    let payload = match job.status {
        JobStatus::Pending | JobStatus::Running => TaskPayload::Working,
        JobStatus::Cancelled => TaskPayload::Cancelled,
        JobStatus::Completed => match job.result.as_deref().and_then(Value::as_object) {
            Some(result) => TaskPayload::Completed {
                result: result.clone(),
            },
            None => task_failure("Task result is unavailable"),
        },
        JobStatus::Interrupted => task_failure("Server restarted while the task was running"),
        JobStatus::Failed => task_failure("Could not produce the task result"),
    };

    DetailedTask::new(project_task(task_id, job, payload.status()), payload)
}

fn task_failure(message: &str) -> TaskPayload {
    let mut error = Map::new();
    error.insert("code".into(), json!(error_codes::INTERNAL_ERROR));
    error.insert("message".into(), json!(message));
    TaskPayload::Failed { error }
}

pub(crate) fn get(state: &ServerState, task_id: String) -> Result<GetTaskResult, rmcp::ErrorData> {
    let job = state
        .jobs
        .get_mcp_task(&task_id)
        .ok_or_else(task_not_found)?;
    Ok(GetTaskResult::new(task_snapshot(task_id, &job.read())))
}

pub(crate) fn cancel(state: &ServerState, task_id: &str) -> Result<(), rmcp::ErrorData> {
    let job = state
        .jobs
        .get_mcp_task(task_id)
        .ok_or_else(task_not_found)?;
    let job_id = job.read().id.clone();
    state.jobs.cancel(&job_id);
    Ok(())
}

pub(crate) fn update(state: &ServerState, task_id: &str) -> Result<(), rmcp::ErrorData> {
    // The DCC executor does not currently emit outstanding MCP input requests.
    state
        .jobs
        .get_mcp_task(task_id)
        .map(|_| ())
        .ok_or_else(task_not_found)
}

fn task_not_found() -> rmcp::ErrorData {
    rmcp::ErrorData::invalid_params("Task not found", None)
}
