//! Self-contained background garbage collection loop for [`super::FilesystemArtefactStore`].

use std::cmp::Reverse;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

use chrono::Utc;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::StoreInner;
use super::index::dir_mtime;

pub(crate) const DEFAULT_GC_INTERVAL: Duration = Duration::from_secs(5);
const MIN_GC_INTERVAL: Duration = Duration::from_millis(1);

enum GcRunner {
    Tokio {
        cancel: CancellationToken,
        task: parking_lot::Mutex<Option<JoinHandle<()>>>,
    },
    Thread {
        stop: Arc<(Mutex<bool>, Condvar)>,
        handle: parking_lot::Mutex<Option<std::thread::JoinHandle<()>>>,
    },
}

pub(crate) struct GcHandle {
    runner: GcRunner,
}

impl GcHandle {
    pub(crate) fn spawn(inner: &Arc<StoreInner>, interval: Option<Duration>) -> Self {
        let interval = interval.unwrap_or(DEFAULT_GC_INTERVAL).max(MIN_GC_INTERVAL);
        let weak = Arc::downgrade(inner);

        if let Ok(rt) = Handle::try_current() {
            let cancel = CancellationToken::new();
            let cancel_clone = cancel.clone();
            let task = rt.spawn(async move {
                let mut tick = tokio::time::interval(interval);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                tick.tick().await;
                loop {
                    tokio::select! {
                        _ = cancel_clone.cancelled() => break,
                        _ = tick.tick() => {
                            let Some(strong) = weak.upgrade() else {
                                break;
                            };
                            let _ = tokio::task::spawn_blocking(move || {
                                gc_step(&strong);
                            })
                            .await;
                        }
                    }
                }
            });
            return Self {
                runner: GcRunner::Tokio {
                    cancel,
                    task: parking_lot::Mutex::new(Some(task)),
                },
            };
        }

        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_clone = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("dcc-mcp-artefact-gc".to_string())
            .spawn(move || gc_thread_loop(weak, stop_clone, interval))
            .ok();
        Self {
            runner: GcRunner::Thread {
                stop,
                handle: parking_lot::Mutex::new(handle),
            },
        }
    }

    pub(crate) fn shutdown(&self) {
        match &self.runner {
            GcRunner::Tokio { cancel, task } => {
                cancel.cancel();
                let _ = task.lock().take();
            }
            GcRunner::Thread { stop, handle } => {
                let (lock, cvar) = &**stop;
                if let Ok(mut stopped) = lock.lock() {
                    *stopped = true;
                    cvar.notify_all();
                }
                if let Some(join) = handle.lock().take() {
                    let _ = join.join();
                }
            }
        }
    }

    pub(crate) async fn shutdown_async(&self) {
        match &self.runner {
            GcRunner::Tokio { cancel, task } => {
                cancel.cancel();
                let handle = task.lock().take();
                if let Some(handle) = handle {
                    let _ = handle.await;
                }
            }
            GcRunner::Thread { stop, handle } => {
                let (lock, cvar) = &**stop;
                if let Ok(mut stopped) = lock.lock() {
                    *stopped = true;
                    cvar.notify_all();
                }
                let join = handle.lock().take();
                if let Some(join) = join {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = join.join();
                    })
                    .await;
                }
            }
        }
    }
}

impl Drop for GcHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn gc_thread_loop(weak: Weak<StoreInner>, stop: Arc<(Mutex<bool>, Condvar)>, interval: Duration) {
    let (lock, cvar) = &*stop;
    loop {
        let guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if *guard {
            break;
        }
        let (guard, _) = match cvar.wait_timeout(guard, interval) {
            Ok(res) => res,
            Err(poisoned) => poisoned.into_inner(),
        };
        if *guard {
            break;
        }
        drop(guard);

        let Some(strong) = weak.upgrade() else {
            break;
        };
        gc_step(&strong);
    }
}

fn has_gc_work(
    inner: &StoreInner,
    index: &super::index::StoreIndex,
    now: chrono::DateTime<Utc>,
) -> bool {
    dir_mtime(&inner.root) != index.last_dir_mtime
        || index
            .expiry_heap
            .peek()
            .is_some_and(|Reverse(top)| top.expires_at <= now)
        || inner
            .limits
            .max_entries
            .is_some_and(|max_entries| index.total_entries > max_entries)
        || inner
            .limits
            .max_total_bytes
            .is_some_and(|max_total_bytes| index.total_unique_bytes > max_total_bytes)
}

pub(crate) fn gc_step(inner: &StoreInner) {
    let now = Utc::now();
    // Only scan disk when there is evidence of work: a directory mtime change,
    // an expiry heap entry due now, or a limit breach. The scan builds a fresh
    // snapshot WITHOUT holding the write lock; it is adopted only if the
    // directory has not changed again while the scan was in flight.
    let needs_work = {
        let index = inner.index.read();
        has_gc_work(inner, &index, now)
    };
    if !needs_work {
        return;
    }

    let snapshot = {
        let index = inner.index.read();
        match index.scan_snapshot_from_dir(&inner.root) {
            Ok(snapshot) => snapshot,
            Err(_) => return, // failed scan: keep the previous index, abort tick
        }
    };

    let mut index = inner.index.write();
    // Re-check under the write lock; another GC tick may have handled it.
    if !has_gc_work(inner, &index, now) {
        return;
    }
    if dir_mtime(&inner.root) == snapshot.last_dir_mtime {
        index.adopt_snapshot(snapshot);
    }
    let _ = inner.cleanup_expired_locked(&mut index, now);
    let _ = inner.enforce_retention_locked(&mut index, now);
}
