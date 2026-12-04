//! Skill hot-reload watcher.
//!
//! [`SkillWatcher`] monitors one or more directories for filesystem changes and
//! automatically re-loads skill metadata when SKILL.md files (or their
//! companion scripts) are created, modified, or deleted.
//!
//! # Design
//!
//! - Uses [`notify::RecommendedWatcher`] (platform-native: inotify on Linux,
//!   FSEvents on macOS, ReadDirectoryChangesW on Windows).
//! - Debounces rapid successive events with a configurable delay so that a
//!   single "save" that triggers multiple low-level events produces only one
//!   reload.
//! - Re-load runs on a dedicated background thread via [`std::thread::spawn`]
//!   so it never blocks the calling application.
//! - Thread-safe snapshot of the loaded skills is kept in an `Arc<RwLock<>>`.
//!
//! # Usage
//!
//! ```no_run
//! use dcc_mcp_skills::watcher::SkillWatcher;
//! use std::time::Duration;
//!
//! let watcher = SkillWatcher::new(Duration::from_millis(300)).unwrap();
//! watcher.watch("/path/to/skills").unwrap();
//!
//! // Wait a moment for the initial load…
//! std::thread::sleep(Duration::from_millis(100));
//!
//! // Inspect the current snapshot
//! for skill in watcher.skills() {
//!     println!("Loaded: {} ({})", skill.name, skill.dcc);
//! }
//! ```
//!
//! # Maintainer layout
//!
//! This module is a directory module split into focused sub-files:
//!
//! - [`inner`] — `WatcherInner` shared state (snapshot, watched paths,
//!   debounce atomic, on-reload callbacks) and the public `WatcherError` type.
//! - [`filter`] — `should_reload` / `is_skill_related` heuristics that decide
//!   which filesystem events matter.
//! - [`crate::python::watcher`] — `PySkillWatcher` PyO3 wrapper
//!   (compiled only with the `python-bindings` feature).
//! - [`tests`] — unit tests (gated on `#[cfg(test)]`).

mod filter;
mod inner;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dcc_mcp_models::SkillMetadata;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use tracing::{debug, warn};

pub use inner::WatcherError;

use filter::should_reload;
use inner::{WatcherInner, canonicalize_for_match};

// ── SkillWatcher ──

/// Hot-reload watcher for skill directories.
///
/// Monitors filesystem events and re-scans skill directories whenever a
/// SKILL.md file or its adjacent assets change.
pub struct SkillWatcher {
    inner: Arc<WatcherInner>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    debounce_thread: Option<std::thread::JoinHandle<()>>,
    debounce: Duration,
}

impl Drop for SkillWatcher {
    fn drop(&mut self) {
        self.inner.request_shutdown();
        // Drop the OS watcher first (outside the mutex) so its notify callback
        // releases any strong Arc<WatcherInner> references immediately.
        let os_watcher = self.watcher.lock().take();
        drop(os_watcher);
        if let Some(handle) = self.debounce_thread.take() {
            // A reload callback running on the debounce thread may drop the
            // last strong Arc<SkillWatcher>. Joining the current thread
            // panics in Rust, so only join from a different thread.
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            } else {
                // Shutdown was already requested above; let the handle drop
                // detached so the debounce thread can finish the callback.
                drop(handle);
            }
        }
    }
}

impl std::fmt::Debug for SkillWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let skills_count = self.inner.skills.read().len();
        let paths_count = self.inner.watched_paths.read().len();
        f.debug_struct("SkillWatcher")
            .field("skills_count", &skills_count)
            .field("watched_paths_count", &paths_count)
            .field("debounce_ms", &self.debounce.as_millis())
            .finish()
    }
}

impl SkillWatcher {
    /// Create a new watcher with the given debounce delay.
    ///
    /// Events within `debounce` of each other are coalesced into a single
    /// reload. A value of 300 ms is a reasonable default.
    ///
    /// # Errors
    ///
    /// Returns [`WatcherError::Init`] if the underlying notify watcher cannot
    /// be created.
    pub fn new(debounce: Duration) -> Result<Self, WatcherError> {
        let inner = WatcherInner::new();

        let inner_cb = Arc::clone(&inner);
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| match res {
            Ok(event) => {
                debug!("SkillWatcher: fs event {:?}", event.kind);
                if should_reload(&event) {
                    inner_cb.mark_event_paths(&event.paths);
                }
            }
            Err(e) => {
                warn!("SkillWatcher: notify error: {e}");
            }
        })?;

        let inner_poll = Arc::downgrade(&inner);
        let debounce_thread = std::thread::Builder::new()
            .name("skill-watcher-debounce".into())
            .spawn(move || {
                let poll_interval = Duration::from_millis(50);

                loop {
                    let Some(inner) = inner_poll.upgrade() else {
                        break;
                    };
                    if inner.shutdown.load(Ordering::Acquire) {
                        break;
                    }

                    {
                        let (lock, cvar) = &inner.shutdown_signal;
                        let mut stopped = lock.lock();
                        if !*stopped && !inner.shutdown.load(Ordering::Acquire) {
                            let _ = cvar.wait_for(&mut stopped, poll_interval);
                        }
                        if *stopped || inner.shutdown.load(Ordering::Acquire) {
                            break;
                        }
                    }

                    if let Some(pending) = inner.take_if_debounced(debounce) {
                        if pending.reload_all {
                            inner.reload_roots(None);
                        } else if !pending.roots.is_empty() {
                            let roots: Vec<PathBuf> = pending.roots.into_iter().collect();
                            inner.reload_roots(Some(&roots));
                        }
                    }
                }
            })
            .expect("failed to spawn skill-watcher-debounce thread");

        Ok(Self {
            inner,
            watcher: Mutex::new(Some(watcher)),
            debounce_thread: Some(debounce_thread),
            debounce,
        })
    }

    /// Add a directory to the watch list and trigger an immediate reload for that root.
    pub fn watch<P: AsRef<Path>>(&self, path: P) -> Result<(), WatcherError> {
        let path = path.as_ref().to_path_buf();

        // Keep strict lock order `self.watcher` -> `self.inner.watched_paths`
        // so OS watch registration and `watched_paths` stay atomic against
        // concurrent `unwatch` on the same path, then drop both locks before
        // `reload_roots` (which scans disk and fires user callbacks).
        {
            let mut guard = self.watcher.lock();
            if let Some(watcher) = guard.as_mut() {
                watcher
                    .watch(&path, RecursiveMode::Recursive)
                    .map_err(|source| WatcherError::Watch {
                        path: path.clone(),
                        source,
                    })?;
            }
            self.inner.watched_paths.write().push(path.clone());
        }

        tracing::info!("SkillWatcher: watching '{}'", path.display());

        let canon = canonicalize_for_match(&path);
        self.inner.reload_roots(Some(&[canon]));

        Ok(())
    }

    /// Stop watching a previously added directory.
    pub fn unwatch<P: AsRef<Path>>(&self, path: P) -> bool {
        let path = path.as_ref();
        // Keep strict lock order `self.watcher` -> `self.inner.watched_paths`
        // and drop both locks before `rebuild_without_scan` invokes callbacks.
        let removed = {
            let mut guard = self.watcher.lock();
            if let Some(watcher) = guard.as_mut() {
                let _ = watcher.unwatch(path);
            }
            let mut paths = self.inner.watched_paths.write();
            let before = paths.len();
            paths.retain(|p| p != path);
            paths.len() < before
        };

        if removed {
            self.inner.rebuild_without_scan();
        }

        removed
    }

    /// Return a snapshot of all currently loaded skills.
    #[must_use]
    pub fn skills(&self) -> Vec<SkillMetadata> {
        self.inner.skills.read().clone()
    }

    /// Return the number of skills currently loaded.
    #[must_use]
    pub fn skill_count(&self) -> usize {
        self.inner.skills.read().len()
    }

    /// Return the list of directories currently being watched.
    #[must_use]
    pub fn watched_paths(&self) -> Vec<PathBuf> {
        self.inner.watched_paths.read().clone()
    }

    /// Manually trigger a reload without waiting for a filesystem event.
    pub fn reload(&self) {
        self.inner.reload();
    }

    /// Register a callback that is invoked **after every reload**.
    pub fn on_reload(&self, callback: impl Fn() + Send + Sync + 'static) {
        self.inner.add_on_reload_callback(Arc::new(callback));
    }
}

#[cfg(feature = "python-bindings")]
pub use crate::python::watcher::PySkillWatcher;
