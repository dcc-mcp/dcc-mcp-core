//! Async `tools/call` job dispatch for rmcp (issue #318).

use std::sync::Arc;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use dcc_mcp_actions::registry::ToolMeta;
use dcc_mcp_actions::{DispatchJobContext, with_dispatch_job_context};
use dcc_mcp_jsonrpc::{CallToolMeta, CallToolResult, ToolContent};
use dcc_mcp_models::{ThreadAffinity, is_valid_progress_token};

use crate::job_aware_invoker::attach_job_id_to_meta;
use crate::server_state::ServerState;

use crate::rmcp_tool_call_dispatch::{
    format_timeout_error, resolve_dispatch_timeout, use_main_thread_route, wait_timeout,
};

/// Where a launch's arguments say its outputs will land, if they say at all.
///
/// Reads the same spellings [`dcc_mcp_job::poller::output_counter_from_result`]
/// accepts on a result envelope, so a caller that declares `output_dir` when it
/// starts a job gets disk-backed counters from the first poll instead of only
/// after the job completes (issue #2262).
fn output_target_from_arguments(call_params: &Value) -> Option<dcc_mcp_job::job::JobOutputTarget> {
    dcc_mcp_job::poller::output_counter_from_result(call_params).map(Into::into)
}

pub(super) struct AsyncDispatchConfig {
    pub parent_job_id: Option<String>,
    pub progress_token: Option<Value>,
    pub thread_affinity: ThreadAffinity,
    pub enforce_thread_affinity: bool,
    pub timeout_hint_secs: Option<u32>,
}

struct AsyncExecutionRequest {
    job_id: String,
    cancel_token: CancellationToken,
    resolved_name: String,
    call_params: Value,
    call_meta: Option<Value>,
    thread_affinity: ThreadAffinity,
    enforce_thread_affinity: bool,
    timeout_hint_secs: Option<u32>,
    #[cfg(feature = "mcp-2026-07-28")]
    task_action: Option<ToolMeta>,
}

fn dispatch_job_context(job_id: &str, cancel_token: &CancellationToken) -> DispatchJobContext {
    let cancel_token = cancel_token.clone();
    DispatchJobContext::new(job_id.to_string(), move || cancel_token.is_cancelled())
}

pub(super) fn async_dispatch_config(
    call_meta: Option<&CallToolMeta>,
    action_meta: &ToolMeta,
) -> Option<AsyncDispatchConfig> {
    let meta_dcc = call_meta.and_then(|m| m.dcc.as_ref());
    let async_opt_in = meta_dcc.is_some_and(|dcc| dcc.r#async);
    let progress_token = call_meta
        .and_then(|m| m.progress_token.as_ref())
        .filter(|token| is_valid_progress_token(token))
        .cloned();

    if !action_meta
        .execution
        .should_dispatch_async(async_opt_in, progress_token.as_ref())
    {
        return None;
    }

    Some(AsyncDispatchConfig {
        parent_job_id: meta_dcc.and_then(|dcc| dcc.parent_job_id.clone()),
        progress_token,
        thread_affinity: action_meta.thread_affinity,
        enforce_thread_affinity: action_meta.enforce_thread_affinity,
        timeout_hint_secs: action_meta.timeout_hint_secs,
    })
}

fn build_pending_envelope(job_id: &str, parent_job_id: Option<String>) -> CallToolResult {
    let structured = json!({
        "job_id": job_id,
        "core_job_id": job_id,
        "job_id_owner": "core",
        "status": "pending",
        "parent_job_id": parent_job_id,
        "core_poll": {
            "owner": "core",
            "tool": "jobs_get_status",
            "arguments": {"job_id": job_id, "include_result": true},
        },
    });
    let mut meta = serde_json::Map::new();
    meta.insert("status".to_string(), json!("pending"));
    let mut dcc_meta = serde_json::Map::new();
    dcc_meta.insert("jobId".to_string(), json!(job_id));
    dcc_meta.insert("coreJobId".to_string(), json!(job_id));
    dcc_meta.insert("jobOwner".to_string(), json!("core"));
    dcc_meta.insert("pollTool".to_string(), json!("jobs_get_status"));
    dcc_meta.insert(
        "parentJobId".to_string(),
        parent_job_id
            .as_ref()
            .map(|parent| json!(parent))
            .unwrap_or(Value::Null),
    );
    meta.insert("dcc".to_string(), Value::Object(dcc_meta));

    let structured_with_meta = {
        let mut payload = structured.as_object().cloned().unwrap_or_default();
        payload.insert("_meta".to_string(), Value::Object(meta));
        Value::Object(payload)
    };

    CallToolResult {
        content: vec![ToolContent::Text {
            text: format!(
                "Core job {job_id} queued; poll jobs_get_status with core_job_id={job_id}"
            ),
        }],
        structured_content: Some(structured_with_meta),
        is_error: false,
        meta: None,
    }
}

async fn run_async_execution_lane(
    state: &ServerState,
    request: AsyncExecutionRequest,
) -> Result<Value, String> {
    let AsyncExecutionRequest {
        job_id,
        cancel_token,
        resolved_name,
        call_params,
        call_meta,
        thread_affinity,
        enforce_thread_affinity,
        timeout_hint_secs,
        ..
    } = request;
    let timeout = resolve_dispatch_timeout(timeout_hint_secs, state.request_timeout_ms);
    let call_meta = attach_job_id_to_meta(call_meta, &job_id);
    let dispatcher = state.dispatcher.as_ref().clone();
    let use_main_thread = use_main_thread_route(thread_affinity, state.executor.is_some());
    // Derive a per-dispatch child token: a timeout cancels *this execution*
    // (so the handler stops and the deferred submission is skipped) without
    // cancelling the parent job token, which is owned by the client and would
    // otherwise turn the timeout into a CANCELLED acknowledgement.
    let dispatch_token = cancel_token.child_token();
    let standalone_main = state.features.standalone_main_thread_execution
        && matches!(thread_affinity, ThreadAffinity::Main);

    if matches!(thread_affinity, ThreadAffinity::Main)
        && state.executor.is_none()
        && !standalone_main
    {
        if enforce_thread_affinity {
            return Err(
                "THREAD_AFFINITY_UNAVAILABLE: tool declares thread_affinity=main, \
                 but no DeferredExecutor is wired"
                    .to_string(),
            );
        }
        tracing::warn!(
            tool = %resolved_name,
            "tool declares thread_affinity=main but no DeferredExecutor is wired; \
             falling back to Tokio worker — scene API calls will be unsafe"
        );
    }

    if let Some(executor) = state.executor.as_ref().filter(|_| use_main_thread) {
        let dispatch_name = resolved_name.clone();
        let dispatch_params = call_params.clone();
        let dispatch = dispatcher.clone();
        let job_context = dispatch_job_context(&job_id, &dispatch_token);
        let response = executor.submit_deferred_typed(
            &resolved_name,
            dispatch_token.clone(),
            Box::new(move || {
                with_dispatch_job_context(job_context, || {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatch.dispatch(&dispatch_name, dispatch_params, call_meta)
                    })
                })
            }),
        );

        let result = tokio::select! {
            biased;
            _ = cancel_token.cancelled() => {
                dispatch_token.cancel();
                return Err("CANCELLED".to_string());
            }
            _ = wait_timeout(timeout) => {
                // Stop the pending/running deferred task: the executor skips it
                // if still queued, and a cooperative handler sees the job
                // context cancelled so it avoids further scene mutations.
                dispatch_token.cancel();
                return Err(format_timeout_error(&resolved_name, timeout));
            }
            res = response => match res {
                Ok(Ok(result)) => Ok(result.output),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err("CANCELLED".to_string()),
            }
        };
        let outcome = match result {
            Ok(output) => {
                crate::split_phase::resolve_output(output, Some(dispatch_token.clone())).await
            }
            Err(err) => Err(err),
        };
        if dispatch_token.is_cancelled() || cancel_token.is_cancelled() {
            Err("CANCELLED".to_string())
        } else {
            outcome
        }
    } else {
        let dispatch = dispatcher;
        let dispatch_name = resolved_name.clone();
        let dispatch_params = call_params;
        let dispatch_cancel = dispatch_token.clone();
        let job_context = dispatch_job_context(&job_id, &dispatch_token);
        let blocking = tokio::task::spawn_blocking(move || {
            if dispatch_cancel.is_cancelled() {
                return Err("CANCELLED".to_string());
            }
            let result = with_dispatch_job_context(job_context, || {
                if standalone_main {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatch.dispatch(&dispatch_name, dispatch_params, call_meta)
                    })
                } else {
                    dispatch.dispatch(&dispatch_name, dispatch_params, call_meta)
                }
            });
            result
                .map(|result| result.output)
                .map_err(|err| err.to_string())
        });
        // Keep an abort handle so a timeout/cancel does not detach the
        // blocking task; cooperative handlers observe the job context.
        let blocking_abort = blocking.abort_handle();

        let outcome = tokio::select! {
            biased;
            _ = cancel_token.cancelled() => {
                dispatch_token.cancel();
                blocking_abort.abort();
                return Err("CANCELLED".to_string());
            }
            _ = wait_timeout(timeout) => {
                dispatch_token.cancel();
                blocking_abort.abort();
                return Err(format_timeout_error(&resolved_name, timeout));
            }
            res = blocking => res
                .map_err(|err| err.to_string())
                .and_then(|inner| inner),
        };
        let outcome = match outcome {
            Ok(output) => {
                crate::split_phase::resolve_output(output, Some(dispatch_token.clone())).await
            }
            Err(err) => Err(err),
        };
        if dispatch_token.is_cancelled() || cancel_token.is_cancelled() {
            Err("CANCELLED".to_string())
        } else {
            outcome
        }
    }
}

fn spawn_async_registry_dispatch(state: &ServerState, request: AsyncExecutionRequest) {
    let jobs = Arc::clone(&state.jobs);
    let server = state.clone();
    let spawn_job_id = request.job_id.clone();

    tokio::spawn(async move {
        #[cfg(feature = "mcp-2026-07-28")]
        let mut request = request;
        if request.cancel_token.is_cancelled() {
            tracing::debug!(job_id = %spawn_job_id, "job cancelled before execution");
            let _ = jobs.acknowledge_cancel(&spawn_job_id);
            return;
        }
        if jobs.start(&spawn_job_id).is_none() {
            tracing::debug!(job_id = %spawn_job_id, "job could not enter Running state");
            return;
        }

        #[cfg(feature = "mcp-2026-07-28")]
        let task = request
            .task_action
            .take()
            .map(|action| (request.resolved_name.clone(), action));
        #[cfg(feature = "mcp-2026-07-28")]
        let task_cancel = task.as_ref().map(|_| request.cancel_token.clone());
        let exec_result = run_async_execution_lane(&server, request).await;

        #[cfg(feature = "mcp-2026-07-28")]
        if let Some((name, action)) = task {
            if !matches!(&exec_result, Err(message) if message == "CANCELLED")
                || !task_cancel.is_some_and(|token| token.is_cancelled())
            {
                let result = super::rmcp_tool_call_dispatch::project_mcp_task_result(
                    &server,
                    &name,
                    &action,
                    exec_result,
                );
                match result {
                    Ok(result) => {
                        jobs.complete(&spawn_job_id, result);
                    }
                    Err(error) => {
                        jobs.fail(&spawn_job_id, error);
                    }
                }
                return;
            }
        }

        match exec_result {
            Ok(output) => {
                if jobs.complete(&spawn_job_id, output).is_none() {
                    tracing::debug!(
                        job_id = %spawn_job_id,
                        "job.complete rejected — likely cancelled concurrently"
                    );
                }
            }
            Err(msg) if msg == "CANCELLED" => {
                let _ = jobs.acknowledge_cancel(&spawn_job_id);
            }
            Err(msg) => {
                jobs.fail(
                    &spawn_job_id,
                    crate::split_phase::project_error_for_job(&msg),
                );
            }
        }
    });
}

pub(super) async fn dispatch_async_registry_tool(
    state: &ServerState,
    session_id: Option<&str>,
    resolved_name: String,
    call_params: Value,
    call_meta: Option<Value>,
    cfg: AsyncDispatchConfig,
) -> CallToolResult {
    let job_handle = state
        .jobs
        .create_with_parent(resolved_name.clone(), cfg.parent_job_id.clone());
    let (job_id, cancel_token) = {
        let job = job_handle.read();
        (job.id.clone(), job.cancel_token.clone())
    };

    // Remember where this job writes its outputs while it is still running:
    // only `complete()` carries a result, so a Running job would otherwise
    // never reconcile its counters against disk (issue #2262).
    state
        .jobs
        .set_output(&job_id, output_target_from_arguments(&call_params));

    if let Some(session) = session_id {
        state.job_notifier.subscribe_session(session);
        state
            .job_notifier
            .register_job(&job_id, session, cfg.progress_token.clone());
    }

    tracing::info!(
        job_id = %job_id,
        tool = %resolved_name,
        parent_job_id = ?cfg.parent_job_id,
        affinity = %cfg.thread_affinity,
        "async job dispatched"
    );

    spawn_async_registry_dispatch(
        state,
        AsyncExecutionRequest {
            job_id: job_id.clone(),
            cancel_token,
            resolved_name,
            call_params,
            call_meta,
            thread_affinity: cfg.thread_affinity,
            enforce_thread_affinity: cfg.enforce_thread_affinity,
            timeout_hint_secs: cfg.timeout_hint_secs,
            #[cfg(feature = "mcp-2026-07-28")]
            task_action: None,
        },
    );

    build_pending_envelope(&job_id, cfg.parent_job_id)
}

#[cfg(feature = "mcp-2026-07-28")]
pub(super) async fn dispatch_mcp_task(
    state: &ServerState,
    resolved_name: String,
    call_params: Value,
    call_meta: Option<Value>,
    action: ToolMeta,
) -> Result<rmcp::model::CreateTaskResult, String> {
    let state = state.clone();
    // Keep admission and scheduling together if the initiating transport
    // drops while the persistence worker is writing the initial job.
    tokio::spawn(async move {
        let jobs = state.jobs.clone();
        let name = resolved_name.clone();
        let output = output_target_from_arguments(&call_params);
        let (task_id, job) =
            tokio::task::spawn_blocking(move || jobs.create_mcp_task(name, output))
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| {
                    tracing::warn!(%error, "could not persist MCP task");
                    "Could not create MCP task".to_string()
                })?;
        let task =
            crate::stateless::tasks::project_task(task_id, &job, rmcp::model::TaskStatus::Working);
        spawn_async_registry_dispatch(
            &state,
            AsyncExecutionRequest {
                job_id: job.id,
                cancel_token: job.cancel_token,
                resolved_name,
                call_params,
                call_meta,
                thread_affinity: action.thread_affinity,
                enforce_thread_affinity: action.enforce_thread_affinity,
                timeout_hint_secs: action.timeout_hint_secs,
                task_action: Some(action),
            },
        );
        Ok(rmcp::model::CreateTaskResult::new(task))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod timeout_cancellation_tests {
    use super::*;
    use dcc_mcp_actions::{ToolDispatcher, registry::ToolMeta};
    use dcc_mcp_skills::SkillCatalog;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    /// A timed-out async worker dispatch must cancel its per-dispatch token so
    /// a cooperative handler stops producing DCC side effects, and the caller
    /// gets a TIMEOUT rather than a late success (R2 review finding).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn async_worker_timeout_cancels_dispatch_and_returns_timeout() {
        let registry = dcc_mcp_actions::registry::ToolRegistry::new();
        registry.register_action(ToolMeta {
            name: "async__slow".into(),
            dcc: "maya".into(),
            thread_affinity: dcc_mcp_models::ThreadAffinity::Any,
            enabled: true,
            ..Default::default()
        });
        let dispatcher = Arc::new(ToolDispatcher::new(registry.clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::new(registry.clone()),
            Arc::clone(&dispatcher),
        ));
        let state = ServerState::builder(Arc::new(registry), dispatcher, catalog)
            .with_request_timeout_ms(50)
            .build();

        let side_effect = Arc::new(AtomicUsize::new(0));
        let saw_cancel = Arc::new(AtomicBool::new(false));
        {
            let side_effect = side_effect.clone();
            let saw_cancel = saw_cancel.clone();
            state.dispatcher.register_handler("async__slow", move |_| {
                side_effect.fetch_add(1, Ordering::SeqCst);
                // Cooperatively observe cancellation via the dispatch job context.
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < deadline {
                    if dcc_mcp_actions::current_dispatch_job_context()
                        .is_some_and(|ctx| ctx.is_cancelled())
                    {
                        saw_cancel.store(true, Ordering::SeqCst);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Ok(json!({"done": true}))
            });
        }

        let cancel_token = CancellationToken::new();
        let result = run_async_execution_lane(
            &state,
            AsyncExecutionRequest {
                job_id: "async-job-1".into(),
                cancel_token: cancel_token.clone(),
                resolved_name: "async__slow".into(),
                call_params: Value::Null,
                call_meta: None,
                thread_affinity: dcc_mcp_models::ThreadAffinity::Any,
                enforce_thread_affinity: false,
                timeout_hint_secs: None,
                #[cfg(feature = "mcp-2026-07-28")]
                task_action: None,
            },
        )
        .await;

        let err = result.expect_err("timeout must fail the async lane");
        assert!(err.contains("TIMEOUT"), "expected TIMEOUT, got {err}");
        // The dispatch token is a child of cancel_token; cancelling it on
        // timeout must not cancel the parent job token.
        assert!(
            !cancel_token.is_cancelled(),
            "timeout must not cancel the owning job token"
        );
        // Give the cooperative handler time to observe the cancellation.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            saw_cancel.load(Ordering::SeqCst),
            "cooperative handler must observe dispatch cancellation after timeout"
        );
    }

    #[test]
    fn sync_dispatch_without_job_never_exposes_a_job_context() {
        // Without a real async job, current_job_id() must stay None; a tool
        // name must never be fabricated as a job id (R2 review finding).
        let ctx = dcc_mcp_actions::current_dispatch_job_context();
        assert!(ctx.is_none());
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use dcc_mcp_jsonrpc::CallToolMetaDcc;
    use dcc_mcp_models::ExecutionMode;

    #[test]
    fn invalid_tokens_are_not_registered_even_when_async_is_requested() {
        for token in [json!(null), json!(false), json!([]), json!({})] {
            for execution in [ExecutionMode::Sync, ExecutionMode::Async] {
                for explicit_async in [false, true] {
                    let action = ToolMeta {
                        execution,
                        timeout_hint_secs: Some(5),
                        ..Default::default()
                    };
                    let meta = CallToolMeta {
                        progress_token: Some(token.clone()),
                        dcc: Some(CallToolMetaDcc {
                            r#async: explicit_async,
                            ..Default::default()
                        }),
                    };
                    let config = async_dispatch_config(Some(&meta), &action);
                    assert_eq!(config.is_some(), execution.is_deferred() || explicit_async);
                    if let Some(config) = config {
                        assert!(config.progress_token.is_none());
                    }
                }
            }
        }
    }
}
