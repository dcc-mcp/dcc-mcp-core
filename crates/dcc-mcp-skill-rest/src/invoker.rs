//! Tool invocation abstractions and default [`ToolDispatcher`] adapter.

use std::sync::Arc;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use dcc_mcp_actions::dispatcher::{DispatchError, ToolDispatcher, with_thread_affinity};
use dcc_mcp_actions::{
    DispatchExecutionContext, DispatchJobContext, current_execution_context,
    with_dispatch_job_context, with_execution_context,
};
use dcc_mcp_models::ThreadAffinity;

use super::errors::{ServiceError, ServiceErrorKind};
use super::types::{CallOutcome, PendingCall, ToolSlug};

/// Anything that can invoke a tool by name and return its output.
///
/// The default [`DispatcherInvoker`] uses [`ToolDispatcher`]
/// without blocking the REST worker. Embedders that marshal to a host main
/// thread swap in their own async implementation here (for example through a
/// `DccExecutorHandle`).
#[async_trait::async_trait]
pub trait ToolInvoker: Send + Sync {
    async fn invoke(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
    ) -> Result<CallOutcome, ServiceError>;

    /// Queue a background invocation when the runtime owns a job manager.
    ///
    /// Returning `Ok(None)` preserves synchronous behavior for embedders
    /// that have not wired async jobs yet.
    fn invoke_async(
        &self,
        _tool_slug: &ToolSlug,
        _action_name: &str,
        _params: Value,
        _meta: Option<Value>,
    ) -> Result<Option<PendingCall>, ServiceError> {
        Ok(None)
    }

    /// Invoke with a server-owned cancellation context.
    ///
    /// The default preserves compatibility for invokers that cannot route
    /// cancellation. Host-aware invokers should override this method so a
    /// queued task can be skipped and a running task can observe cooperative
    /// cancellation checkpoints.
    async fn invoke_with_cancellation(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
        _cancellation: InvocationCancellation,
    ) -> Result<CallOutcome, ServiceError> {
        self.invoke(action_name, params, meta).await
    }
}

/// Server-owned identity and cancellation token for one asynchronous call.
#[derive(Clone, Debug)]
pub struct InvocationCancellation {
    job_id: String,
    cancel_token: CancellationToken,
}

impl InvocationCancellation {
    #[must_use]
    pub fn new(job_id: impl Into<String>, cancel_token: CancellationToken) -> Self {
        Self {
            job_id: job_id.into(),
            cancel_token,
        }
    }

    #[must_use]
    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    #[must_use]
    pub fn cancel_token(&self) -> &CancellationToken {
        &self.cancel_token
    }

    /// Build the transport-neutral context exposed during handler dispatch.
    #[must_use]
    pub fn dispatch_job_context(&self) -> DispatchJobContext {
        let cancel_token = self.cancel_token.clone();
        DispatchJobContext::new(self.job_id.clone(), move || cancel_token.is_cancelled())
    }
}

/// Dispatches through [`ToolDispatcher::dispatch`]. Synchronous —
/// the dispatcher itself is already non-blocking except for the
/// handler.
pub struct DispatcherInvoker {
    dispatcher: Arc<ToolDispatcher>,
    standalone_main_thread_execution: bool,
}

fn split_phase_service_error(code: &str, message: impl Into<String>) -> ServiceError {
    let message = message.into();
    ServiceError::new(ServiceErrorKind::BackendError, message.clone()).with_context(
        serde_json::json!({"layer": "instance", "code": format!("SPLIT_PHASE_{code}"), "message": message}),
    )
}

async fn resolve_split_phase_output(
    output: Value,
    cancellation: Option<&InvocationCancellation>,
) -> Result<Value, ServiceError> {
    let marker = dcc_mcp_skills::catalog::execute::split_phase_marker(&output);
    let Some((owner, id, generation)) = marker else {
        if dcc_mcp_skills::catalog::execute::has_split_phase_marker(&output) {
            return Err(split_phase_service_error(
                "MALFORMED_MARKER",
                "reserved split-phase marker is malformed",
            ));
        }
        return Ok(output);
    };
    let owner = owner.to_owned();
    let id = id.to_owned();
    if cancellation.is_some_and(|c| c.cancel_token().is_cancelled()) {
        let _ = dcc_mcp_skills::catalog::execute::take_split_phase_continuation(&owner, &id);
        return Err(split_phase_service_error(
            "CANCELLED",
            "continuation cancelled",
        ));
    }
    let registration =
        dcc_mcp_skills::catalog::execute::take_split_phase_continuation_if_generation(
            &owner, &id, generation,
        )
        .ok_or_else(|| {
            split_phase_service_error("MISSING", "continuation is missing or already consumed")
        })?;
    if !registration.commit_allowed() {
        registration.cancel();
        return Err(split_phase_service_error(
            "INVALIDATED",
            "continuation invalidated before execution",
        ));
    }
    let timeout = registration.timeout;
    let control = registration.control();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let callback = registration.callback.clone();
    std::thread::spawn(move || {
        let _ = sender.send(callback(control));
    });
    let worker = tokio::time::timeout(timeout, receiver);
    tokio::pin!(worker);
    let result = if let Some(cancellation) = cancellation {
        tokio::select! {
            result = &mut worker => result,
            _ = cancellation.cancel_token().cancelled() => {
                registration.cancel();
                return Err(split_phase_service_error("CANCELLED", "continuation cancelled"));
            }
        }
    } else {
        worker.await
    };
    let result = match result {
        Err(_) => {
            registration.cancel();
            return Err(split_phase_service_error(
                "TIMEOUT",
                "continuation timed out",
            ));
        }
        Ok(Ok(result)) => {
            result.map_err(|err| split_phase_service_error("CALLBACK_FAILED", err))?
        }
        Ok(Err(err)) => {
            registration.cancel();
            return Err(split_phase_service_error(
                "WORKER_FAILED",
                format!("continuation worker failed: {err}"),
            ));
        }
    };
    if dcc_mcp_skills::catalog::execute::has_split_phase_marker(&result) {
        return Err(split_phase_service_error(
            "NESTED",
            "nested split-phase continuation rejected",
        ));
    }
    if cancellation.is_some_and(|c| c.cancel_token().is_cancelled()) {
        return Err(split_phase_service_error(
            "CANCELLED",
            "continuation cancelled",
        ));
    }
    if !registration.commit_allowed() {
        return Err(split_phase_service_error(
            "SHUTDOWN",
            "continuation invalidated by shutdown",
        ));
    }
    Ok(result)
}

impl DispatcherInvoker {
    pub fn new(dispatcher: Arc<ToolDispatcher>) -> Self {
        Self {
            dispatcher,
            standalone_main_thread_execution: false,
        }
    }

    pub fn new_standalone_main_thread(dispatcher: Arc<ToolDispatcher>) -> Self {
        Self {
            dispatcher,
            standalone_main_thread_execution: true,
        }
    }

    async fn invoke_inner(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
        cancellation: Option<InvocationCancellation>,
    ) -> Result<CallOutcome, ServiceError> {
        // Default REST path has no host main-thread bridge — publish that so
        // affinity diagnostics can surface host_dispatcher_attached=false (#1075).
        let exec_ctx = DispatchExecutionContext {
            host_dispatcher_attached: Some(false),
        };
        let standalone_main = self.standalone_main_thread_execution
            && self
                .dispatcher
                .registry()
                .get_action_arc(action_name, None)
                .is_some_and(|meta| matches!(meta.thread_affinity, ThreadAffinity::Main));
        let dispatcher = Arc::clone(&self.dispatcher);
        let action_name = action_name.to_string();
        let cancellation_for_blocking = cancellation.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            with_execution_context(exec_ctx, || {
                let dispatch = || {
                    let dispatched = if standalone_main {
                        with_thread_affinity(ThreadAffinity::Main, || {
                            dispatcher.dispatch(&action_name, params, meta)
                        })
                    } else {
                        dispatcher.dispatch(&action_name, params, meta)
                    };
                    match dispatched {
                        Ok(r) => Ok(CallOutcome {
                            slug: ToolSlug(r.action.clone()),
                            output: r.output,
                            validation_skipped: r.validation_skipped,
                        }),
                        Err(err) => Err(dispatch_error_to_service_error(err)),
                    }
                };

                match cancellation_for_blocking.as_ref() {
                    Some(cancellation) if cancellation.cancel_token().is_cancelled() => Err(
                        ServiceError::new(ServiceErrorKind::BackendError, "CANCELLED"),
                    ),
                    Some(cancellation) => {
                        with_dispatch_job_context(cancellation.dispatch_job_context(), dispatch)
                    }
                    None => dispatch(),
                }
            })
        })
        .await
        .map_err(|err| {
            ServiceError::new(
                ServiceErrorKind::Internal,
                format!("REST dispatch blocking task failed: {err}"),
            )
        })??;
        let mut outcome = outcome;
        outcome.output = resolve_split_phase_output(outcome.output, cancellation.as_ref()).await?;
        Ok(outcome)
    }
}

/// Map [`DispatchError`] to REST [`ServiceError`] — shared by [`DispatcherInvoker`]
/// and thread-routed HTTP invoke so `/v1/call` status codes stay aligned.
#[must_use]
pub fn dispatch_error_to_service_error(err: DispatchError) -> ServiceError {
    match err {
        DispatchError::HandlerNotFound(n) => ServiceError::new(
            ServiceErrorKind::UnknownSlug,
            format!("no handler registered for '{n}'"),
        ),
        DispatchError::ActionDisabled { action, group } => ServiceError::new(
            ServiceErrorKind::SkillNotLoaded,
            format!("action '{action}' is disabled (group '{group}')"),
        )
        .with_hint("call load_skill / activate the owning tool group first"),
        DispatchError::Vetoed {
            action,
            code,
            reason,
        } => ServiceError::new(
            ServiceErrorKind::PolicyDenied,
            format!("EVENT_VETOED: action '{action}' was vetoed ({code}): {reason}"),
        )
        .with_hint("inspect the registered EventBus before hook policy for this DCC instance")
        .with_context(serde_json::json!({
            "action": action,
            "veto_code": code,
            "veto_reason": reason,
        })),
        DispatchError::ThreadAffinityViolation {
            action,
            declared,
            actual,
        } => {
            let execution = current_execution_context();
            let hint = crate::thread_affinity_diagnostics::thread_affinity_hint(
                declared,
                actual,
                execution.and_then(|c| c.host_dispatcher_attached),
            );
            ServiceError::new(
                ServiceErrorKind::ThreadAffinityViolation,
                format!(
                    "THREAD_AFFINITY_VIOLATION: action '{action}' declared thread_affinity={declared} but ran on {actual}"
                ),
            )
            .with_hint(hint)
            .with_context(crate::thread_affinity_diagnostics::build_thread_affinity_context(
                &action, declared, actual, execution,
            ))
        }
        DispatchError::ValidationFailed(m) => ServiceError::new(ServiceErrorKind::InvalidParams, m),
        DispatchError::HandlerError(m) if m.starts_with("THREAD_AFFINITY_UNAVAILABLE:") => {
            let action = m
                .split('\'')
                .nth(1)
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown");
            ServiceError::new(ServiceErrorKind::ThreadAffinityViolation, m.clone())
                .with_hint(crate::thread_affinity_diagnostics::affinity_unavailable_hint())
                .with_context(
                    crate::thread_affinity_diagnostics::build_affinity_unavailable_context(action),
                )
        }
        DispatchError::HandlerError(m) if is_host_busy_dispatch_error(&m) => {
            ServiceError::new(ServiceErrorKind::HostBusy, m).with_hint(
                "retry after a short backoff or route the call to another live DCC instance",
            )
        }
        DispatchError::HandlerError(m) if m == "CANCELLED" => {
            ServiceError::new(ServiceErrorKind::BackendError, m)
        }
        DispatchError::HandlerError(m) if m.starts_with("SPLIT_PHASE_") => {
            let (code, detail) = m.split_once(": ").unwrap_or(("SPLIT_PHASE_ERROR", &m));
            ServiceError::new(ServiceErrorKind::BackendError, detail.to_string()).with_context(
                serde_json::json!({
                    "layer": "instance",
                    "code": code,
                    "message": detail,
                }),
            )
        }
        DispatchError::HandlerError(m) => ServiceError::new(ServiceErrorKind::BackendError, m),
        DispatchError::MetadataNotFound(m) => ServiceError::new(ServiceErrorKind::Internal, m),
    }
}

fn is_host_busy_dispatch_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("host-busy")
        || lower.contains("queue-overloaded")
        || lower.contains("queue overloaded")
}

#[async_trait::async_trait]
impl ToolInvoker for DispatcherInvoker {
    async fn invoke(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
    ) -> Result<CallOutcome, ServiceError> {
        self.invoke_inner(action_name, params, meta, None).await
    }

    async fn invoke_with_cancellation(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
        cancellation: InvocationCancellation,
    ) -> Result<CallOutcome, ServiceError> {
        self.invoke_inner(action_name, params, meta, Some(cancellation))
            .await
    }
}
