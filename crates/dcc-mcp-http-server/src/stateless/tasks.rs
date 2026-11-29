//! MCP Tasks transport backed by the existing DCC job lifecycle.

use dcc_mcp_job::job::{Job, JobStatus};
use dcc_mcp_jsonrpc::{JsonRpcRequest, JsonRpcResponse, error_codes};
use rmcp::model::{
    CancelTaskParams, DetailedTask, GetTaskParams, GetTaskResult, Task, TaskAckResult, TaskPayload,
    TaskStatus, UpdateTaskParams,
};
use serde_json::{Map, Value, json};

use crate::server_state::ServerState;

pub(super) fn negotiated(meta: &super::meta::RequestMeta) -> bool {
    meta.client_capabilities
        .get("extensions")
        .and_then(|extensions| extensions.get(rmcp::model::TASKS_EXTENSION_ID))
        .is_some_and(Value::is_object)
}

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
        JobStatus::Completed => match job.result.as_ref().and_then(Value::as_object) {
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

pub(super) fn handle_request(
    state: &ServerState,
    req: &JsonRpcRequest,
    id: Value,
    negotiated: bool,
) -> Value {
    if !negotiated {
        return serde_json::to_value(JsonRpcResponse::missing_required_client_capability(
            Some(id),
            json!({"extensions": {rmcp::model::TASKS_EXTENSION_ID: {}}}),
        ))
        .expect("missing task capability error is serializable");
    }

    let params = req.params.clone().unwrap_or(Value::Null);
    let task_id = match req.method.as_str() {
        "tasks/get" => serde_json::from_value::<GetTaskParams>(params).map(|args| args.task_id),
        "tasks/cancel" => {
            serde_json::from_value::<CancelTaskParams>(params).map(|args| args.task_id)
        }
        "tasks/update" => {
            serde_json::from_value::<UpdateTaskParams>(params).map(|args| args.task_id)
        }
        _ => unreachable!("only Tasks methods are routed to this handler"),
    };
    let Ok(task_id) = task_id else {
        return invalid_params(id, "Invalid task parameters");
    };
    let Some(job) = state.jobs.get_mcp_task(&task_id) else {
        return invalid_params(id, "Task not found");
    };

    let result = match req.method.as_str() {
        "tasks/get" => {
            serde_json::to_value(GetTaskResult::new(task_snapshot(task_id, &job.read())))
        }
        "tasks/cancel" => {
            let job_id = job.read().id.clone();
            state.jobs.cancel(&job_id);
            serde_json::to_value(TaskAckResult::new())
        }
        // DCC jobs have no outstanding protocol input requests. The
        // extension ignores responses for unknown or already-satisfied IDs.
        _ => serde_json::to_value(TaskAckResult::new()),
    }
    .expect("task responses are serializable");

    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn invalid_params(id: Value, message: &str) -> Value {
    serde_json::to_value(JsonRpcResponse::invalid_params(Some(id), message))
        .expect("invalid params error is serializable")
}
