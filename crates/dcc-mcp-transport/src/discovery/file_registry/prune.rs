//! Sentinel management, lock-free liveness pre-probing, and ghost eviction for [`FileRegistry`].

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;

use fs4::{FileExt, TryLockError};

use super::FileRegistry;
use crate::discovery::liveness::{dead_pids, legacy_sidecar_host_pid};
use crate::discovery::types::{ServiceEntry, ServiceKey};
use crate::error::{TransportError, TransportResult};

impl FileRegistry {
    pub(super) fn owned_sentinel_keys(&self) -> HashSet<ServiceKey> {
        self.sentinel_handles
            .iter()
            .map(|entry| entry.key().clone())
            .collect()
    }

    pub(super) fn create_sentinel(
        &self,
        key: &ServiceKey,
    ) -> TransportResult<(std::path::PathBuf, File)> {
        let locks_dir = self.locks_dir();
        fs::create_dir_all(&locks_dir).map_err(|e| {
            TransportError::RegistryFile(format!(
                "failed to create sentinel dir {}: {}",
                locks_dir.display(),
                e
            ))
        })?;
        let path = self.sentinel_path_for(key);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| {
                TransportError::RegistryFile(format!(
                    "failed to open sentinel {}: {}",
                    path.display(),
                    e
                ))
            })?;
        FileExt::lock(&file).map_err(|e| {
            TransportError::RegistryFile(format!(
                "failed to lock sentinel {}: {}",
                path.display(),
                e
            ))
        })?;
        Ok((path, file))
    }

    pub(super) fn sentinel_is_dead(&self, key: &ServiceKey, path: &Path) -> bool {
        if self.sentinel_handles.contains_key(key) {
            return false;
        }
        let file = match OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return true,
            Err(err) => {
                tracing::warn!(sentinel = %path.display(), error = %err, "failed to open sentinel; keeping entry");
                return false;
            }
        };
        match FileExt::try_lock(&file) {
            Ok(()) => {
                let _ = file.unlock();
                true
            }
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(err)) => {
                tracing::warn!(sentinel = %path.display(), error = %err, "failed to probe sentinel; keeping entry");
                false
            }
        }
    }

    pub(super) fn reconcile_sentinels_after_rollback(
        &self,
        rollback_entries: &[ServiceEntry],
        baseline_owned_sentinels: &HashSet<ServiceKey>,
    ) {
        let rollback_keys: HashSet<ServiceKey> =
            rollback_entries.iter().map(ServiceEntry::key).collect();
        let desired_owned: HashSet<ServiceKey> = baseline_owned_sentinels
            .intersection(&rollback_keys)
            .cloned()
            .collect();

        let current_owned = self.owned_sentinel_keys();
        for key in current_owned.difference(&desired_owned) {
            if let Some((_, file)) = self.sentinel_handles.remove(key) {
                let _ = file.unlock();
            }
            let _ = fs::remove_file(self.sentinel_path_for(key));
        }

        for key in desired_owned {
            if self.sentinel_handles.contains_key(&key) {
                continue;
            }
            match self.create_sentinel(&key) {
                Ok((path, file)) => {
                    if let Some(entry) = self.services.write().get_mut(&key) {
                        entry.sentinel_path = Some(path);
                    }
                    self.sentinel_handles.insert(key, file);
                }
                Err(err) => tracing::warn!(
                    error = %err,
                    dcc_type = %key.dcc_type,
                    instance_id = %key.instance_id,
                    "FileRegistry could not restore owned sentinel after failed write"
                ),
            }
        }
    }

    fn collect_dead_keys(&self, entries: &[ServiceEntry]) -> Vec<ServiceKey> {
        let mut pids = Vec::with_capacity(entries.len() * 2);
        for entry in entries {
            if entry.sentinel_path.is_none()
                && let Some(pid) = entry.pid
            {
                pids.push(pid);
            }
            if let Some(host_pid) = entry.host_pid.or_else(|| legacy_sidecar_host_pid(entry)) {
                pids.push(host_pid);
            }
        }
        let dead = dead_pids(&pids);

        entries
            .iter()
            .filter(|entry| {
                let owner_dead = if let Some(path) = entry.sentinel_path.as_deref() {
                    self.sentinel_is_dead(&entry.key(), path)
                } else {
                    entry.pid.is_some_and(|p| dead.contains(&p))
                };
                let bound_host_pid = entry.host_pid.or_else(|| legacy_sidecar_host_pid(entry));
                let host_dead = bound_host_pid.is_some_and(|p| dead.contains(&p));
                if owner_dead || host_dead {
                    // Separate owner/host diagnostics so an unexpected
                    // eviction can be attributed to the exact liveness check
                    // that fired (e.g. a live bound host reported dead).
                    tracing::debug!(
                        dcc_type = %entry.dcc_type,
                        instance_id = %entry.instance_id,
                        owner_pid = ?entry.pid,
                        bound_host_pid = ?bound_host_pid,
                        owner_dead,
                        host_dead,
                        "FileRegistry entry classified dead"
                    );
                }
                owner_dead || host_dead
            })
            .map(ServiceEntry::key)
            .collect()
    }

    /// Remove entries whose service owner or explicitly-bound DCC host is no
    /// longer running.
    ///
    /// Probes sentinels and batched OS PIDs **lock-free** first after a fresh
    /// reload; only enters [`Self::with_write_transaction`] when at least one
    /// dead entry is detected, and re-checks liveness inside the lock.
    pub fn prune_dead_entries(&self) -> TransportResult<usize> {
        let (_, evicted) = self.prune_dead_entries_with_snapshot()?;
        Ok(evicted)
    }

    /// Backward-compatible name for [`Self::prune_dead_entries`].
    pub fn prune_dead_pids(&self) -> TransportResult<usize> {
        self.prune_dead_entries()
    }

    /// Read all live entries, evicting any whose owner or bound host is dead.
    ///
    /// Reloads once, runs a lock-free liveness pre-probe, and only takes
    /// `services.lock` when at least one entry must be evicted.
    pub fn read_alive(&self) -> TransportResult<(Vec<ServiceEntry>, usize)> {
        self.prune_dead_entries_with_snapshot()
    }

    /// [`Self::read_alive`] + a `tracing::warn!` whenever the eviction count
    /// crosses `warn_threshold`.
    pub fn read_alive_with_log(
        &self,
        warn_threshold: usize,
    ) -> TransportResult<(Vec<ServiceEntry>, usize)> {
        let (entries, evicted) = self.read_alive()?;
        if evicted >= warn_threshold {
            tracing::warn!(
                evicted,
                warn_threshold,
                kept = entries.len(),
                "FileRegistry::read_alive evicted ghost entries above warn threshold"
            );
        }
        Ok((entries, evicted))
    }

    fn prune_dead_entries_with_snapshot(&self) -> TransportResult<(Vec<ServiceEntry>, usize)> {
        let entries = self.force_reload_from_file()?;
        let pre_dead = self.collect_dead_keys(&entries);
        if pre_dead.is_empty() {
            return Ok((entries, 0));
        }

        let evicted = self.with_write_transaction(false, || {
            let current_entries = self.list_all_in_memory();
            let dead_keys = self.collect_dead_keys(&current_entries);
            let count = dead_keys.len();
            for key in &dead_keys {
                let removed = self.services.write().remove(key);
                if let Some((_, file)) = self.sentinel_handles.remove(key) {
                    let _ = file.unlock();
                }
                self.remove_heartbeat_file(key);
                if let Some(entry) = removed
                    && let Some(path) = entry.sentinel_path
                {
                    let _ = fs::remove_file(path);
                }
                tracing::info!(
                    dcc_type = %key.dcc_type,
                    instance_id = %key.instance_id,
                    "removed ghost entry (service owner or bound DCC host is dead)"
                );
            }
            Ok((count, count > 0))
        })?;

        Ok((self.snapshot.read().as_ref().clone(), evicted))
    }
}
