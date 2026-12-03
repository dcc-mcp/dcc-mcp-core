//! Automatic background garbage collection for terminal [`Job`](super::Job)s.
//!
//! Enforces configurable TTL expiration and a bounded `max_terminal_jobs` cap
//! (oldest-terminal-first eviction) without holding any `DashMap` shard lock or
//! `Job` `RwLock` across persistence I/O.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex as StdMutex, Weak, mpsc};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;

use super::JobPersistenceState;
use super::manager::JobManagerInner;

const DEFAULT_TERMINAL_TTL_SECS: u64 = 3600;
const DEFAULT_MAX_TERMINAL_JOBS: usize = 1024;
const DEFAULT_GC_INTERVAL_SECS: u64 = 60;
const MIN_GC_INTERVAL: StdDuration = StdDuration::from_millis(1);
const WORKER_SWEEP_TIMEOUT: StdDuration = StdDuration::from_secs(5);

/// Automatic garbage-collection policy for terminal jobs in [`super::JobManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobGcConfig {
    /// Maximum age of terminal jobs (`Completed`, `Failed`, `Cancelled`, `Interrupted`)
    /// before automatic eviction. `None` disables TTL-based auto-GC.
    pub terminal_ttl: Option<StdDuration>,
    /// Maximum number of terminal jobs retained in memory. When exceeded, the
    /// oldest terminal jobs (ordered by `(updated_at, created_at, id)`) are
    /// evicted. `None` disables cap-based auto-GC.
    pub max_terminal_jobs: Option<usize>,
    /// Interval between periodic background GC sweeps.
    pub gc_interval: StdDuration,
}

impl Default for JobGcConfig {
    fn default() -> Self {
        Self {
            terminal_ttl: Some(StdDuration::from_secs(DEFAULT_TERMINAL_TTL_SECS)),
            max_terminal_jobs: Some(DEFAULT_MAX_TERMINAL_JOBS),
            gc_interval: StdDuration::from_secs(DEFAULT_GC_INTERVAL_SECS),
        }
    }
}

impl JobGcConfig {
    /// Disable automatic background GC completely.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            terminal_ttl: None,
            max_terminal_jobs: None,
            gc_interval: StdDuration::from_secs(DEFAULT_GC_INTERVAL_SECS),
        }
    }

    /// Returns `true` if either TTL or cap eviction is enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.terminal_ttl.is_some() || self.max_terminal_jobs.is_some()
    }
}

#[derive(Debug, Default)]
pub(super) struct GcSignalState {
    pending_wake: bool,
    shutdown: bool,
}

#[derive(Debug, Default)]
pub(super) struct GcSignal {
    state: StdMutex<GcSignalState>,
    cvar: Condvar,
    pub(super) shutdown_flag: AtomicBool,
}

impl GcSignal {
    pub(super) fn notify_wake(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.shutdown {
            guard.pending_wake = true;
            self.cvar.notify_one();
        }
    }

    pub(super) fn request_shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.shutdown = true;
        self.cvar.notify_all();
    }

    pub(super) fn reset(&self) {
        self.shutdown_flag.store(false, Ordering::Release);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.shutdown = false;
        guard.pending_wake = false;
    }

    pub(super) fn is_shutdown(&self) -> bool {
        self.shutdown_flag.load(Ordering::Acquire)
    }
}

struct GcWorkerDone(mpsc::SyncSender<()>);

impl Drop for GcWorkerDone {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

pub(super) struct GcWorker {
    signal: Arc<GcSignal>,
    done_rx: Mutex<mpsc::Receiver<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl GcWorker {
    pub(super) fn spawn(
        inner: Weak<JobManagerInner>,
        signal: Arc<GcSignal>,
        interval: StdDuration,
    ) -> Result<Self, std::io::Error> {
        let wait_interval = interval.max(MIN_GC_INTERVAL);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker_signal = Arc::clone(&signal);
        let handle = std::thread::Builder::new()
            .name("dcc-mcp-job-gc".to_string())
            .spawn(move || {
                let _done = GcWorkerDone(done_tx);
                loop {
                    {
                        let mut guard = worker_signal
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        while !guard.shutdown && !guard.pending_wake {
                            let (next, wait_res) = worker_signal
                                .cvar
                                .wait_timeout(guard, wait_interval)
                                .unwrap_or_else(|e| e.into_inner());
                            guard = next;
                            if wait_res.timed_out() {
                                break;
                            }
                        }
                        if guard.shutdown {
                            break;
                        }
                        guard.pending_wake = false;
                    }

                    let Some(strong) = inner.upgrade() else {
                        break;
                    };
                    let removed = strong.run_gc_blocking_with_cancel(
                        WORKER_SWEEP_TIMEOUT,
                        Some(&worker_signal.shutdown_flag),
                        true,
                    );
                    let still_over_cap = strong.is_over_terminal_cap();
                    drop(strong);

                    if worker_signal.is_shutdown() {
                        break;
                    }
                    if still_over_cap && removed.is_some_and(|n| n > 0) {
                        let mut guard = worker_signal
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if !guard.shutdown {
                            guard.pending_wake = true;
                        }
                    }
                }
            })?;
        Ok(Self {
            signal,
            done_rx: Mutex::new(done_rx),
            handle: Some(handle),
        })
    }

    pub(super) fn shutdown(&mut self, timeout: StdDuration) {
        self.signal.request_shutdown();
        let Some(handle) = self.handle.take() else {
            return;
        };
        let finished = match self.done_rx.lock().recv_timeout(timeout) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
        };
        if finished {
            let _ = handle.join();
        } else {
            tracing::warn!(
                timeout_ms = timeout.as_millis(),
                "job GC worker did not stop within the bounded shutdown window"
            );
        }
    }
}

struct TerminalCandidate {
    id: String,
    updated_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DurableDeleteAction {
    InMemoryOnly,
    Required,
    SkipAll,
}

pub(super) fn decrement_terminal_count(counter: &std::sync::atomic::AtomicUsize) {
    let _ = counter.fetch_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
        Some(cur.saturating_sub(1))
    });
}

impl JobManagerInner {
    fn durable_delete_action(&self) -> DurableDeleteAction {
        let circuit = self.persistence.lock();
        let status = circuit.status();
        match status.state {
            JobPersistenceState::NotConfigured => DurableDeleteAction::InMemoryOnly,
            JobPersistenceState::Healthy | JobPersistenceState::Degraded => {
                DurableDeleteAction::Required
            }
            JobPersistenceState::Disabled => {
                if circuit.can_retry_retention() {
                    DurableDeleteAction::Required
                } else if matches!(
                    status.last_error_kind.as_deref(),
                    Some("server_shutdown" | "shutdown_timeout")
                ) {
                    DurableDeleteAction::SkipAll
                } else {
                    DurableDeleteAction::InMemoryOnly
                }
            }
        }
    }

    pub(super) fn is_over_terminal_cap(&self) -> bool {
        self.gc_config
            .max_terminal_jobs
            .is_some_and(|cap| self.terminal_count.load(Ordering::Acquire) > cap)
    }

    pub(super) fn run_gc_blocking_with_cancel(
        &self,
        timeout: StdDuration,
        cancel: Option<&AtomicBool>,
        defer_on_full: bool,
    ) -> Option<usize> {
        if !self.gc_config.is_enabled() {
            return Some(0);
        }
        let mut delete_action = self.durable_delete_action();
        if delete_action == DurableDeleteAction::SkipAll {
            return Some(0);
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return None;
        }

        // Snapshot Arc<RwLock<Job>> handles first so no DashMap shard lock is
        // held while acquiring per-job read guards.
        let handles = self.list_handles();
        let now = Utc::now();

        let ttl_cutoff = self.gc_config.terminal_ttl.map(|ttl| {
            Duration::from_std(ttl)
                .ok()
                .and_then(|chrono_ttl| now.checked_sub_signed(chrono_ttl))
                .unwrap_or(DateTime::<Utc>::MIN_UTC)
        });

        let mut ttl_ids = Vec::new();
        let mut remaining = Vec::new();

        for handle in handles {
            let job = handle.read();
            if !job.status.is_terminal() {
                continue;
            }
            if ttl_cutoff.is_some_and(|cutoff| job.updated_at < cutoff) {
                ttl_ids.push(job.id.clone());
            } else {
                remaining.push(TerminalCandidate {
                    id: job.id.clone(),
                    updated_at: job.updated_at,
                    created_at: job.created_at,
                });
            }
        }

        let cap_ids: Vec<String> = if let Some(cap) = self.gc_config.max_terminal_jobs
            && remaining.len() > cap
        {
            let excess = remaining.len() - cap;
            remaining.sort_by(|a, b| {
                a.updated_at
                    .cmp(&b.updated_at)
                    .then_with(|| a.created_at.cmp(&b.created_at))
                    .then_with(|| a.id.cmp(&b.id))
            });
            remaining.into_iter().take(excess).map(|c| c.id).collect()
        } else {
            Vec::new()
        };

        if ttl_ids.is_empty() && cap_ids.is_empty() {
            return Some(0);
        }

        let mut removed = 0usize;

        if !ttl_ids.is_empty() {
            if delete_action == DurableDeleteAction::Required
                && let Some(writer) = &self.persistence_writer
            {
                let cutoff = ttl_cutoff.expect("ttl_ids non-empty implies ttl_cutoff is Some");
                match writer.delete_older_than_blocking_until(
                    cutoff,
                    timeout,
                    cancel,
                    defer_on_full,
                ) {
                    Some(true) => {}
                    Some(false) => {
                        delete_action = self.durable_delete_action();
                        if delete_action != DurableDeleteAction::InMemoryOnly {
                            return None;
                        }
                    }
                    None => return None,
                }
            }
            removed += self.remove_terminal_ids(ttl_ids);
        }

        if !cap_ids.is_empty() {
            if delete_action == DurableDeleteAction::Required
                && let Some(writer) = &self.persistence_writer
            {
                match writer.delete_terminal_by_ids_blocking_until(
                    cap_ids.clone(),
                    timeout,
                    cancel,
                    defer_on_full,
                ) {
                    Some(true) => {}
                    Some(false) => {
                        if self.durable_delete_action() != DurableDeleteAction::InMemoryOnly {
                            return None;
                        }
                    }
                    None => return None,
                }
            }
            removed += self.remove_terminal_ids(cap_ids);
        }

        Some(removed)
    }

    pub(super) fn remove_terminal_ids(&self, ids: Vec<String>) -> usize {
        let mut removed = 0usize;
        for id in ids {
            if let Some((_, entry)) = self.jobs.remove(&id) {
                removed += 1;
                if entry.read().status.is_terminal() {
                    decrement_terminal_count(&self.terminal_count);
                }
            }
        }
        removed
    }
}
