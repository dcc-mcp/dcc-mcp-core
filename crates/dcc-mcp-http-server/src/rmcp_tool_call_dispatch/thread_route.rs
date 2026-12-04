//! Main-thread vs worker routing for registry tool dispatch.

use std::time::Duration;

use serde_json::Value;

use dcc_mcp_actions::{
    DispatchError, DispatchExecutionContext, DispatchJobContext, DispatchResult,
    with_dispatch_job_context, with_execution_context,
};
use dcc_mcp_models::ThreadAffinity;
use dcc_mcp_skill_rest::InvocationCancellation;
use tokio_util::sync::CancellationToken;

use crate::executor::{DccExecutorHandle, ExecutorError};
use crate::server_state::ServerState;

/// Upper bound for a skill-provided `timeout_hint_secs`. A single skill must
/// not be able to pin a pending request indefinitely; this matches the
/// one-hour clamp used by the in-process Python skill path.
pub(crate) const MAX_DISPATCH_TIMEOUT_HINT_SECS: u32 = 3_600;

pub(crate) fn use_main_thread_route(
    thread_affinity: ThreadAffinity,
    executor_present: bool,
) -> bool {
    matches!(thread_affinity, ThreadAffinity::Main) && executor_present
}

/// Resolve the effective dispatch timeout from a per-action hint (`timeout_hint_secs`)
/// and the server-wide `request_timeout_ms` budget.
///
/// `timeout_hint_secs` values of `0` are treated as unset (used by skills that
/// explicitly declare `timeout_hint_secs: 0`). A `0` `request_timeout_ms`
/// disables the fallback timeout, and in that case hints are ignored too so a
/// skill cannot re-enable a timeout the operator explicitly disabled.
///
/// When both are set, a positive hint takes precedence over the server
/// budget (skills that legitimately need a different window), but is capped
/// at [`MAX_DISPATCH_TIMEOUT_HINT_SECS`] so a single skill cannot pin a
/// pending request indefinitely.
#[must_use]
pub(crate) fn resolve_dispatch_timeout(
    timeout_hint_secs: Option<u32>,
    request_timeout_ms: u64,
) -> Option<Duration> {
    if request_timeout_ms == 0 {
        return None;
    }
    timeout_hint_secs
        .filter(|&secs| secs > 0)
        .map(|secs| Duration::from_secs(u64::from(secs.min(MAX_DISPATCH_TIMEOUT_HINT_SECS))))
        .or_else(|| (request_timeout_ms > 0).then(|| Duration::from_millis(request_timeout_ms)))
}

pub(crate) async fn wait_timeout(timeout: Option<Duration>) {
    match timeout {
        Some(limit) if !limit.is_zero() => tokio::time::sleep(limit).await,
        _ => std::future::pending().await,
    }
}

async fn wait_cancel(token: Option<&CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

pub(crate) fn format_timeout_error(tool_name: &str, timeout: Option<Duration>) -> String {
    let ms = timeout.map_or(0, |d| d.as_millis());
    format!("TIMEOUT: tool '{tool_name}' timed out after {ms}ms")
}

pub struct ThreadRoutingDispatch<'a> {
    pub dispatcher: dcc_mcp_actions::ToolDispatcher,
    pub executor: Option<&'a DccExecutorHandle>,
    pub resolved_name: &'a str,
    pub call_params: Value,
    pub meta: Option<Value>,
    pub thread_affinity: ThreadAffinity,
    pub enforce_thread_affinity: bool,
    pub standalone_main_thread_execution: bool,
}

fn with_optional_job_context<R>(
    context: Option<DispatchJobContext>,
    dispatch: impl FnOnce() -> R,
) -> R {
    match context {
        Some(context) => with_dispatch_job_context(context, dispatch),
        None => dispatch(),
    }
}

struct MainThreadDispatch<'a> {
    executor: &'a DccExecutorHandle,
    dispatcher: dcc_mcp_actions::ToolDispatcher,
    resolved_name: String,
    call_params: Value,
    meta: Option<Value>,
    exec_ctx: DispatchExecutionContext,
    cancellation: Option<InvocationCancellation>,
    timeout: Option<Duration>,
}

async fn run_on_main_thread(
    request: MainThreadDispatch<'_>,
) -> Result<DispatchResult, DispatchError> {
    let MainThreadDispatch {
        executor,
        dispatcher,
        resolved_name,
        call_params,
        meta,
        exec_ctx,
        cancellation,
        timeout,
    } = request;
    let tool_name = resolved_name.clone();
    if let Some(cancellation) = cancellation {
        // Derive a per-dispatch child token so a timeout can stop *this*
        // execution without cancelling the parent job's wider scope.
        let parent_token = cancellation.cancel_token().clone();
        let dispatch_token = parent_token.child_token();
        if parent_token.is_cancelled() {
            return Err(DispatchError::HandlerError("CANCELLED".to_string()));
        }
        let job_context = DispatchJobContext::new(cancellation.job_id().to_string(), {
            let token = dispatch_token.clone();
            move || token.is_cancelled()
        });
        let task = Box::new(move || {
            with_optional_job_context(Some(job_context), || {
                with_execution_context(exec_ctx, || {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatcher.dispatch(&resolved_name, call_params, meta)
                    })
                })
            })
        });
        let response = executor.submit_deferred_typed(&tool_name, dispatch_token.clone(), task);
        let outcome = tokio::select! {
            biased;
            _ = parent_token.cancelled() => {
                dispatch_token.cancel();
                return Err(DispatchError::HandlerError("CANCELLED".to_string()));
            }
            _ = wait_timeout(timeout) => {
                // Cancel the deferred task: if it has not been picked up yet the
                // executor skips it; if it is already running cooperative
                // handlers observe cancellation via the job context.
                dispatch_token.cancel();
                return Err(DispatchError::HandlerError(format_timeout_error(&tool_name, timeout)));
            }
            res = response => {
                res.map_err(|_| DispatchError::HandlerError("CANCELLED".to_string()))??
            }
        };
        let dcc_mcp_actions::DispatchResult {
            action,
            output: raw_output,
            validation_skipped,
        } = outcome;
        let output = crate::split_phase::resolve_output(raw_output, Some(dispatch_token.clone()))
            .await
            .map_err(DispatchError::HandlerError)?;
        if dispatch_token.is_cancelled() {
            return Err(DispatchError::HandlerError("CANCELLED".to_string()));
        }
        Ok(DispatchResult {
            action,
            output,
            validation_skipped,
        })
    } else {
        // No caller-provided cancellation: still give the task a job context
        // so a timeout can make the handler stop cooperatively instead of
        // silently continuing to mutate the DCC scene.
        let dispatch_token = CancellationToken::new();
        let job_context = DispatchJobContext::new(tool_name.clone(), {
            let token = dispatch_token.clone();
            move || token.is_cancelled()
        });
        let task = Box::new(move || {
            with_optional_job_context(Some(job_context), || {
                with_execution_context(exec_ctx, || {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatcher.dispatch(&resolved_name, call_params, meta)
                    })
                })
            })
        });
        let outcome = executor
            .execute_typed_with_timeout(timeout, task)
            .await
            .map_err(|err| match err {
                ExecutorError::Timeout { timeout_ms } => {
                    dispatch_token.cancel();
                    DispatchError::HandlerError(format!(
                        "TIMEOUT: tool '{tool_name}' timed out after {timeout_ms}ms"
                    ))
                }
                other => {
                    dispatch_token.cancel();
                    DispatchError::HandlerError(other.to_string())
                }
            })??;
        let dcc_mcp_actions::DispatchResult {
            action,
            output: raw_output,
            validation_skipped,
        } = outcome;
        let output = crate::split_phase::resolve_output(raw_output, None)
            .await
            .map_err(DispatchError::HandlerError)?;
        Ok(DispatchResult {
            action,
            output,
            validation_skipped,
        })
    }
}

struct WorkerDispatch {
    dispatcher: dcc_mcp_actions::ToolDispatcher,
    resolved_name: String,
    call_params: Value,
    meta: Option<Value>,
    exec_ctx: DispatchExecutionContext,
    standalone_main_thread_execution: bool,
    thread_affinity: ThreadAffinity,
    cancellation: Option<InvocationCancellation>,
    timeout: Option<Duration>,
}

async fn run_on_worker(request: WorkerDispatch) -> Result<DispatchResult, DispatchError> {
    let WorkerDispatch {
        dispatcher,
        resolved_name,
        call_params,
        meta,
        exec_ctx,
        standalone_main_thread_execution,
        thread_affinity,
        cancellation,
        timeout,
    } = request;
    if cancellation
        .as_ref()
        .is_some_and(|context| context.cancel_token().is_cancelled())
    {
        return Err(DispatchError::HandlerError("CANCELLED".to_string()));
    }
    // Derive a per-dispatch child token and an associated job context so
    // timeout can cancel *this* execution without touching the parent job.
    // A handler that consults `current_dispatch_job_context()` sees the
    // cancellation and can stop before producing further DCC side effects.
    let (dispatch_token, job_id) = match cancellation.as_ref() {
        Some(context) => (
            context.cancel_token().child_token(),
            context.job_id().to_string(),
        ),
        None => (CancellationToken::new(), resolved_name.clone()),
    };
    let job_context_token = dispatch_token.clone();
    let job_context = DispatchJobContext::new(job_id, move || job_context_token.is_cancelled());
    let tool_name = resolved_name.clone();
    let dispatch_fut = tokio::task::spawn_blocking(move || {
        with_optional_job_context(Some(job_context), || {
            with_execution_context(exec_ctx, || {
                if standalone_main_thread_execution
                    && matches!(thread_affinity, ThreadAffinity::Main)
                {
                    dcc_mcp_actions::with_thread_affinity(ThreadAffinity::Main, || {
                        dispatcher.dispatch(&resolved_name, call_params, meta)
                    })
                } else {
                    dispatcher.dispatch(&resolved_name, call_params, meta)
                }
            })
        })
    });
    let outcome = tokio::select! {
        biased;
        _ = wait_cancel(Some(&dispatch_token)) => {
            dispatch_token.cancel();
            return Err(DispatchError::HandlerError("CANCELLED".to_string()));
        }
        _ = wait_timeout(timeout) => {
            // Signal the running handler to stop; the blocking task itself
            // cannot be aborted mid-flight, but cooperative handlers observe
            // the job context token and avoid further side effects.
            dispatch_token.cancel();
            return Err(DispatchError::HandlerError(format_timeout_error(&tool_name, timeout)));
        }
        res = dispatch_fut => {
            res.map_err(|err| DispatchError::HandlerError(err.to_string()))??
        }
    };
    let result = outcome;
    let output = crate::split_phase::resolve_output(result.output, Some(dispatch_token.clone()))
        .await
        .map_err(DispatchError::HandlerError)?;
    if dispatch_token.is_cancelled() {
        Err(DispatchError::HandlerError("CANCELLED".to_string()))
    } else {
        Ok(DispatchResult { output, ..result })
    }
}

/// Route a tool dispatch through the same main-thread executor path as MCP
/// `tools/call`. Used by REST `POST /v1/call` via [`crate::ThreadRoutedInvoker`].
pub async fn dispatch_action_with_thread_routing(
    request: ThreadRoutingDispatch<'_>,
) -> Result<DispatchResult, DispatchError> {
    dispatch_action_with_thread_routing_inner(request, None, None).await
}

/// Variant of [`dispatch_action_with_thread_routing`] enforcing an explicit
/// execution timeout.
pub async fn dispatch_action_with_thread_routing_with_timeout(
    request: ThreadRoutingDispatch<'_>,
    timeout: Option<Duration>,
) -> Result<DispatchResult, DispatchError> {
    dispatch_action_with_thread_routing_inner(request, None, timeout).await
}

pub(crate) async fn dispatch_action_with_thread_routing_cancellable_with_timeout(
    request: ThreadRoutingDispatch<'_>,
    cancellation: InvocationCancellation,
    timeout: Option<Duration>,
) -> Result<DispatchResult, DispatchError> {
    dispatch_action_with_thread_routing_inner(request, Some(cancellation), timeout).await
}

async fn dispatch_action_with_thread_routing_inner(
    request: ThreadRoutingDispatch<'_>,
    cancellation: Option<InvocationCancellation>,
    timeout: Option<Duration>,
) -> Result<DispatchResult, DispatchError> {
    let ThreadRoutingDispatch {
        dispatcher,
        executor,
        resolved_name,
        call_params,
        meta,
        thread_affinity,
        enforce_thread_affinity,
        standalone_main_thread_execution,
    } = request;
    let executor_present = executor.is_some();
    let standalone_main =
        standalone_main_thread_execution && matches!(thread_affinity, ThreadAffinity::Main);
    let on_main = use_main_thread_route(thread_affinity, executor_present);
    let exec_ctx = DispatchExecutionContext {
        host_dispatcher_attached: Some(executor_present),
    };

    if matches!(thread_affinity, ThreadAffinity::Main) && !executor_present && !standalone_main {
        if enforce_thread_affinity {
            return Err(DispatchError::HandlerError(format!(
                "THREAD_AFFINITY_UNAVAILABLE: action '{resolved_name}' declares thread_affinity=main, \
                 but no DeferredExecutor is wired"
            )));
        }
        tracing::warn!(
            tool = %resolved_name,
            "sync tool declares thread_affinity=main but no DeferredExecutor is wired; \
             falling back to Tokio worker — scene API calls will be unsafe"
        );
    }

    if on_main {
        let executor = executor.expect("executor presence gated by use_main_thread_route");
        run_on_main_thread(MainThreadDispatch {
            executor,
            dispatcher,
            resolved_name: resolved_name.to_string(),
            call_params,
            meta,
            exec_ctx,
            cancellation,
            timeout,
        })
        .await
    } else {
        run_on_worker(WorkerDispatch {
            dispatcher,
            resolved_name: resolved_name.to_string(),
            call_params,
            meta,
            exec_ctx,
            standalone_main_thread_execution: standalone_main,
            thread_affinity,
            cancellation,
            timeout,
        })
        .await
    }
}

pub(super) async fn execute_threaded_dispatch(
    state: &ServerState,
    resolved_name: &str,
    call_params: Value,
    meta: Option<Value>,
    thread_affinity: ThreadAffinity,
    enforce_thread_affinity: bool,
    timeout_hint_secs: Option<u32>,
) -> Result<Value, String> {
    let timeout = resolve_dispatch_timeout(timeout_hint_secs, state.request_timeout_ms);
    dispatch_action_with_thread_routing_with_timeout(
        ThreadRoutingDispatch {
            dispatcher: state.dispatcher.as_ref().clone(),
            executor: state.executor.as_ref(),
            resolved_name,
            call_params,
            meta,
            thread_affinity,
            enforce_thread_affinity,
            standalone_main_thread_execution: state.features.standalone_main_thread_execution,
        },
        timeout,
    )
    .await
    .map(|r| r.output)
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "thread_route_tests.rs"]
mod tests;
