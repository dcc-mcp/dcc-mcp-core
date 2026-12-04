//! [`WorkflowHost`] — coordinator that owns a [`WorkflowExecutor`] plus a
//! registry of in-flight runs, and exposes **synchronous** start / status /
//! cancel entry points suitable for wiring into
//! [`dcc_mcp_actions::dispatcher::ToolDispatcher`] handlers or Python /
//! PyO3 call-sites.
//!
//! # Why a host?
//!
//! The executor itself is transport-agnostic and stateless across runs:
//! every call to [`WorkflowExecutor::run`] returns an independent
//! [`WorkflowRunHandle`]. The MCP tools `workflows_run` /
//! `workflows_get_status` / `workflows_cancel` need a *shared* registry
//! that can be looked up by `workflow_id` across later tool calls. That
//! registry is what [`WorkflowHost`] provides.
//!
//! # Runtime requirements
//!
//! `WorkflowHost::start_sync` requires a running Tokio runtime (it calls
//! [`tokio::spawn`] internally via [`WorkflowExecutor::run`]). Inside
//! `ToolDispatcher::dispatch`, handlers are invoked on whichever thread
//! called `dispatch`; the HTTP server runs them on its Tokio runtime, so
//! the spawn succeeds. Outside a Tokio runtime (pure unit tests), use
//! [`WorkflowHost::start_with_handle`] with an explicit handle.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::executor::{WorkflowExecutor, WorkflowRunHandle};
use crate::spec::{WorkflowSpec, WorkflowStatus};

/// Default maximum number of runs retained in [`WorkflowRegistry`] before
/// LRU eviction of terminal runs triggers.
pub const DEFAULT_MAX_RUNS: usize = 1024;

/// Default time-to-live for terminal runs in [`WorkflowRegistry`] after
/// reaching a terminal [`WorkflowStatus`].
pub const DEFAULT_TERMINAL_TTL: Duration = Duration::from_secs(3600);

/// Snapshot of a single recorded run.
#[derive(Debug, Clone)]
pub struct RunSnapshot {
    /// Runtime workflow id.
    pub workflow_id: Uuid,
    /// Root job id for the outer workflow.
    pub root_job_id: Uuid,
    /// Last-known terminal status, if the run has completed.
    pub terminal_status: Option<WorkflowStatus>,
}

/// Internal record for a tracked run.
#[derive(Debug)]
struct RunRecord {
    workflow_id: Uuid,
    root_job_id: Uuid,
    cancel_token: tokio_util::sync::CancellationToken,
    terminal: Arc<Mutex<Option<(WorkflowStatus, Instant)>>>,
    last_access: AtomicU64,
}

#[derive(Debug)]
struct RegistryInner {
    runs: HashMap<Uuid, Arc<RunRecord>>,
    max_runs: usize,
    terminal_ttl: Duration,
    access_seq: u64,
}

fn evict_expired_locked(inner: &mut RegistryInner, now: Instant) {
    let ttl = inner.terminal_ttl;
    inner.runs.retain(|_, rec| {
        let term = rec.terminal.lock();
        match *term {
            None => true,
            Some((_, finished_at)) => now.saturating_duration_since(finished_at) < ttl,
        }
    });
}

fn evict_overflow_locked(inner: &mut RegistryInner) {
    while inner.runs.len() > inner.max_runs {
        let lru_id = inner
            .runs
            .iter()
            .filter(|(_, rec)| rec.terminal.lock().is_some())
            .min_by_key(|(_, rec)| rec.last_access.load(Ordering::Relaxed))
            .map(|(id, _)| *id);
        match lru_id {
            Some(id) => {
                inner.runs.remove(&id);
            }
            None => break,
        }
    }
}

fn evict_locked(inner: &mut RegistryInner, now: Instant) {
    evict_expired_locked(inner, now);
    evict_overflow_locked(inner);
}

/// Shared registry of active and recently-finished workflow runs coordinated
/// by [`WorkflowHost`].
///
/// Retains all active runs unconditionally and bounds terminal runs via both a
/// completion TTL ([`DEFAULT_TERMINAL_TTL`]) and an LRU capacity cap
/// ([`DEFAULT_MAX_RUNS`]).
#[derive(Debug, Clone)]
pub struct WorkflowRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

impl Default for WorkflowRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkflowRegistry {
    /// Create an empty registry with [`DEFAULT_MAX_RUNS`] and [`DEFAULT_TERMINAL_TTL`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_RUNS, DEFAULT_TERMINAL_TTL)
    }

    /// Create an empty registry with custom `max_runs` and `terminal_ttl` limits.
    ///
    /// Active (non-terminal) runs are never evicted even when `len() > max_runs`.
    #[must_use]
    pub fn with_limits(max_runs: usize, terminal_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RegistryInner {
                runs: HashMap::new(),
                max_runs,
                terminal_ttl,
                access_seq: 0,
            })),
        }
    }

    /// Prune expired terminal runs and evict LRU terminal runs exceeding `max_runs`.
    ///
    /// Returns the number of entries removed.
    pub fn prune_expired(&self) -> usize {
        let mut inner = self.inner.lock();
        let before = inner.runs.len();
        evict_locked(&mut inner, Instant::now());
        before.saturating_sub(inner.runs.len())
    }

    fn insert(&self, record: Arc<RunRecord>) {
        let mut inner = self.inner.lock();
        let now = Instant::now();
        evict_expired_locked(&mut inner, now);
        inner.access_seq = inner.access_seq.saturating_add(1);
        record
            .last_access
            .store(inner.access_seq, Ordering::Relaxed);
        inner.runs.insert(record.workflow_id, record);
        evict_overflow_locked(&mut inner);
    }

    fn get(&self, id: &Uuid) -> Option<Arc<RunRecord>> {
        let mut inner = self.inner.lock();
        evict_locked(&mut inner, Instant::now());
        let rec = inner.runs.get(id).cloned()?;
        inner.access_seq = inner.access_seq.saturating_add(1);
        rec.last_access.store(inner.access_seq, Ordering::Relaxed);
        Some(rec)
    }

    /// Number of tracked runs (running + non-expired terminal).
    pub fn len(&self) -> usize {
        let mut inner = self.inner.lock();
        evict_locked(&mut inner, Instant::now());
        inner.runs.len()
    }

    /// Whether no runs are currently tracked.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Snapshot every tracked run's status.
    pub fn snapshots(&self) -> Vec<RunSnapshot> {
        let mut inner = self.inner.lock();
        evict_locked(&mut inner, Instant::now());
        inner
            .runs
            .values()
            .map(|r| RunSnapshot {
                workflow_id: r.workflow_id,
                root_job_id: r.root_job_id,
                terminal_status: r.terminal.lock().map(|(s, _)| s),
            })
            .collect()
    }

    /// Raw number of stored records, including terminal ones pending eviction.
    ///
    /// Unlike [`Self::len`] and [`Self::snapshots`], this does **not** run
    /// TTL/LRU eviction, so tests can observe whether `track()` really prunes
    /// on the terminal transition instead of merely deferring cleanup to the
    /// next reader call.
    #[cfg(test)]
    fn raw_len(&self) -> usize {
        self.inner.lock().runs.len()
    }
}

/// Coordinator that owns a [`WorkflowExecutor`] plus a [`WorkflowRegistry`].
///
/// Cheap to clone — the underlying executor and registry are `Arc`-wrapped.
#[derive(Debug, Clone)]
pub struct WorkflowHost {
    executor: Arc<WorkflowExecutor>,
    registry: WorkflowRegistry,
}

impl WorkflowHost {
    /// Construct a host around an existing executor.
    #[must_use]
    pub fn new(executor: WorkflowExecutor) -> Self {
        Self::with_registry(executor, WorkflowRegistry::new())
    }

    /// Construct a host around an existing executor and custom run registry.
    #[must_use]
    pub fn with_registry(executor: WorkflowExecutor, registry: WorkflowRegistry) -> Self {
        Self {
            executor: Arc::new(executor),
            registry,
        }
    }

    /// Access the underlying executor.
    #[must_use]
    pub fn executor(&self) -> Arc<WorkflowExecutor> {
        Arc::clone(&self.executor)
    }

    /// Access the run registry.
    #[must_use]
    pub fn registry(&self) -> WorkflowRegistry {
        self.registry.clone()
    }

    /// Kick off a workflow on the **ambient** Tokio runtime.
    ///
    /// Returns `(workflow_id, root_job_id)`. The caller can poll status
    /// via [`Self::status`] or cancel via [`Self::cancel`].
    pub fn start(
        &self,
        spec: WorkflowSpec,
        inputs: Value,
        parent_job_id: Option<Uuid>,
    ) -> Result<(Uuid, Uuid), crate::error::WorkflowError> {
        let handle = self.executor.run(spec, inputs, parent_job_id)?;
        Ok(self.track(handle))
    }

    /// Kick off a workflow on a specific Tokio runtime handle. Useful when
    /// the caller is not itself on a runtime worker.
    pub fn start_with_handle(
        &self,
        rt: &Handle,
        spec: WorkflowSpec,
        inputs: Value,
        parent_job_id: Option<Uuid>,
    ) -> Result<(Uuid, Uuid), crate::error::WorkflowError> {
        let executor = Arc::clone(&self.executor);
        let _guard = rt.enter();
        let handle = executor.run(spec, inputs, parent_job_id)?;
        Ok(self.track(handle))
    }

    fn track(&self, handle: WorkflowRunHandle) -> (Uuid, Uuid) {
        let WorkflowRunHandle {
            workflow_id,
            root_job_id,
            cancel_token,
            join,
        } = handle;
        let terminal: Arc<Mutex<Option<(WorkflowStatus, Instant)>>> = Arc::new(Mutex::new(None));
        let terminal_clone = Arc::clone(&terminal);
        let registry_clone = self.registry.clone();
        // The original handle's JoinHandle is moved into a background task
        // so callers don't have to .await it. When the task resolves we
        // record the final status for later `get_status` calls and prune the
        // registry immediately. Without this eager prune, fire-and-forget
        // batches leave terminal records bounded only by the next status read.
        tokio::spawn(async move {
            let status = join.await.unwrap_or(WorkflowStatus::Failed);
            *terminal_clone.lock() = Some((status, Instant::now()));
            registry_clone.prune_expired();
        });
        let record = Arc::new(RunRecord {
            workflow_id,
            root_job_id,
            cancel_token,
            terminal,
            last_access: AtomicU64::new(0),
        });
        self.registry.insert(Arc::clone(&record));
        (workflow_id, root_job_id)
    }

    /// Cancel a tracked workflow. Returns `false` if the id is unknown.
    pub fn cancel(&self, workflow_id: Uuid) -> bool {
        if let Some(rec) = self.registry.get(&workflow_id) {
            rec.cancel_token.cancel();
            true
        } else {
            false
        }
    }

    /// Fetch the current snapshot for `workflow_id`.
    pub fn status(&self, workflow_id: Uuid) -> Option<RunSnapshot> {
        self.registry.get(&workflow_id).map(|r| RunSnapshot {
            workflow_id: r.workflow_id,
            root_job_id: r.root_job_id,
            terminal_status: r.terminal.lock().map(|(s, _)| s),
        })
    }

    /// Resume a previously-persisted workflow run from storage.
    /// Available only when the executor was built with a
    /// `WorkflowStorage` and the `job-persist-sqlite` feature is on.
    #[cfg(feature = "job-persist-sqlite")]
    pub fn resume(
        &self,
        workflow_id: Uuid,
        opts: crate::executor::resume::ResumeOptions,
    ) -> Result<(Uuid, Uuid), crate::error::WorkflowResumeError> {
        let handle = self.executor.resume(workflow_id, opts)?;
        Ok(self.track(handle))
    }
}

// ── Structured handler outputs ───────────────────────────────────────────

/// Handler for the `workflows_run` MCP tool.
///
/// Accepts `{ spec: <WorkflowSpec YAML string>, inputs?: <object> }` or
/// `{ spec: <WorkflowSpec JSON object>, inputs?: <object> }` and returns
/// `{ workflow_id, root_job_id, status: "pending" }` on success.
pub fn run_handler(host: &WorkflowHost, args: Value) -> Result<Value, String> {
    let spec = parse_spec_arg(&args)?;
    let inputs = args.get("inputs").cloned().unwrap_or_else(|| json!({}));
    let parent = args
        .get("parent_job_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());
    let (workflow_id, root_job_id) = host
        .start(spec, inputs, parent)
        .map_err(|e| format!("workflow start failed: {e}"))?;
    Ok(json!({
        "workflow_id": workflow_id.to_string(),
        "root_job_id": root_job_id.to_string(),
        "status": WorkflowStatus::Pending.as_str(),
    }))
}

/// Handler for the `workflows_get_status` MCP tool.
pub fn get_status_handler(host: &WorkflowHost, args: Value) -> Result<Value, String> {
    let id = parse_workflow_id(&args)?;
    match host.status(id) {
        None => Err(format!("no workflow run tracked for id={id}")),
        Some(snap) => {
            let status = snap
                .terminal_status
                .map(|s| s.as_str())
                .unwrap_or_else(|| WorkflowStatus::Running.as_str());
            Ok(json!({
                "workflow_id": snap.workflow_id.to_string(),
                "root_job_id": snap.root_job_id.to_string(),
                "status": status,
                "terminal": snap.terminal_status.is_some(),
            }))
        }
    }
}

/// Handler for the `workflows_cancel` MCP tool.
pub fn cancel_handler(host: &WorkflowHost, args: Value) -> Result<Value, String> {
    let id = parse_workflow_id(&args)?;
    let cancelled = host.cancel(id);
    Ok(json!({
        "workflow_id": id.to_string(),
        "cancelled": cancelled,
    }))
}

/// Handler for the `workflows_resume` MCP tool (issue #565).
///
/// Accepts `{ workflow_id, force_steps?, expected_spec_hash?, strict? }`
/// and returns `{ workflow_id, root_job_id, status, resumed: true,
/// preloaded_steps: [...] }` on success. Any error from
/// [`crate::error::WorkflowResumeError`] is rendered as a string.
#[cfg(feature = "job-persist-sqlite")]
pub fn resume_handler(host: &WorkflowHost, args: Value) -> Result<Value, String> {
    let id = parse_workflow_id(&args)?;
    let force_steps: Vec<String> = args
        .get("force_steps")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let expected_spec_hash = args
        .get("expected_spec_hash")
        .and_then(Value::as_str)
        .map(str::to_string);
    let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
    let opts = crate::executor::resume::ResumeOptions {
        force_steps: force_steps.clone(),
        expected_spec_hash,
        strict,
    };
    let (workflow_id, root_job_id) = host
        .resume(id, opts)
        .map_err(|e| format!("workflow resume failed: {e}"))?;
    Ok(json!({
        "workflow_id": workflow_id.to_string(),
        "root_job_id": root_job_id.to_string(),
        "status": WorkflowStatus::Pending.as_str(),
        "resumed": true,
        "force_steps": force_steps,
    }))
}

fn parse_spec_arg(args: &Value) -> Result<WorkflowSpec, String> {
    let spec_field = args
        .get("spec")
        .ok_or_else(|| "missing required field: spec".to_string())?;
    match spec_field {
        Value::String(s) => WorkflowSpec::from_yaml(s).map_err(|e| e.to_string()),
        Value::Object(_) => {
            let yaml = serde_yaml_ng::to_string(spec_field).map_err(|e| e.to_string())?;
            WorkflowSpec::from_yaml(&yaml).map_err(|e| e.to_string())
        }
        other => Err(format!(
            "spec must be a YAML string or JSON object, got {}",
            type_name(other)
        )),
    }
}

fn parse_workflow_id(args: &Value) -> Result<Uuid, String> {
    let raw = args
        .get("workflow_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing required string field: workflow_id".to_string())?;
    Uuid::parse_str(raw).map_err(|e| format!("invalid workflow_id: {e}"))
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::callers::test_support::MockToolCaller;
    use crate::executor::WorkflowExecutor;

    fn host_with_echo() -> WorkflowHost {
        let caller = Arc::new(MockToolCaller::new());
        caller.add("scene_echo", Ok);
        let executor = WorkflowExecutor::builder().tool_caller(caller).build();
        WorkflowHost::new(executor)
    }

    const YAML: &str = r#"
name: host-test
description: ""
inputs: {}
steps:
  - id: s1
    tool: scene_echo
    args:
      hello: world
"#;

    #[tokio::test]
    async fn start_tracks_run_and_status_transitions_to_terminal() {
        let host = host_with_echo();
        let out = run_handler(
            &host,
            json!({
                "spec": YAML,
                "inputs": {},
            }),
        )
        .unwrap();

        let wid = out["workflow_id"].as_str().unwrap().to_string();
        assert_eq!(out["status"], "pending");
        assert_eq!(host.registry().len(), 1);

        // Drive the spawned task to completion.
        for _ in 0..20 {
            let status = get_status_handler(&host, json!({"workflow_id": wid})).unwrap();
            if status["terminal"].as_bool() == Some(true) {
                assert_eq!(status["status"], "completed");
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("workflow never reached terminal state");
    }

    #[tokio::test]
    async fn cancel_handler_flips_token() {
        let host = host_with_echo();
        let out = run_handler(
            &host,
            json!({
                "spec": YAML,
                "inputs": {},
            }),
        )
        .unwrap();
        let wid = out["workflow_id"].as_str().unwrap();
        let cancelled = cancel_handler(&host, json!({"workflow_id": wid})).unwrap();
        assert_eq!(cancelled["cancelled"], true);
    }

    #[tokio::test]
    async fn cancel_handler_unknown_id_returns_false() {
        let host = host_with_echo();
        let fake = Uuid::new_v4().to_string();
        let out = cancel_handler(&host, json!({"workflow_id": fake})).unwrap();
        assert_eq!(out["cancelled"], false);
    }

    #[test]
    fn run_handler_rejects_missing_spec() {
        let host = host_with_echo();
        let err = run_handler(&host, json!({"inputs": {}})).unwrap_err();
        assert!(err.contains("spec"));
    }

    #[test]
    fn get_status_rejects_invalid_uuid() {
        let host = host_with_echo();
        let err = get_status_handler(&host, json!({"workflow_id": "not-a-uuid"})).unwrap_err();
        assert!(err.contains("invalid workflow_id"));
    }

    #[tokio::test]
    async fn run_handler_accepts_json_object_spec() {
        let host = host_with_echo();
        let spec_obj = json!({
            "name": "json-spec",
            "description": "",
            "inputs": {},
            "steps": [
                {"id": "s1", "tool": "scene_echo", "args": {"k": "v"}},
            ],
        });
        let out = run_handler(&host, json!({"spec": spec_obj, "inputs": {}})).unwrap();
        assert_eq!(out["status"], "pending");
    }

    async fn wait_until_terminal(host: &WorkflowHost, wid: Uuid) {
        for _ in 0..100 {
            if let Some(snap) = host.status(wid)
                && snap.terminal_status.is_some()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("workflow {wid} never reached terminal state");
    }

    #[tokio::test]
    async fn fire_and_forget_runs_prune_without_status_polling() {
        // Regression: track() must prune on the terminal transition, not only
        // lazily on the next reader call. Observation uses `raw_len()`, which
        // deliberately performs no TTL/LRU eviction, so the only way the
        // registry can shrink here is the eager prune in the tracker task.
        // Public `len()`/`snapshots()` cannot serve as observers: both evict.
        let caller = Arc::new(MockToolCaller::new());
        caller.add("maya__snapshot", Ok);
        let executor = WorkflowExecutor::builder().tool_caller(caller).build();
        let max_runs = 4;
        let registry = WorkflowRegistry::with_limits(max_runs, Duration::from_secs(60));
        let host = WorkflowHost::with_registry(executor, registry);
        let spec = WorkflowSpec::from_yaml(
            "name: fire-forget\nsteps:\n  - id: s1\n    tool: maya__snapshot\n",
        )
        .unwrap();

        // Start many more runs than max_runs without ever calling status/len.
        for i in 0..(max_runs * 3) {
            host.start(spec.clone(), json!({"i": i}), None).unwrap();
        }

        // Wait only for the fire-and-forget tracker tasks to settle. No status
        // polling and no pruning read — raw_len() sees the stored records as-is,
        // so an eager prune in track() is the only way they can be bounded here.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = host.registry().raw_len();
            if stored <= max_runs {
                assert_eq!(stored, max_runs);
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "tracker prune did not bound registry: {stored} records"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn registry_evicts_terminal_runs_beyond_max_runs_lru() {
        let caller = Arc::new(MockToolCaller::new());
        caller.add("maya__export_fbx", Ok);
        caller.add("blender__import_fbx", Ok);
        let executor = WorkflowExecutor::builder().tool_caller(caller).build();
        let registry = WorkflowRegistry::with_limits(3, Duration::from_secs(60));
        let host = WorkflowHost::with_registry(executor, registry);

        let maya_spec = WorkflowSpec::from_yaml(
            "name: maya-run\nsteps:\n  - id: s1\n    tool: maya__export_fbx\n",
        )
        .unwrap();
        let blender_spec = WorkflowSpec::from_yaml(
            "name: blender-run\nsteps:\n  - id: s1\n    tool: blender__import_fbx\n",
        )
        .unwrap();

        let mut ids = Vec::new();
        for i in 0..3 {
            let spec = if i % 2 == 0 {
                maya_spec.clone()
            } else {
                blender_spec.clone()
            };
            let (wid, _) = host.start(spec, json!({"i": i}), None).unwrap();
            wait_until_terminal(&host, wid).await;
            ids.push(wid);
        }
        assert_eq!(host.registry().len(), 3);

        // Touch ids[0] so ids[1] becomes the least recently used terminal run.
        assert!(host.status(ids[0]).is_some());

        let (wid3, _) = host
            .start(maya_spec.clone(), json!({"i": 3}), None)
            .unwrap();
        wait_until_terminal(&host, wid3).await;
        assert_eq!(host.registry().len(), 3);
        assert!(
            host.status(ids[0]).is_some(),
            "MRU-touched run #0 should survive"
        );
        assert!(
            host.status(ids[1]).is_none(),
            "LRU run #1 should be evicted"
        );

        let (wid4, _) = host.start(blender_spec, json!({"i": 4}), None).unwrap();
        wait_until_terminal(&host, wid4).await;
        assert_eq!(host.registry().len(), 3);
        assert!(
            host.status(ids[2]).is_none(),
            "LRU run #2 should be evicted"
        );
    }

    #[tokio::test]
    async fn registry_evicts_expired_terminal_runs_by_ttl_and_keeps_active() {
        use crate::callers::{CallFuture, ToolCaller};
        use tokio::sync::Notify;

        struct GateCaller(Arc<Notify>);
        impl ToolCaller for GateCaller {
            fn call<'a>(
                &'a self,
                tool_name: &'a str,
                _args: Value,
                cancel: tokio_util::sync::CancellationToken,
            ) -> CallFuture<'a> {
                let notify = Arc::clone(&self.0);
                let is_block = tool_name == "unreal__wait_cook";
                Box::pin(async move {
                    if is_block {
                        tokio::select! {
                            _ = cancel.cancelled() => Err("cancelled".to_string()),
                            _ = notify.notified() => Ok(json!({"cooked": true})),
                        }
                    } else {
                        Ok(json!({"done": true}))
                    }
                })
            }
        }

        let gate = Arc::new(Notify::new());
        let executor = WorkflowExecutor::builder()
            .tool_caller(Arc::new(GateCaller(Arc::clone(&gate))))
            .build();
        let registry = WorkflowRegistry::with_limits(10, Duration::from_millis(200));
        let host = WorkflowHost::with_registry(executor, registry);

        let active_spec = WorkflowSpec::from_yaml(
            "name: active-unreal\nsteps:\n  - id: wait\n    tool: unreal__wait_cook\n",
        )
        .unwrap();
        let fast_spec = WorkflowSpec::from_yaml(
            "name: fast-maya\nsteps:\n  - id: go\n    tool: maya__snapshot\n",
        )
        .unwrap();

        let (active_id, _) = host.start(active_spec, json!({}), None).unwrap();
        let (fast_id_1, _) = host.start(fast_spec.clone(), json!({}), None).unwrap();
        wait_until_terminal(&host, fast_id_1).await;
        let (fast_id_2, _) = host.start(fast_spec, json!({}), None).unwrap();
        wait_until_terminal(&host, fast_id_2).await;
        assert_eq!(host.registry().len(), 3);

        tokio::time::sleep(Duration::from_millis(250)).await;
        let pruned = host.registry().prune_expired();
        assert_eq!(pruned, 2);
        assert_eq!(host.registry().len(), 1);
        assert!(
            host.status(active_id).is_some(),
            "active run must never be evicted by TTL or max_runs"
        );
        assert!(host.status(fast_id_1).is_none());
        assert!(host.status(fast_id_2).is_none());

        gate.notify_waiters();
        wait_until_terminal(&host, active_id).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn registry_concurrent_host_starts_stay_bounded() {
        let caller = Arc::new(MockToolCaller::new());
        caller.add("maya__export", Ok);
        caller.add("blender__render", Ok);
        let executor = WorkflowExecutor::builder()
            .tool_caller(Arc::clone(&caller) as Arc<dyn crate::callers::ToolCaller>)
            .build();
        let registry = WorkflowRegistry::with_limits(8, Duration::from_secs(60));
        let host = Arc::new(WorkflowHost::with_registry(executor, registry));

        let mut tasks = Vec::new();
        for i in 0..32 {
            let h = Arc::clone(&host);
            let tool = if i % 2 == 0 {
                "maya__export"
            } else {
                "blender__render"
            };
            tasks.push(tokio::spawn(async move {
                let spec = WorkflowSpec::from_yaml(&format!(
                    "name: conc-{i}\nsteps:\n  - id: s1\n    tool: {tool}\n"
                ))
                .unwrap();
                let (wid, _) = h.start(spec, json!({"i": i}), None).unwrap();
                for _ in 0..100 {
                    match h.status(wid) {
                        None => return, // already completed and evicted by LRU
                        Some(snap) if snap.terminal_status.is_some() => return,
                        Some(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                    }
                }
                panic!("workflow {wid} remained non-terminal");
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        // Wait briefly for any final track() closure to record terminal status and settle.
        for _ in 0..50 {
            if host.registry().len() <= 8
                && host
                    .registry()
                    .snapshots()
                    .iter()
                    .all(|s| s.terminal_status.is_some())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            caller.call_count("maya__export") + caller.call_count("blender__render"),
            32
        );
        assert!(
            host.registry().len() <= 8,
            "expected registry len <= 8 after terminal completion, got {}",
            host.registry().len()
        );
    }
}
