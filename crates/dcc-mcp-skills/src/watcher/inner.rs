//! Shared inner state for [`SkillWatcher`](super::SkillWatcher).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dcc_mcp_models::SkillMetadata;
use parking_lot::{Condvar, Mutex, RwLock};
use tracing::info;

use crate::loader::parse_skill_md;
use crate::scanner::SkillScanner;

// ── Error type ──

/// Errors that can occur during skill watching.
#[must_use]
#[derive(Debug, thiserror::Error)]
pub enum WatcherError {
    /// A path could not be watched.
    #[error("Failed to watch path '{path}': {source}")]
    Watch {
        path: PathBuf,
        #[source]
        source: notify::Error,
    },

    /// The underlying notify watcher failed to initialise.
    #[error("Failed to create filesystem watcher: {0}")]
    Init(#[from] notify::Error),
}

#[derive(Default)]
pub(crate) struct PendingReload {
    pub(crate) roots: HashSet<PathBuf>,
    pub(crate) reload_all: bool,
    pub(crate) last_event_at: Option<Instant>,
}

/// Canonicalise `path` when it exists, or canonicalise its longest existing
/// ancestor and re-append the trailing components (handling `Remove` events).
pub(crate) fn canonicalize_for_match(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(mut base) = std::fs::canonicalize(parent) {
            for part in tail.iter().rev() {
                base.push(part);
            }
            return base;
        }
        cur = parent;
    }
    path.to_path_buf()
}

// ── WatcherInner ──

/// Inner state shared between the watcher struct and the notify callback.
pub(crate) struct WatcherInner {
    /// Last-seen skill snapshot.
    pub(crate) skills: RwLock<Vec<SkillMetadata>>,
    /// Directories currently being watched (preserving caller order and duplicates).
    pub(crate) watched_paths: RwLock<Vec<PathBuf>>,
    /// Cached skill metadata keyed by canonical watched root for selective reloads.
    pub(crate) per_root_skills: RwLock<HashMap<PathBuf, Vec<SkillMetadata>>>,
    /// Pending debounced roots accumulated from filesystem events.
    pub(crate) pending_reload: Mutex<PendingReload>,
    /// Cooperative shutdown flag checked by the debounce thread and callback loop.
    pub(crate) shutdown: AtomicBool,
    /// Condition variable used to wake the debounce thread immediately on drop.
    pub(crate) shutdown_signal: (Mutex<bool>, Condvar),
    /// Callbacks to invoke after every successful reload.
    pub(crate) on_reload_callbacks: RwLock<Vec<Arc<dyn Fn() + Send + Sync>>>,
    /// Per-root scan counter used in unit tests to verify selective reload.
    #[cfg(test)]
    pub(crate) root_scan_counts: RwLock<HashMap<PathBuf, usize>>,
}

impl WatcherInner {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            skills: RwLock::new(Vec::new()),
            watched_paths: RwLock::new(Vec::new()),
            per_root_skills: RwLock::new(HashMap::new()),
            pending_reload: Mutex::new(PendingReload::default()),
            shutdown: AtomicBool::new(false),
            shutdown_signal: (Mutex::new(false), Condvar::new()),
            on_reload_callbacks: RwLock::new(Vec::new()),
            #[cfg(test)]
            root_scan_counts: RwLock::new(HashMap::new()),
        })
    }

    /// Signal the background debounce thread to stop and wake it immediately.
    pub(crate) fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        let (lock, cvar) = &self.shutdown_signal;
        let mut stopped = lock.lock();
        *stopped = true;
        cvar.notify_all();
    }

    fn unique_canonical_roots(&self) -> Vec<PathBuf> {
        let raw_paths = self.watched_paths.read().clone();
        let mut seen = HashSet::new();
        let mut roots = Vec::with_capacity(raw_paths.len());
        for p in raw_paths {
            let canon = canonicalize_for_match(&p);
            if seen.insert(canon.clone()) {
                roots.push(canon);
            }
        }
        roots
    }

    /// Record skill-related filesystem event paths for the debounce thread.
    pub(crate) fn mark_event_paths(&self, paths: &[PathBuf]) {
        let roots = self.unique_canonical_roots();
        let mut pending = self.pending_reload.lock();
        if paths.is_empty() {
            pending.reload_all = true;
        } else {
            for event_path in paths {
                let norm = canonicalize_for_match(event_path);
                let mut matched_any = false;
                for root in &roots {
                    if norm.starts_with(root) {
                        pending.roots.insert(root.clone());
                        matched_any = true;
                    }
                }
                if !matched_any {
                    pending.reload_all = true;
                }
            }
        }
        pending.last_event_at = Some(Instant::now());
    }

    /// Drain pending reload roots once the debounce window has elapsed.
    pub(crate) fn take_if_debounced(&self, debounce: Duration) -> Option<PendingReload> {
        let mut pending = self.pending_reload.lock();
        let last = pending.last_event_at?;
        if last.elapsed() >= debounce {
            Some(std::mem::take(&mut *pending))
        } else {
            None
        }
    }

    /// Reload skills from all watched directories and notify listeners.
    pub(crate) fn reload(&self) {
        self.reload_roots(None);
    }

    /// Reload only the specified canonical roots (or all watched roots when `None`).
    pub(crate) fn reload_roots(&self, target_roots: Option<&[PathBuf]>) {
        let unique_roots = self.unique_canonical_roots();
        let target_set: Option<HashSet<PathBuf>> =
            target_roots.map(|roots| roots.iter().cloned().collect());
        let roots_to_scan: Vec<PathBuf> = match &target_set {
            Some(targets) => unique_roots
                .iter()
                .filter(|root| targets.contains(*root))
                .cloned()
                .collect(),
            None => unique_roots,
        };

        let mut scanner = SkillScanner::new();
        let mut scanned: Vec<(PathBuf, Vec<SkillMetadata>)> =
            Vec::with_capacity(roots_to_scan.len());
        for root in &roots_to_scan {
            #[cfg(test)]
            {
                *self
                    .root_scan_counts
                    .write()
                    .entry(root.clone())
                    .or_insert(0) += 1;
            }
            let dirs = scanner.scan_root(root, true);
            let mut root_skills = Vec::with_capacity(dirs.len());
            for dir_str in &dirs {
                if let Some(meta) = parse_skill_md(Path::new(dir_str)) {
                    root_skills.push(meta);
                }
            }
            scanned.push((root.clone(), root_skills));
        }

        self.apply_scanned_and_notify(scanned);
    }

    /// Rebuild the flattened skill snapshot after `unwatch` without scanning disk.
    pub(crate) fn rebuild_without_scan(&self) {
        self.apply_scanned_and_notify(Vec::new());
    }

    fn apply_scanned_and_notify(&self, scanned: Vec<(PathBuf, Vec<SkillMetadata>)>) {
        // Hold `per_root_skills` across reading `watched_paths` and publishing
        // `skills` so an older `reload_roots` cannot overwrite a newer `unwatch`
        // snapshot; drop all locks before invoking user callbacks.
        let count = {
            let mut per_root = self.per_root_skills.write();
            let current_roots = self.unique_canonical_roots();
            let current_set: HashSet<PathBuf> = current_roots.iter().cloned().collect();

            per_root.retain(|root, _| current_set.contains(root));
            for (root, root_skills) in scanned {
                if current_set.contains(&root) {
                    per_root.insert(root, root_skills);
                }
            }
            // Skill identity is (name, dcc) in the catalog — deduplicating by
            // name alone silently drops same-name skills from different DCCs.
            let mut seen_names: HashSet<(String, String)> = HashSet::new();
            let mut flattened = Vec::new();
            for root in &current_roots {
                if let Some(root_skills) = per_root.get(root) {
                    for meta in root_skills {
                        if seen_names.insert((meta.name.clone(), meta.dcc.clone())) {
                            flattened.push(meta.clone());
                        }
                    }
                }
            }

            let count = flattened.len();
            *self.skills.write() = flattened;
            count
        };
        info!("SkillWatcher: reloaded {count} skill(s)");

        // Clone callback Arcs and drop the read lock before invoking any callback
        // so callbacks can safely call `on_reload` or `skills()` re-entrantly.
        let callbacks: Vec<Arc<dyn Fn() + Send + Sync>> = self.on_reload_callbacks.read().clone();
        for cb in callbacks {
            if self.shutdown.load(Ordering::Acquire) {
                break;
            }
            cb();
        }
    }

    /// Register a callback invoked after every reload.
    pub(crate) fn add_on_reload_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.on_reload_callbacks.write().push(cb);
    }
}
