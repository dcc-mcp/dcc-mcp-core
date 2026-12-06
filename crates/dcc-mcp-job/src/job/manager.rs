//! The `JobManager` registry.
//!
//! See [`crate::job`] for the module-level overview and state diagram.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};
use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::debug;

use super::gc::{GcSignal, GcWorker, JobGcConfig, decrement_terminal_count};
use super::types::{Job, JobEvent, JobOutputTarget, JobProgress, JobStatus, JobSubscriber};
use super::{
    JobPersistenceStatus,
    persistence::{PERSISTENCE_SHUTDOWN_TIMEOUT, PersistenceCircuit, PersistenceWriter},
};

pub(super) struct JobManagerInner {
    pub(super) jobs: DashMap<String, Arc<RwLock<Job>>>,
    /// Subscribers invoked on every status transition. See [`JobManager::subscribe`].
    subscribers: RwLock<Vec<JobSubscriber>>,
    /// Optional persistence backend (issue #328). When `Some`, every
    /// mutation is submitted to the owned persistence worker so the next
    /// process incarnation can see and mark-interrupted in-flight jobs.
    storage: Option<Arc<dyn crate::job_storage::JobStorage>>,
    pub(super) persistence: Arc<Mutex<PersistenceCircuit>>,
    pub(super) persistence_writer: Option<PersistenceWriter>,
    pub(super) gc_config: JobGcConfig,
    pub(super) terminal_count: AtomicUsize,
    pub(super) gc_signal: Arc<GcSignal>,
}

impl JobManagerInner {
    pub(super) fn list_handles(&self) -> Vec<Arc<RwLock<Job>>> {
        self.jobs.iter().map(|e| Arc::clone(e.value())).collect()
    }

    pub(super) fn persistence_status(&self) -> JobPersistenceStatus {
        self.persistence.lock().status()
    }
}

/// Thread-safe registry of [`Job`]s.
pub struct JobManager {
    inner: Arc<JobManagerInner>,
    gc_worker: Mutex<Option<GcWorker>>,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for JobManager {
    fn drop(&mut self) {
        self.shutdown_gc(PERSISTENCE_SHUTDOWN_TIMEOUT);
    }
}

impl std::fmt::Debug for JobManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobManager")
            .field("jobs", &self.inner.jobs.len())
            .field("subscribers", &self.inner.subscribers.read().len())
            .field("has_storage", &self.inner.storage.is_some())
            .field("persistence", &self.persistence_status())
            .field("gc_config", &self.inner.gc_config)
            .finish()
    }
}

impl JobManager {
    /// Create an empty manager with no persistence backend and default auto-GC.
    pub fn new() -> Self {
        Self::with_gc_config(JobGcConfig::default())
    }

    /// Create an empty manager with no persistence backend and custom auto-GC.
    pub fn with_gc_config(gc_config: JobGcConfig) -> Self {
        Self {
            inner: Arc::new(JobManagerInner {
                jobs: DashMap::new(),
                subscribers: RwLock::new(Vec::new()),
                storage: None,
                persistence: Arc::new(Mutex::new(PersistenceCircuit::default())),
                persistence_writer: None,
                gc_config,
                terminal_count: AtomicUsize::new(0),
                gc_signal: Arc::new(GcSignal::default()),
            }),
            gc_worker: Mutex::new(None),
        }
    }

    /// Create a manager that writes every mutation through to `storage`
    /// (issue #328).
    ///
    /// This constructor waits for each serialized worker transaction before
    /// returning from a mutation. It does NOT perform recovery automatically — call
    /// [`Self::recover_from_storage`] once after construction if the
    /// backend may already contain rows from a previous process.
    pub fn with_storage(storage: Arc<dyn crate::job_storage::JobStorage>) -> Self {
        Self::with_storage_and_gc_config(storage, true, JobGcConfig::default())
    }

    /// Create a manager whose storage writes run on a single bounded worker.
    ///
    /// Job mutations enqueue persistence in FIFO order and return without
    /// waiting for backend I/O. HTTP servers use this mode so synchronous
    /// storage drivers cannot starve the request runtime. Drop gives the worker
    /// a bounded shutdown window; a backend call that never returns cannot
    /// block the owning runtime indefinitely.
    pub fn with_offloaded_storage(storage: Arc<dyn crate::job_storage::JobStorage>) -> Self {
        Self::with_storage_and_gc_config(storage, false, JobGcConfig::default())
    }

    /// Create a storage-backed manager with an explicit persistence mode and
    /// automatic GC configuration.
    pub fn with_storage_and_gc_config(
        storage: Arc<dyn crate::job_storage::JobStorage>,
        wait_for_completion: bool,
        gc_config: JobGcConfig,
    ) -> Self {
        let (persistence, persistence_writer) =
            Self::build_persistence_runtime(&storage, wait_for_completion);
        Self {
            inner: Arc::new(JobManagerInner {
                jobs: DashMap::new(),
                subscribers: RwLock::new(Vec::new()),
                storage: Some(storage),
                persistence,
                persistence_writer,
                gc_config,
                terminal_count: AtomicUsize::new(0),
                gc_signal: Arc::new(GcSignal::default()),
            }),
            gc_worker: Mutex::new(None),
        }
    }

    /// Builder: override the automatic GC policy before wrapping in `Arc`.
    #[must_use]
    pub fn with_gc(mut self, gc_config: JobGcConfig) -> Self {
        self.shutdown_gc(PERSISTENCE_SHUTDOWN_TIMEOUT);
        let inner = Arc::get_mut(&mut self.inner)
            .expect("JobManager::with_gc requires exclusive access before sharing");
        inner.gc_config = gc_config;
        inner.gc_signal.reset();
        self
    }

    /// Return the active automatic GC configuration.
    #[must_use]
    pub fn gc_config(&self) -> JobGcConfig {
        self.inner.gc_config
    }

    fn build_persistence_runtime(
        storage: &Arc<dyn crate::job_storage::JobStorage>,
        wait_for_completion: bool,
    ) -> (Arc<Mutex<PersistenceCircuit>>, Option<PersistenceWriter>) {
        let persistence = Arc::new(Mutex::new(PersistenceCircuit::configured()));
        let persistence_writer =
            PersistenceWriter::new(storage.clone(), persistence.clone(), wait_for_completion)
                .map_err(|error| {
                    tracing::error!(error = %error, "failed to start job persistence worker");
                    persistence.lock().disable("worker_unavailable");
                })
                .ok();
        (persistence, persistence_writer)
    }

    /// Attach a storage backend to an existing manager. Intended for
    /// uncommon build-up paths; the primary entry point is
    /// [`Self::with_storage`].
    pub fn set_storage(&mut self, storage: Arc<dyn crate::job_storage::JobStorage>) {
        self.shutdown_gc(PERSISTENCE_SHUTDOWN_TIMEOUT);
        let (persistence, persistence_writer) = Self::build_persistence_runtime(&storage, true);
        let inner = Arc::get_mut(&mut self.inner)
            .expect("JobManager::set_storage requires exclusive access");
        inner.storage = Some(storage);
        inner.persistence = persistence;
        inner.persistence_writer = persistence_writer;
        inner.gc_signal.reset();
    }

    /// Borrow the underlying storage, if any.
    pub fn storage(&self) -> Option<Arc<dyn crate::job_storage::JobStorage>> {
        self.inner.storage.clone()
    }

    /// Return a payload-safe snapshot of persistence health.
    pub fn persistence_status(&self) -> JobPersistenceStatus {
        self.inner.persistence_status()
    }

    /// Stop the background GC worker within `timeout`.
    ///
    /// Callers shutting down an HTTP server should invoke this before
    /// [`Self::shutdown_persistence`] so background GC cannot race backend
    /// lease release.
    pub fn shutdown_gc(&self, timeout: StdDuration) {
        self.inner.gc_signal.request_shutdown();
        if let Some(mut worker) = self.gc_worker.lock().take() {
            worker.shutdown(timeout);
        }
    }

    /// Close process-owned persistence resources before the HTTP server stops.
    ///
    /// Background job tasks may outlive the listener. Disable the circuit
    /// first so they cannot enqueue further writes, then ask the backend to
    /// release any process ownership lease within the bounded window. A
    /// backend may force-close its ownership file when an arbitrary
    /// in-flight call cannot be pre-empted.
    pub fn shutdown_persistence(&self, timeout: StdDuration) -> bool {
        let started = std::time::Instant::now();
        let drained = self
            .inner
            .persistence_writer
            .as_ref()
            .map(|writer| writer.drain(timeout))
            .unwrap_or(true);
        self.inner.persistence.lock().disable("server_shutdown");
        let remaining = timeout.saturating_sub(started.elapsed());
        let released = self
            .inner
            .storage
            .as_ref()
            .map(|storage| {
                if !drained {
                    let _ = storage.force_close();
                    return false;
                }
                let released = storage.shutdown_with_timeout(remaining);
                if !released {
                    let _ = storage.force_close();
                }
                released
            })
            .unwrap_or(true);
        drained && released
    }

    /// Disable persistence after a startup or administrative boundary fails.
    pub fn disable_persistence(&self, error_kind: &str) {
        self.inner.persistence.lock().disable(error_kind);
    }

    /// Disable persistence after a storage operation fails outside the
    /// background writer (for example, startup recovery). The health payload
    /// keeps the same stable category mapping as write failures.
    pub fn disable_persistence_for_storage_error(
        &self,
        error: &crate::job_storage::JobStorageError,
    ) {
        self.inner
            .persistence
            .lock()
            .disable(super::persistence::error_kind(error));
    }

    /// Recover any in-flight rows left over by a previous process
    /// (issue #328). Every row whose status is `Pending` or `Running`
    /// is rewritten to [`JobStatus::Interrupted`] with
    /// `error = "server restart"` and made visible to subscribers so
    /// the `$/dcc.jobUpdated` SSE channel surfaces the transition.
    ///
    /// Terminal rows are left untouched — they remain queryable via
    /// `jobs_get_status` / `jobs_cleanup`.
    ///
    /// Returns the number of rows that were flipped to `Interrupted`.
    pub fn recover_from_storage(&self) -> Result<usize, crate::job_storage::JobStorageError> {
        let storage = match &self.inner.storage {
            Some(s) => Arc::clone(s),
            None => return Ok(0),
        };
        let all = storage.list(crate::job_storage::JobFilter::default())?;
        let mut interrupted = 0usize;
        let now = Utc::now();
        for mut job in all {
            let was_inflight = matches!(job.status, JobStatus::Pending | JobStatus::Running);
            if was_inflight {
                job.status = JobStatus::Interrupted;
                job.error = Some("server restart".to_string());
                job.updated_at = now;
                job.completed_at = Some(now);
                // Persist the new terminal state before we hand the row
                // back out so a second crash does not re-flip it.  A failed
                // retention pass may have opened the circuit; never bypass
                // that decision with a direct storage write during recovery.
                if self.inner.persistence.lock().can_write() {
                    if let Err(error) = storage.put(&job) {
                        self.disable_persistence_for_storage_error(&error);
                        return Err(error);
                    }
                } else {
                    tracing::warn!(job_id = %job.id, "skipping restart recovery write while persistence is disabled");
                }
                interrupted += 1;
            }
            // Rehydrate the in-process map so reads and the next
            // `gc_stale` pass see recovered rows.
            let id = job.id.clone();
            let event = was_inflight.then(|| job.to_event());
            let is_terminal = job.status.is_terminal();
            if is_terminal {
                let _ = self.record_terminal_transition();
            }
            let previous = self.inner.jobs.insert(id, Arc::new(RwLock::new(job)));
            let prev_terminal = previous.is_some_and(|entry| entry.read().status.is_terminal());
            if prev_terminal {
                decrement_terminal_count(&self.inner.terminal_count);
            }
            if let Some(event) = event {
                self.emit_event(event);
            }
        }
        let terminal_count = self.inner.terminal_count.load(Ordering::Acquire);
        if terminal_count > 0 {
            self.maybe_start_and_notify_gc(terminal_count);
        }
        Ok(interrupted)
    }

    fn snapshot_for_persistence(&self, job: &Job) -> Option<Box<Job>> {
        if self.inner.persistence_writer.is_some() && self.inner.persistence.lock().can_write() {
            Some(Box::new(job.clone()))
        } else {
            None
        }
    }

    fn persist_put_owned(&self, job: Box<Job>) {
        if let Some(writer) = &self.inner.persistence_writer {
            writer.put_owned(job);
        }
    }

    fn ensure_gc_worker(&self) {
        if !self.inner.gc_config.is_enabled() || self.inner.gc_signal.is_shutdown() {
            return;
        }
        let mut slot = self.gc_worker.lock();
        if slot.is_some() || self.inner.gc_signal.is_shutdown() {
            return;
        }
        match GcWorker::spawn(
            Arc::downgrade(&self.inner),
            Arc::clone(&self.inner.gc_signal),
            self.inner.gc_config.gc_interval,
        ) {
            Ok(worker) => {
                *slot = Some(worker);
            }
            Err(error) => {
                tracing::error!(error = %error, "failed to start job GC worker");
            }
        }
    }

    fn maybe_start_and_notify_gc(&self, terminal_count: usize) {
        if !self.inner.gc_config.is_enabled() || self.inner.gc_signal.is_shutdown() {
            return;
        }
        self.ensure_gc_worker();
        if self
            .inner
            .gc_config
            .max_terminal_jobs
            .is_some_and(|cap| terminal_count > cap)
        {
            self.inner.gc_signal.notify_wake();
        }
    }

    fn record_terminal_transition(&self) -> usize {
        self.inner.terminal_count.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Register a subscriber invoked on every status transition.
    ///
    /// Subscribers are called synchronously with no internal `DashMap` or `Job`
    /// locks held, so re-entrant [`JobManager`] calls from inside a subscriber
    /// will not deadlock. Callers should still keep callbacks cheap and
    /// non-blocking.
    pub fn subscribe<F>(&self, f: F)
    where
        F: Fn(JobEvent) + Send + Sync + 'static,
    {
        self.inner.subscribers.write().push(Arc::new(f));
    }

    fn emit_event(&self, event: JobEvent) {
        let subs = self.inner.subscribers.read().clone();
        for sub in subs {
            sub(event.clone());
        }
    }

    /// Create a new job in the `Pending` state and return a handle to it.
    ///
    /// Convenience wrapper for the common (no-parent) case.
    pub fn create(&self, tool_name: impl Into<String>) -> Arc<RwLock<Job>> {
        self.create_with_parent(tool_name, None)
    }

    /// Create a new job with an optional parent id (issue #318).
    ///
    /// When `parent_job_id` refers to a currently tracked job, the new job's
    /// `cancel_token` is derived from the parent's via
    /// [`CancellationToken::child_token`] — cancelling the parent cancels
    /// this child within one cooperative checkpoint. If the parent id does
    /// not exist the child gets a fresh standalone token and the parent id
    /// is still recorded for diagnostic surfacing.
    pub fn create_with_parent(
        &self,
        tool_name: impl Into<String>,
        parent_job_id: Option<String>,
    ) -> Arc<RwLock<Job>> {
        let cancel_token = match &parent_job_id {
            Some(pid) => match self.get(pid) {
                Some(parent) => parent.read().cancel_token.child_token(),
                None => CancellationToken::new(),
            },
            None => CancellationToken::new(),
        };
        let job = Job::new(tool_name.into(), parent_job_id, cancel_token);
        let id = job.id.clone();
        let event = job.to_event();
        let persist_job = self.snapshot_for_persistence(&job);
        let entry = Arc::new(RwLock::new(job));
        self.inner.jobs.insert(id, Arc::clone(&entry));
        if let Some(snap) = persist_job {
            self.persist_put_owned(snap);
        }
        self.emit_event(event);
        entry
    }

    /// Admit an MCP task using the same job lifecycle. The bearer token is
    /// independent of the job ID exposed by diagnostics and job tooling.
    /// Call on a blocking worker when the manager has persistent storage.
    pub fn create_mcp_task(
        &self,
        tool_name: String,
        output: Option<JobOutputTarget>,
    ) -> Result<(String, Job), crate::job_storage::JobStorageError> {
        let token = uuid::Uuid::new_v4().to_string();
        let mut job = Job::new(tool_name, None, CancellationToken::new());
        job.id = task_job_id(&token);
        job.output = output;
        // Persist the seed before exposing it, even with offloaded job writes.
        // There are no queued writes for this new ID at this point.
        if let Some(storage) = self.storage().as_ref() {
            storage.put(&job)?;
        }
        let event = job.to_event();
        self.inner
            .jobs
            .insert(job.id.clone(), Arc::new(RwLock::new(job.clone())));
        self.emit_event(event);
        Ok((token, job))
    }

    /// Authenticate a task handle. A bare job ID never grants task access.
    pub fn get_mcp_task(&self, task_id: &str) -> Option<Arc<RwLock<Job>>> {
        if task_id.len() != 36 {
            return None;
        }
        self.get(&task_job_id(task_id))
    }

    /// Record where a job's outputs land (issue #2262).
    ///
    /// `complete()` is the only transition that carries a result, so without
    /// this a `Running` job has nowhere to read `output_dir` from and its disk
    /// counters stay unreconciled until it reaches a terminal state. Safe to
    /// call before [`Self::start`]; it deliberately does not change `status`,
    /// and `updated_at` is left alone because nothing observable about the
    /// job's lifecycle moved.
    pub fn set_output(&self, id: &str, output: Option<JobOutputTarget>) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        job.output = output;
        Some(())
    }

    /// Transition `Pending → Running`.
    pub fn start(&self, id: &str) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        if job.status != JobStatus::Pending {
            debug!(
                job_id = %id,
                from = ?job.status,
                to = ?JobStatus::Running,
                "invalid job transition"
            );
            return None;
        }
        let now = Utc::now();
        job.status = JobStatus::Running;
        job.started_at = Some(now);
        job.updated_at = now;
        let event = job.to_event();
        let persist_job = self.snapshot_for_persistence(&job);
        drop(job);
        if let Some(snap) = persist_job {
            self.persist_put_owned(snap);
        }
        self.emit_event(event);
        Some(())
    }

    /// Transition `Running → Completed` and attach a result.
    pub fn complete(&self, id: &str, result: impl Into<Arc<serde_json::Value>>) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        if job.status != JobStatus::Running {
            debug!(
                job_id = %id,
                from = ?job.status,
                to = ?JobStatus::Completed,
                "invalid job transition"
            );
            return None;
        }
        let now = Utc::now();
        job.status = JobStatus::Completed;
        job.result = Some(result.into());
        job.completed_at = Some(now);
        job.updated_at = now;
        let event = job.to_event();
        let persist_job = self.snapshot_for_persistence(&job);
        // Enqueue the terminal Put before releasing the job write lock. The
        // GC worker discovers eviction candidates through this lock, so once
        // it can observe the terminal state the Put must already be queued on
        // the shared FIFO persistence channel. Otherwise a GC delete can be
        // enqueued first and a later Put resurrects the row in durable storage
        // (an evicted job reappearing after restart).
        if let Some(snap) = persist_job {
            self.persist_put_owned(snap);
        }
        let terminal_count = self.record_terminal_transition();
        drop(job);
        self.emit_event(event);
        self.maybe_start_and_notify_gc(terminal_count);
        Some(())
    }

    /// Transition `Running → Failed` and attach an error message.
    pub fn fail(&self, id: &str, error: impl Into<String>) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        if job.status != JobStatus::Running {
            debug!(
                job_id = %id,
                from = ?job.status,
                to = ?JobStatus::Failed,
                "invalid job transition"
            );
            return None;
        }
        let now = Utc::now();
        job.status = JobStatus::Failed;
        job.error = Some(error.into());
        job.completed_at = Some(now);
        job.updated_at = now;
        let event = job.to_event();
        let persist_job = self.snapshot_for_persistence(&job);
        // Queue the terminal Put before the job becomes visible as terminal
        // to GC (see the matching comment in `complete`). FIFO ordering on the
        // persistence channel then guarantees the Put precedes any GC delete.
        if let Some(snap) = persist_job {
            self.persist_put_owned(snap);
        }
        let terminal_count = self.record_terminal_transition();
        drop(job);
        self.emit_event(event);
        self.maybe_start_and_notify_gc(terminal_count);
        Some(())
    }

    /// Request cooperative cancellation.
    ///
    /// Valid from `Pending` or `Running`; no-op on terminal states. This only
    /// triggers the cancellation token. The job remains non-terminal until
    /// the execution lane observes the request and calls
    /// [`Self::acknowledge_cancel`].
    pub fn cancel(&self, id: &str) -> Option<()> {
        let entry = self.get(id)?;
        let cancel_token = {
            let job = entry.read();
            match job.status {
                JobStatus::Pending | JobStatus::Running => job.cancel_token.clone(),
                other => {
                    debug!(
                        job_id = %id,
                        from = ?other,
                        to = ?JobStatus::Cancelled,
                        "invalid job transition"
                    );
                    return None;
                }
            }
        };
        cancel_token.cancel();
        Some(())
    }

    /// Confirm that the execution lane observed a cancellation checkpoint.
    ///
    /// This is the only transition from `Pending` or `Running` to
    /// [`JobStatus::Cancelled`]. A bare cancellation request must not call
    /// this method until queued work was skipped or active work yielded.
    pub fn acknowledge_cancel(&self, id: &str) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        match job.status {
            JobStatus::Pending | JobStatus::Running if job.cancel_token.is_cancelled() => {
                let now = Utc::now();
                job.status = JobStatus::Cancelled;
                job.completed_at = Some(now);
                job.updated_at = now;
                let event = job.to_event();
                let persist_job = self.snapshot_for_persistence(&job);
                // FIFO ordering guarantee: see `complete`. Queue the terminal
                // Put before GC can observe this terminal state.
                if let Some(snap) = persist_job {
                    self.persist_put_owned(snap);
                }
                let terminal_count = self.record_terminal_transition();
                drop(job);
                self.emit_event(event);
                self.maybe_start_and_notify_gc(terminal_count);
                Some(())
            }
            other => {
                debug!(
                    job_id = %id,
                    from = ?other,
                    to = ?JobStatus::Cancelled,
                    "cancellation was not requested or job is already terminal"
                );
                None
            }
        }
    }

    /// Update the progress of a running job.  Only valid while `Running`.
    pub fn update_progress(&self, id: &str, progress: JobProgress) -> Option<()> {
        let entry = self.get(id)?;
        let mut job = entry.write();
        if job.status != JobStatus::Running {
            debug!(
                job_id = %id,
                status = ?job.status,
                "ignoring progress update for non-running job"
            );
            return None;
        }
        if progress.current > progress.total
            || job.progress.as_ref().is_some_and(|previous| {
                progress.current < previous.current || progress.total < previous.total
            })
        {
            debug!(
                job_id = %id,
                current = progress.current,
                total = progress.total,
                "ignoring non-monotonic job progress"
            );
            return None;
        }
        job.progress = Some(progress);
        job.updated_at = Utc::now();
        let event = job.to_event();
        let persist_job = self.snapshot_for_persistence(&job);
        drop(job);
        if let Some(snap) = persist_job {
            self.persist_put_owned(snap);
        }
        self.emit_event(event);
        Some(())
    }

    /// Get a handle to a job by id.
    pub fn get(&self, id: &str) -> Option<Arc<RwLock<Job>>> {
        self.inner.jobs.get(id).map(|e| Arc::clone(e.value()))
    }

    /// Snapshot of all currently tracked jobs.
    pub fn list(&self) -> Vec<Arc<RwLock<Job>>> {
        self.inner.list_handles()
    }

    /// Run automatic GC policy (TTL + `max_terminal_jobs` cap) immediately.
    pub fn run_gc(&self) -> usize {
        self.run_gc_blocking(StdDuration::from_secs(5)).unwrap_or(0)
    }

    /// Bounded variant of [`Self::run_gc`]. Returns `None` if durable delete
    /// confirmation timed out or failed.
    pub fn run_gc_blocking(&self, timeout: StdDuration) -> Option<usize> {
        self.inner.run_gc_blocking_with_cancel(timeout, None, false)
    }

    fn saturating_cutoff(older_than: Duration) -> chrono::DateTime<Utc> {
        Utc::now()
            .checked_sub_signed(older_than)
            .unwrap_or_else(|| {
                if older_than < Duration::zero() {
                    chrono::DateTime::<Utc>::MAX_UTC
                } else {
                    chrono::DateTime::<Utc>::MIN_UTC
                }
            })
    }

    /// Purge terminal jobs whose `updated_at` is older than `older_than`.
    ///
    /// Returns the number of jobs removed. Non-terminal jobs are never
    /// purged regardless of age. With an offloaded backend this non-blocking
    /// API returns zero until a durable delete can be confirmed; use
    /// [`Self::cleanup_older_than_hours_blocking`] when a confirmed count is
    /// required.
    pub fn gc_stale(&self, older_than: Duration) -> usize {
        if self.persistence_status().state == super::JobPersistenceState::Disabled
            && !self.inner.persistence.lock().can_retry_retention()
        {
            return 0;
        }
        let cutoff = Self::saturating_cutoff(older_than);
        let stale: Vec<String> = self
            .list()
            .into_iter()
            .filter_map(|handle| {
                let job = handle.read();
                if job.status.is_terminal() && job.updated_at < cutoff {
                    Some(job.id.clone())
                } else {
                    None
                }
            })
            .collect();
        if stale.is_empty() {
            return 0;
        }
        if let Some(writer) = &self.inner.persistence_writer
            && !writer.delete_older_than(cutoff)
        {
            return 0;
        }
        self.inner.remove_terminal_ids(stale)
    }

    /// TTL-based cleanup used by the built-in `jobs_cleanup` MCP tool
    /// (issue #328). Purges terminal rows older than
    /// `older_than_hours` from both the in-process map and any attached
    /// [`JobStorage`] backend.
    ///
    /// Returns the number of rows removed from the in-process map. With
    /// offloaded storage, the persisted-row delete is queued on the same FIFO
    /// worker and may complete after this method returns.
    pub fn cleanup_older_than_hours(&self, older_than_hours: u64) -> usize {
        // Clamp to i64 to stay inside chrono's range. 1000 years is
        // more than any real caller should ever pass.
        let hours = older_than_hours.min(24 * 365 * 1000) as i64;
        self.gc_stale(Duration::hours(hours))
    }

    /// TTL cleanup that waits for the persistence worker to confirm the
    /// durable delete before removing rows from the in-process map.
    ///
    /// Callers must invoke this method from a blocking context. It is used by
    /// the explicit MCP cleanup tool, which wraps it in `spawn_blocking` so
    /// synchronous storage drivers cannot starve the async HTTP runtime.
    pub fn cleanup_older_than_hours_blocking(&self, older_than_hours: u64) -> usize {
        self.cleanup_older_than_hours_blocking_with_timeout(
            older_than_hours,
            StdDuration::from_secs(5),
        )
        .unwrap_or(0)
    }

    /// Bounded variant for request handlers. `None` means the durable delete
    /// did not complete within `timeout`; in-memory rows remain visible.
    pub fn cleanup_older_than_hours_blocking_with_timeout(
        &self,
        older_than_hours: u64,
        timeout: StdDuration,
    ) -> Option<usize> {
        let hours = older_than_hours.min(24 * 365 * 1000) as i64;
        self.gc_stale_blocking(Duration::hours(hours), timeout)
    }

    fn gc_stale_blocking(&self, older_than: Duration, timeout: StdDuration) -> Option<usize> {
        if self.persistence_status().state == super::JobPersistenceState::Disabled
            && !self.inner.persistence.lock().can_retry_retention()
        {
            return Some(0);
        }
        let cutoff = Self::saturating_cutoff(older_than);
        let stale: Vec<String> = self
            .list()
            .into_iter()
            .filter_map(|handle| {
                let job = handle.read();
                if job.status.is_terminal() && job.updated_at < cutoff {
                    Some(job.id.clone())
                } else {
                    None
                }
            })
            .collect();
        if stale.is_empty() {
            return Some(0);
        }
        if let Some(writer) = &self.inner.persistence_writer
            && !writer.delete_older_than_blocking(cutoff, timeout)
        {
            return None;
        }
        Some(self.inner.remove_terminal_ids(stale))
    }
}

fn task_job_id(token: &str) -> String {
    use sha2::Digest;
    // Ordinary job IDs are v4. The v8 namespace distinguishes task jobs and
    // lets recovery derive the key without storing a second index or a secret.
    let digest = sha2::Sha256::digest(token);
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes)
        .into_uuid()
        .to_string()
}
