use super::*;

/// Policy wrapper for Tool / ToolRemote steps.
pub async fn run_with_policy<F, Fut>(
    state: &RunState,
    step: &Step,
    raw_args: Value,
    mut call: F,
) -> StepOutcome
where
    F: FnMut(Value, CancellationToken) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    // Render args once. Template errors are fatal — no retry helps.
    let rendered_args = match state.context.render(&raw_args) {
        Ok(v) => v,
        Err(e) => return StepOutcome::Failed(format!("template error: {e}")),
    };

    // Idempotency — render explicit keys against the context, or derive
    // a stable content key for unannotated reusable tool calls.
    let (idem_key, idem_scope) = match &step.policy.idempotency_key {
        Some(tpl) => {
            let rendered = match state.context.render(&Value::String(tpl.clone())) {
                Ok(Value::String(s)) => s,
                Ok(other) => other.to_string(),
                Err(e) => return StepOutcome::Failed(format!("idempotency key template: {e}")),
            };
            (Some(rendered), step.policy.idempotency_scope)
        }
        None if step.policy.reuse_result => {
            let dcc = match &step.kind {
                StepKind::ToolRemote { dcc, .. } => Some(dcc.as_str()),
                StepKind::Tool { .. } => state.target_dcc(),
                _ => None,
            };
            (
                dcc.and_then(|dcc| {
                    crate::idempotency::automatic_result_key(step, dcc, &rendered_args)
                }),
                IdempotencyScope::Global,
            )
        }
        None => (None, step.policy.idempotency_scope),
    };
    let force_rerun = state.forced_steps.contains(step.id.as_str());
    if !force_rerun
        && let Some(ref rendered_key) = idem_key
        && let Some(cached) = state
            .idempotency
            .get(idem_scope, state.workflow_id, rendered_key)
    {
        debug!(step_id = %step.id, key = %rendered_key, "idempotency cache hit");
        let step_out = ingest_output(state, &step.id, cached);
        let out_arc = Arc::clone(&step_out.output);
        state.context.record_step(&step.id, step_out);
        state.record_output_snapshot(step.id.as_str(), out_arc);
        return StepOutcome::Ok;
    }

    // Retry loop.
    let retry = step.policy.retry.clone();
    let max_attempts = retry.as_ref().map(|r| r.max_attempts).unwrap_or(1).max(1);
    let mut last_err: Option<String> = None;
    for attempt in 1..=max_attempts {
        if state.cancel_token.is_cancelled() {
            return StepOutcome::Cancelled;
        }
        // Pre-attempt delay.
        if attempt > 1 {
            let d = retry
                .as_ref()
                .map(|r| r.next_delay(attempt))
                .unwrap_or(Duration::ZERO);
            if d > Duration::ZERO {
                tokio::select! {
                    biased;
                    _ = state.cancel_token.cancelled() => return StepOutcome::Cancelled,
                    _ = tokio::time::sleep(d) => {},
                }
            }
        }

        let child_cancel = state.cancel_token.child_token();
        let call_fut = call(rendered_args.clone(), child_cancel.clone());

        // Timeout wrapper.
        let result: Result<Result<Value, String>, tokio::time::error::Elapsed> =
            match step.policy.timeout {
                Some(d) => {
                    tokio::select! {
                        biased;
                        _ = state.cancel_token.cancelled() => return StepOutcome::Cancelled,
                        r = tokio::time::timeout(d, call_fut) => r,
                    }
                }
                None => Ok({
                    tokio::select! {
                        biased;
                        _ = state.cancel_token.cancelled() => return StepOutcome::Cancelled,
                        r = call_fut => r,
                    }
                }),
            };

        match result {
            Ok(Ok(output)) => {
                let step_out = ingest_output(state, &step.id, output);
                let out_arc = Arc::clone(&step_out.output);
                state.context.record_step(&step.id, step_out);
                state.record_output_snapshot(step.id.as_str(), Arc::clone(&out_arc));
                if let Some(ref rendered_key) = idem_key {
                    state.idempotency.put(
                        idem_scope,
                        state.workflow_id,
                        rendered_key,
                        step.id.as_str(),
                        out_arc.as_ref().clone(),
                        step.policy.idempotency_ttl_secs,
                    );
                }
                return StepOutcome::Ok;
            }
            Ok(Err(e)) => {
                // Handler error — retryable only if the policy says so.
                last_err = Some(e.clone());
                let retryable = retry
                    .as_ref()
                    .map(|r| r.is_retryable(&classify_error(&e)))
                    .unwrap_or(false);
                if !retryable {
                    break;
                }
            }
            Err(_elapsed) => {
                last_err = Some("timeout".to_string());
                let retryable = retry
                    .as_ref()
                    .map(|r| r.is_retryable("timeout"))
                    .unwrap_or(false);
                if !retryable {
                    break;
                }
            }
        }
    }
    StepOutcome::Failed(last_err.unwrap_or_else(|| "unknown".to_string()))
}
