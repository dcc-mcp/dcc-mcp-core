//! Sandbox execution context — the runtime state for one sandboxed session.
//!
//! A [`SandboxContext`] bundles a [`SandboxPolicy`], an [`AuditLog`], and a
//! mutable action counter.  It is the single entry point that higher-level
//! code (MCP server, test harness, Python bindings) should interact with.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use serde_json::Value;
use tracing::{debug, warn};

use crate::audit::{AuditEntry, AuditLog, AuditOutcome};
use crate::error::SandboxError;
use crate::policy::SandboxPolicy;
use crate::validator::InputValidator;

// ── ExecutionResult ───────────────────────────────────────────────────────────

/// The result of executing an action within the sandbox.
#[derive(Debug, Clone)]
pub struct ExecutionResult {
    /// The raw JSON value returned by the action handler, if any.
    pub value: Option<Value>,
    /// Wall-clock duration of the execution.
    pub duration: Duration,
}

// ── ActionHandler ─────────────────────────────────────────────────────────────

/// A synchronous action handler callable by the sandbox.
///
/// The handler receives the validated parameter map and should return
/// either a JSON `Value` or a [`SandboxError`].
pub type ActionHandler =
    Box<dyn Fn(&serde_json::Map<String, Value>) -> Result<Value, SandboxError> + Send + Sync>;

// ── SandboxContext ────────────────────────────────────────────────────────────

/// Runtime sandbox context for a single session.
///
/// # Example
/// ```rust,no_run
/// use dcc_mcp_sandbox::{SandboxContext, SandboxPolicy};
/// use serde_json::json;
///
/// let policy = SandboxPolicy::builder()
///     .allow_actions(["get_scene_info"])
///     .build();
/// let mut ctx = SandboxContext::new(policy);
///
/// let result = ctx.execute("get_scene_info", &json!({}), None, None);
/// ```
pub struct SandboxContext {
    policy: SandboxPolicy,
    audit_log: AuditLog,
    /// Lower 32 bits = completed action count; upper 32 bits = in-flight reservations.
    counts: AtomicU64,
    actor: RwLock<Option<String>>,
}

struct InFlightGuard<'a> {
    counts: &'a AtomicU64,
    reserved: bool,
    committed: bool,
}

impl<'a> InFlightGuard<'a> {
    fn acquire(counts: &'a AtomicU64, max_actions: Option<u32>) -> Result<Self, (u32, u32)> {
        if let Some(max) = max_actions {
            loop {
                let cur = counts.load(Ordering::Acquire);
                let done = (cur & 0xffff_ffff) as u32;
                let inflight = (cur >> 32) as u32;
                let attempted = done.saturating_add(inflight).saturating_add(1);
                if attempted > max {
                    return Err((max, attempted));
                }
                let next = (u64::from(inflight.saturating_add(1)) << 32) | u64::from(done);
                if counts
                    .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return Ok(Self {
                        counts,
                        reserved: true,
                        committed: false,
                    });
                }
            }
        } else {
            Ok(Self {
                counts,
                reserved: false,
                committed: false,
            })
        }
    }

    fn commit(mut self) {
        self.committed = true;
        loop {
            let cur = self.counts.load(Ordering::Acquire);
            let done = (cur & 0xffff_ffff) as u32;
            let inflight = (cur >> 32) as u32;
            let next_inflight = if self.reserved {
                inflight.saturating_sub(1)
            } else {
                inflight
            };
            let next_done = done.saturating_add(1);
            let next = (u64::from(next_inflight) << 32) | u64::from(next_done);
            if self
                .counts
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.reserved && !self.committed {
            self.counts.fetch_sub(1u64 << 32, Ordering::AcqRel);
        }
    }
}

impl SandboxContext {
    /// Create a new context with the given policy.
    pub fn new(policy: SandboxPolicy) -> Self {
        Self {
            policy,
            audit_log: AuditLog::new(),
            counts: AtomicU64::new(0),
            actor: RwLock::new(None),
        }
    }

    /// Attach a caller identity to all subsequent audit entries.
    pub fn with_actor(self, actor: impl Into<String>) -> Self {
        self.set_actor(actor);
        self
    }

    /// Update the caller identity attached to subsequent audit entries without
    /// resetting `action_count` or clearing `audit_log`.
    pub fn set_actor(&self, actor: impl Into<String>) {
        *self.actor.write() = Some(actor.into());
    }

    /// Return a reference to the audit log.
    pub fn audit_log(&self) -> &AuditLog {
        &self.audit_log
    }

    /// Return a reference to the current policy.
    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    /// Return the number of actions executed in this session.
    pub fn action_count(&self) -> u32 {
        (self.counts.load(Ordering::Acquire) & 0xffff_ffff) as u32
    }

    // ── Core execution ────────────────────────────────────────────────────────

    /// Execute `action` with `params` through the full sandbox pipeline.
    ///
    /// Delegates to [`Self::execute_shared`] and requires `&mut self` only for
    /// backwards compatibility with older Rust callers.
    pub fn execute(
        &mut self,
        action: &str,
        params: &Value,
        validator: Option<&InputValidator>,
        handler: Option<&ActionHandler>,
    ) -> Result<ExecutionResult, SandboxError> {
        self.execute_shared(action, params, validator, handler)
    }

    /// Execute `action` with `params` through the full sandbox pipeline using
    /// shared (`&self`) access so re-entrant and concurrent callers can invoke
    /// handlers with zero locks held across `handler(params_map)`.
    ///
    /// 1. Policy check (whitelist, deny list, read-only, action limit)
    /// 2. Optional input validation via `validator`
    /// 3. Optional timeout enforcement via `timeout_override`
    /// 4. Invoke `handler` if provided, or return a default empty result
    /// 5. Emit an [`AuditEntry`] regardless of outcome
    ///
    /// When `handler` is `None` the sandbox only performs policy+validation
    /// checks and returns an empty success result (useful for pre-flight
    /// checks in tests).
    pub fn execute_shared(
        &self,
        action: &str,
        params: &Value,
        validator: Option<&InputValidator>,
        handler: Option<&ActionHandler>,
    ) -> Result<ExecutionResult, SandboxError> {
        let start = Instant::now();
        // Snapshot the actor once, before any handler runs. Handlers may call
        // set_actor() (now &self) synchronously or re-entrantly while the GIL
        // is detached; reading the global actor after the handler returns
        // would audit the *next* caller's identity against this invocation.
        let actor = self.actor.read().clone();

        // ── 1. Action limit check ─────────────────────────────────────────────
        let guard = match InFlightGuard::acquire(&self.counts, self.policy.max_actions) {
            Ok(g) => g,
            Err((limit, attempted)) => {
                let err = SandboxError::ActionLimitExceeded { limit, attempted };
                self.emit_audit(
                    actor,
                    action,
                    params,
                    start.elapsed(),
                    AuditOutcome::Denied {
                        reason: err.to_string(),
                    },
                );
                return Err(err);
            }
        };

        // ── 2. Policy: action whitelist / deny list ───────────────────────────
        if let Err(e) = self.policy.check_action(action) {
            warn!(action, error = %e, "sandbox: action denied by policy");
            self.emit_audit(
                actor,
                action,
                params,
                start.elapsed(),
                AuditOutcome::Denied {
                    reason: e.to_string(),
                },
            );
            return Err(e);
        }

        // ── 3. Input validation ───────────────────────────────────────────────
        if let Some(v) = validator
            && let Err(e) = v.validate_value(params)
        {
            warn!(action, error = %e, "sandbox: input validation failed");
            self.emit_audit(
                actor,
                action,
                params,
                start.elapsed(),
                AuditOutcome::Denied {
                    reason: e.to_string(),
                },
            );
            return Err(e);
        }

        // ── 4. Determine effective timeout ────────────────────────────────────
        let effective_timeout = self.policy.timeout_ms.map(Duration::from_millis);

        // ── 5. Invoke handler ─────────────────────────────────────────────────
        let result = if let Some(h) = handler {
            let params_map = match params {
                Value::Object(m) => m,
                _ => {
                    let e = SandboxError::ValidationFailed {
                        field: "<root>".to_owned(),
                        reason: "params must be a JSON object".to_owned(),
                    };
                    self.emit_audit(
                        actor,
                        action,
                        params,
                        start.elapsed(),
                        AuditOutcome::Denied {
                            reason: e.to_string(),
                        },
                    );
                    return Err(e);
                }
            };

            // Basic timeout: check elapsed time *before* calling the handler.
            // For true async timeout, callers should use tokio::time::timeout
            // around the whole execute() call.
            if let Some(timeout) = effective_timeout
                && start.elapsed() >= timeout
            {
                let err = SandboxError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                };
                self.emit_audit(
                    actor,
                    action,
                    params,
                    start.elapsed(),
                    AuditOutcome::Timeout,
                );
                return Err(err);
            }

            match h(params_map) {
                Ok(v) => v,
                Err(e) => {
                    self.emit_audit(
                        actor,
                        action,
                        params,
                        start.elapsed(),
                        AuditOutcome::Error {
                            message: e.to_string(),
                        },
                    );
                    return Err(e);
                }
            }
        } else {
            Value::Null
        };

        let duration = start.elapsed();
        guard.commit();
        debug!(
            action,
            duration_ms = duration.as_millis(),
            "sandbox: action executed"
        );
        self.emit_audit(actor, action, params, duration, AuditOutcome::Success);

        Ok(ExecutionResult {
            value: Some(result),
            duration,
        })
    }

    // ── Private helpers ───────────────────────────────────────────────────────

    fn emit_audit(
        &self,
        actor: Option<String>,
        action: &str,
        params: &Value,
        duration: Duration,
        outcome: AuditOutcome,
    ) {
        let params_json = serde_json::to_string(params).unwrap_or_else(|_| "{}".to_owned());
        let entry = AuditEntry::new(actor, action, params_json, duration, outcome);
        self.audit_log.record(entry);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::ExecutionMode;
    use serde_json::json;
    use std::sync::Arc;

    fn echo_handler() -> ActionHandler {
        Box::new(|params| Ok(Value::Object(params.clone())))
    }

    fn error_handler() -> ActionHandler {
        Box::new(|_| Err(SandboxError::Internal("intentional test error".to_owned())))
    }

    mod test_happy_path {
        use super::*;

        #[test]
        fn allowed_action_succeeds() {
            let policy = SandboxPolicy::builder().allow_actions(["echo"]).build();
            let mut ctx = SandboxContext::new(policy);
            let result = ctx.execute("echo", &json!({"x": 1}), None, Some(&echo_handler()));
            assert!(result.is_ok());
            assert_eq!(ctx.action_count(), 1);
        }

        #[test]
        fn no_handler_returns_null_success() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            let result = ctx.execute("anything", &json!({}), None, None);
            assert!(result.is_ok());
            assert_eq!(result.unwrap().value, Some(Value::Null));
        }

        #[test]
        fn audit_log_records_success() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            ctx.execute("op", &json!({}), None, None).unwrap();
            assert_eq!(ctx.audit_log().len(), 1);
            assert!(ctx.audit_log().successes().len() == 1);
        }

        #[test]
        fn actor_is_attached_to_audit_entry() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy).with_actor("agent-007");
            ctx.execute("op", &json!({}), None, None).unwrap();
            let entries = ctx.audit_log().entries();
            assert_eq!(entries[0].actor.as_deref(), Some("agent-007"));
        }

        #[test]
        fn actor_change_during_handler_does_not_reassign_callers_audit_entry() {
            // Regression: the actor must be snapshotted at execution start.
            // `set_actor` is &self and handlers can call it re-entrantly; the
            // entry for THIS call must keep the caller that started it.
            let policy = SandboxPolicy::builder().build();
            let ctx = Arc::new(SandboxContext::new(policy).with_actor("caller-a"));
            let ctx_for_handler = Arc::clone(&ctx);
            let handler: ActionHandler = Box::new(move |_| {
                ctx_for_handler.set_actor("caller-b");
                Ok(Value::Null)
            });
            ctx.execute_shared("op", &json!({}), None, Some(&handler))
                .unwrap();
            let entries = ctx.audit_log().entries();
            assert_eq!(entries.len(), 1);
            assert_eq!(
                entries[0].actor.as_deref(),
                Some("caller-a"),
                "audit must use the actor captured at execution start"
            );
        }
    }

    mod test_policy_enforcement {
        use super::*;

        #[test]
        fn denied_action_returns_error() {
            let policy = SandboxPolicy::builder().allow_actions(["safe_op"]).build();
            let mut ctx = SandboxContext::new(policy);
            let err = ctx
                .execute("dangerous_op", &json!({}), None, None)
                .unwrap_err();
            assert!(matches!(err, SandboxError::ActionNotAllowed { .. }));
            assert_eq!(ctx.audit_log().denials().len(), 1);
        }

        #[test]
        fn explicitly_denied_action_blocked() {
            let policy = SandboxPolicy::builder().deny_actions(["rm_all"]).build();
            let mut ctx = SandboxContext::new(policy);
            assert!(matches!(
                ctx.execute("rm_all", &json!({}), None, None),
                Err(SandboxError::ActionNotAllowed { .. })
            ));
        }

        #[test]
        fn action_limit_exceeded_returns_error() {
            let policy = SandboxPolicy::builder().max_actions(2).build();
            let mut ctx = SandboxContext::new(policy);
            assert!(ctx.execute("op", &json!({}), None, None).is_ok());
            assert!(ctx.execute("op", &json!({}), None, None).is_ok());
            // Third call should fail
            assert!(matches!(
                ctx.execute("op", &json!({}), None, None),
                Err(SandboxError::ActionLimitExceeded { .. })
            ));
        }

        #[test]
        fn read_only_mode_blocks_write_via_policy() {
            let policy = SandboxPolicy::builder()
                .mode(ExecutionMode::ReadOnly)
                .build();
            // check_write is a separate helper; verify via policy directly
            assert!(matches!(
                policy.check_write("create_mesh"),
                Err(SandboxError::ReadOnlyViolation { .. })
            ));
        }
    }

    mod test_handler_errors {
        use super::*;

        #[test]
        fn handler_error_is_recorded_in_audit_log() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            let result = ctx.execute("op", &json!({}), None, Some(&error_handler()));
            assert!(result.is_err());
            let entries = ctx.audit_log().entries();
            assert_eq!(entries.len(), 1);
            assert!(matches!(entries[0].outcome, AuditOutcome::Error { .. }));
        }

        #[test]
        fn action_count_not_incremented_on_error() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            let _ = ctx.execute("op", &json!({}), None, Some(&error_handler()));
            assert_eq!(ctx.action_count(), 0);
        }
    }

    mod test_validation_integration {
        use super::*;
        use crate::validator::{FieldSchema, InputValidator, ValidationRule};

        #[test]
        fn validation_failure_blocks_execution() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            let validator = InputValidator::new()
                .register("name", FieldSchema::new().rule(ValidationRule::Required));
            // Missing required "name" field
            let result = ctx.execute("op", &json!({"other": 1}), Some(&validator), None);
            assert!(matches!(result, Err(SandboxError::ValidationFailed { .. })));
        }

        #[test]
        fn valid_params_proceed_to_handler() {
            let policy = SandboxPolicy::builder().build();
            let mut ctx = SandboxContext::new(policy);
            let validator = InputValidator::new().register(
                "name",
                FieldSchema::new()
                    .rule(ValidationRule::Required)
                    .rule(ValidationRule::IsString),
            );
            let result = ctx.execute(
                "op",
                &json!({"name": "sphere"}),
                Some(&validator),
                Some(&echo_handler()),
            );
            assert!(result.is_ok());
        }
    }

    mod test_shared_concurrency {
        use super::*;
        use std::sync::Arc;

        #[test]
        fn execute_shared_concurrent_threads_and_actor_updates() {
            let policy = SandboxPolicy::builder()
                .allow_actions(["maya__create_sphere", "blender__render", "unreal__cook"])
                .build();
            let ctx = Arc::new(SandboxContext::new(policy).with_actor("initial-agent"));

            let mut handles = Vec::new();
            for tid in 0..8 {
                let c = Arc::clone(&ctx);
                handles.push(std::thread::spawn(move || {
                    let handler: ActionHandler =
                        Box::new(|params| Ok(Value::Object(params.clone())));
                    for i in 0..50 {
                        if i == 25 {
                            c.set_actor(format!("agent-{tid}"));
                        }
                        let action = match (tid + i) % 3 {
                            0 => "maya__create_sphere",
                            1 => "blender__render",
                            _ => "unreal__cook",
                        };
                        let res = c
                            .execute_shared(
                                action,
                                &json!({"tid": tid, "i": i}),
                                None,
                                Some(&handler),
                            )
                            .unwrap();
                        assert!(res.value.is_some());
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            assert_eq!(ctx.action_count(), 400);
            assert_eq!(ctx.audit_log().len(), 400);
        }

        #[test]
        fn execute_shared_enforces_max_actions_under_concurrent_load() {
            let policy = SandboxPolicy::builder()
                .allow_actions(["maya__export"])
                .max_actions(10)
                .build();
            let ctx = Arc::new(SandboxContext::new(policy));
            let handler: Arc<ActionHandler> = Arc::new(Box::new(|_| {
                std::thread::sleep(Duration::from_millis(2));
                Ok(json!({"ok": true}))
            }));

            let mut handles = Vec::new();
            for _ in 0..16 {
                let c = Arc::clone(&ctx);
                let h = Arc::clone(&handler);
                handles.push(std::thread::spawn(move || {
                    c.execute_shared("maya__export", &json!({}), None, Some(h.as_ref()))
                        .is_ok()
                }));
            }
            let successes: usize = handles
                .into_iter()
                .map(|h| usize::from(h.join().unwrap()))
                .sum();
            assert_eq!(successes, 10);
            assert_eq!(ctx.action_count(), 10);
        }
    }
}
