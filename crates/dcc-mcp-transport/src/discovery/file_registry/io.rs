//! Disk I/O, hot-reload, atomic writes, and transaction reconciliation for [`FileRegistry`].

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::heartbeat::overlay_heartbeats_read_only;
use super::membership::membership_delta;
use super::{
    FileRegistry, REGISTRY_FILE, ensure_registry_dir, entries_equal_excluding_heartbeat,
    entries_to_map, maps_equal,
};
use crate::discovery::registry_format::{RegistryParseError, parse_registry_entries};
use crate::discovery::types::{ServiceEntry, ServiceKey};
use crate::error::{TransportError, TransportResult};

#[cfg(test)]
use super::run_before_temp_sync_hook;

fn file_meta_from_fs(meta: &fs::Metadata) -> Option<(SystemTime, u64)> {
    meta.modified().ok().map(|mtime| (mtime, meta.len()))
}

impl FileRegistry {
    pub(super) fn registry_file_path(&self) -> PathBuf {
        self.registry_dir.join(REGISTRY_FILE)
    }

    pub(super) fn read_current_file_meta(&self) -> Option<(SystemTime, u64)> {
        let path = self.registry_file_path();
        let meta = fs::metadata(&path).ok()?;
        file_meta_from_fs(&meta)
    }

    /// Reload from file if another process has modified `services.json` since
    /// our last read. Errors are logged and swallowed so read paths stay
    /// resilient.
    pub(super) fn reload_if_stale(&self) -> TransportResult<()> {
        if let Err(err) = self.reload_if_stale_checked() {
            tracing::warn!("FileRegistry hot-reload failed: {}", err);
        }
        Ok(())
    }

    /// Reload from file if another process has modified `services.json` since
    /// our last read, propagating parse/schema errors to the caller.
    pub(super) fn reload_if_stale_checked(&self) -> TransportResult<()> {
        // A write transaction owns `write_lock` across the whole window in
        // which its in-memory mutation is not yet flushed to disk. Replacing
        // the shared map from here during that window would lose the mutation
        // when the transaction flushes its (now-reloaded) stale baseline.
        // The writer publishes correct content itself, so defer/observe
        // instead. Poisoned means a guard existed and was recovered elsewhere.
        match self.write_lock.try_lock() {
            Ok(guard) => drop(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
        }

        let path = self.registry_file_path();

        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let _reload_guard = self.reload_lock.lock().unwrap_or_else(|e| e.into_inner());
                if fs::metadata(&path).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                    let had_cached_file = {
                        let mut cached = self.last_mtime.lock().unwrap_or_else(|e| e.into_inner());
                        let had = cached.is_some();
                        *cached = None;
                        had
                    };
                    *self
                        .last_file_meta
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = None;
                    if had_cached_file || !self.services.read().is_empty() {
                        tracing::warn!(
                            path = %path.display(),
                            "FileRegistry registry file missing during hot-reload; clearing in-memory snapshot"
                        );
                        self.replace_services(&[]);
                    }
                }
                return Ok(());
            }
            Err(_) => return Ok(()),
        };

        let Some(current_meta) = file_meta_from_fs(&meta) else {
            return Ok(());
        };

        {
            let cached_meta = self
                .last_file_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let cached_mtime = self.last_mtime.lock().unwrap_or_else(|e| e.into_inner());
            if *cached_meta == Some(current_meta) && *cached_mtime == Some(current_meta.0) {
                return Ok(());
            }
        }

        // Single-flight reload so concurrent readers do not duplicate disk parses.
        let _reload_guard = self.reload_lock.lock().unwrap_or_else(|e| e.into_inner());

        // Re-check inside reload_lock after any preceding reload completed.
        let latest_meta = match fs::metadata(&path) {
            Ok(meta) => match file_meta_from_fs(&meta) {
                Some(m) => m,
                None => return Ok(()),
            },
            Err(err) if err.kind() == ErrorKind::NotFound => {
                *self.last_mtime.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *self
                    .last_file_meta
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                if !self.services.read().is_empty() {
                    self.replace_services(&[]);
                }
                return Ok(());
            }
            Err(_) => return Ok(()),
        };
        {
            let cached_meta = self
                .last_file_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let cached_mtime = self.last_mtime.lock().unwrap_or_else(|e| e.into_inner());
            if *cached_meta == Some(latest_meta) && *cached_mtime == Some(latest_meta.0) {
                return Ok(());
            }
        }

        self.load_from_file()?;
        *self.last_mtime.lock().unwrap_or_else(|e| e.into_inner()) = Some(latest_meta.0);
        *self
            .last_file_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(latest_meta);
        tracing::trace!("FileRegistry hot-reloaded from disk");
        Ok(())
    }

    /// Update the cached mtime and `(mtime, len)` to the current file metadata.
    pub(super) fn update_mtime(&self) -> TransportResult<()> {
        let path = self.registry_file_path();
        if !path.exists() {
            *self.last_mtime.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *self
                .last_file_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(());
        }

        let Ok(meta) = fs::metadata(&path) else {
            return Ok(());
        };
        let Some(file_meta) = file_meta_from_fs(&meta) else {
            return Ok(());
        };

        *self.last_mtime.lock().unwrap_or_else(|e| e.into_inner()) = Some(file_meta.0);
        *self
            .last_file_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(file_meta);
        Ok(())
    }

    /// Force a reload from disk, unless a write transaction currently owns
    /// `write_lock`. Replacing the shared map while a transaction has an
    /// unflushed mutation in it would lose that mutation: the transaction's
    /// flush later reads `list_all_in_memory()` and would persist the stale
    /// baseline instead. Deferring the reload here is safe because the writer
    /// publishes correct content itself before releasing `write_lock`.
    pub(super) fn force_reload_from_file(&self) -> TransportResult<Vec<ServiceEntry>> {
        match self.write_lock.try_lock() {
            Ok(guard) => drop(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(self.list_all_in_memory()),
        }
        self.force_reload_from_file_inner()
    }

    /// Reload from disk without checking `write_lock`. Must only be called
    /// from inside `with_write_transaction`, which already holds `write_lock`
    /// (a `std::sync::Mutex` is not re-entrant, so the guarded wrapper above
    /// cannot be used there).
    pub(super) fn force_reload_from_file_inner(&self) -> TransportResult<Vec<ServiceEntry>> {
        let _reload_guard = self.reload_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.load_from_file()?;
        self.update_mtime()?;
        Ok(self.list_all_in_memory())
    }

    pub(super) fn flush_to_file_after_transaction(
        &self,
        raw_baseline: &[ServiceEntry],
        overlayed_baseline: &[ServiceEntry],
        baseline_meta: Option<(SystemTime, u64)>,
        force_reconcile: bool,
    ) -> TransportResult<()> {
        // Mutation paths reload before applying their in-memory change. Do
        // not hot-reload again here: doing so can overwrite the just-mutated
        // row with the stale on-disk snapshot (#1088).
        let local_entries: Vec<ServiceEntry> = self.list_all_in_memory();
        let entries = self.reconcile_unlocked_writer_changes(
            raw_baseline,
            overlayed_baseline,
            baseline_meta,
            force_reconcile,
            local_entries,
        )?;
        let content = serde_json::to_string(&entries).map_err(|e| {
            TransportError::Serialization(format!("failed to serialize registry: {}", e))
        })?;

        let path = self.registry_file_path();
        self.write_atomic(&path, content)?;
        self.replace_services(&entries);

        let _ = self.update_mtime();
        if std::env::var_os("DCC_MCP_REGISTRY_VERIFY_WRITES").is_some() {
            self.warn_if_post_write_clobbered(&entries);
        }

        Ok(())
    }

    pub(super) fn rollback_failed_transaction(
        &self,
        baseline_entries: &[ServiceEntry],
        baseline_owned_sentinels: &HashSet<ServiceKey>,
    ) {
        let rollback_entries = match self.read_entries_from_file() {
            Ok(mut entries) => {
                overlay_heartbeats_read_only(&self.registry_dir, &mut entries);
                entries
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    path = %self.registry_file_path().display(),
                    "FileRegistry could not reload durable snapshot after failed write; restoring pre-transaction snapshot"
                );
                baseline_entries.to_vec()
            }
        };

        self.replace_services(&rollback_entries);
        self.reconcile_sentinels_after_rollback(&rollback_entries, baseline_owned_sentinels);
        let _ = self.update_mtime();
    }

    fn reconcile_unlocked_writer_changes(
        &self,
        raw_baseline: &[ServiceEntry],
        overlayed_baseline: &[ServiceEntry],
        baseline_meta: Option<(SystemTime, u64)>,
        force_reconcile: bool,
        local_entries: Vec<ServiceEntry>,
    ) -> TransportResult<Vec<ServiceEntry>> {
        if !force_reconcile {
            let current_meta = self.read_current_file_meta();
            if current_meta == baseline_meta {
                return Ok(local_entries);
            }
        }

        let disk_entries = self.read_entries_from_file()?;
        let raw_baseline_map = entries_to_map(raw_baseline.iter().cloned());
        let disk_map = entries_to_map(disk_entries);
        if maps_equal(&raw_baseline_map, &disk_map) {
            return Ok(local_entries);
        }

        tracing::warn!(
            path = %self.registry_file_path().display(),
            baseline_count = raw_baseline_map.len(),
            disk_count = disk_map.len(),
            local_count = local_entries.len(),
            "legacy unlocked writer detected while FileRegistry held services.lock; merging registry snapshots"
        );

        let overlayed_baseline_map = entries_to_map(overlayed_baseline.iter().cloned());
        let local_map = entries_to_map(local_entries);
        let mut merged = raw_baseline_map.clone();
        for (key, disk_entry) in disk_map {
            merged.insert(key, disk_entry);
        }

        for (key, local_entry) in &local_map {
            let locally_modified = match overlayed_baseline_map.get(key) {
                None => true,
                Some(base_entry) => {
                    !entries_equal_excluding_heartbeat(base_entry, local_entry)
                        || local_entry.last_heartbeat < base_entry.last_heartbeat
                }
            };
            if locally_modified {
                merged.insert(key.clone(), local_entry.clone());
            } else if let Some(merged_entry) = merged.get_mut(key)
                && local_entry.last_heartbeat > merged_entry.last_heartbeat
            {
                merged_entry.last_heartbeat = local_entry.last_heartbeat;
            }
        }

        for key in raw_baseline_map.keys() {
            if !local_map.contains_key(key) {
                merged.remove(key);
            }
        }

        Ok(merged.into_values().collect())
    }

    fn warn_if_post_write_clobbered(&self, intended_entries: &[ServiceEntry]) {
        match self.read_entries_from_file() {
            Ok(entries) => {
                if maps_equal(
                    &entries_to_map(entries.iter().cloned()),
                    &entries_to_map(intended_entries.iter().cloned()),
                ) {
                    return;
                }
                tracing::warn!(
                    path = %self.registry_file_path().display(),
                    intended_count = intended_entries.len(),
                    disk_count = entries.len(),
                    "legacy unlocked writer detected after FileRegistry write; services.json no longer matches committed snapshot"
                );
            }
            Err(err) => tracing::warn!(
                error = %err,
                path = %self.registry_file_path().display(),
                "FileRegistry could not verify services.json after write"
            ),
        }
    }

    /// Atomically write `content` to `path` using a stable per-process temp file + rename.
    fn write_atomic(&self, path: &Path, content: String) -> TransportResult<()> {
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        ensure_registry_dir(dir)?;
        let pid = std::process::id();
        let temp_path = dir.join(format!(".tmp.{pid}.services.json"));

        let mut file = match OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temp_path)
        {
            Ok(file) => file,
            Err(e) => {
                let _ = fs::remove_file(&temp_path);
                return Err(TransportError::RegistryFile(format!(
                    "failed to open temp file {}: {}",
                    temp_path.display(),
                    e
                )));
            }
        };

        if let Err(e) = file.write_all(content.as_bytes()) {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return Err(TransportError::RegistryFile(format!(
                "failed to write temp file {}: {}",
                temp_path.display(),
                e
            )));
        }

        #[cfg(test)]
        if let Err(e) = run_before_temp_sync_hook(dir, &temp_path) {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return Err(TransportError::RegistryFile(format!(
                "failed to sync temp file {}: {}",
                temp_path.display(),
                e
            )));
        }

        if let Err(e) = file.sync_data() {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return Err(TransportError::RegistryFile(format!(
                "failed to sync temp file {}: {}",
                temp_path.display(),
                e
            )));
        }
        drop(file);

        const MAX_ATTEMPTS: u32 = 8;
        const BACKOFF_MS: u64 = 10;
        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..MAX_ATTEMPTS {
            match fs::rename(&temp_path, path) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(BACKOFF_MS * (attempt as u64 + 1)));
                }
            }
        }
        let _ = fs::remove_file(&temp_path);
        Err(TransportError::RegistryFile(format!(
            "failed to rename {} -> {} after {} attempts: {}",
            temp_path.display(),
            path.display(),
            MAX_ATTEMPTS,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        )))
    }

    /// Load services from `services.json` into memory and overlay `.hb` timestamps.
    pub(super) fn load_from_file(&self) -> TransportResult<()> {
        let mut entries = self.read_entries_from_file()?;
        overlay_heartbeats_read_only(&self.registry_dir, &mut entries);
        let current = entries_to_map(self.list_all_in_memory());
        let loaded = entries_to_map(entries.iter().cloned());
        let (added, removed) = membership_delta(&current, &loaded);
        if entries.is_empty() && !self.services.read().is_empty() {
            tracing::warn!(
                path = %self.registry_file_path().display(),
                "FileRegistry registry file missing or empty; clearing in-memory snapshot"
            );
        }
        self.replace_services(&entries);
        if added > 0 || removed > 0 {
            tracing::debug!(
                count = loaded.len(),
                added,
                removed,
                "registry membership changed"
            );
        }
        Ok(())
    }

    pub(super) fn read_entries_from_file(&self) -> TransportResult<Vec<ServiceEntry>> {
        let path = self.registry_file_path();
        let Some(content) = Self::read_with_retry(&path)? else {
            return Ok(Vec::new());
        };

        if content.trim().is_empty() {
            return Ok(Vec::new());
        }

        if Self::looks_like_zero_padded_empty_registry(&content) {
            self.quarantine_zero_padded_registry_file(&path, content.len());
            return Ok(Vec::new());
        }

        match parse_registry_entries(&content) {
            Ok(entries) => Ok(entries),
            Err(RegistryParseError::Json(e)) => {
                self.quarantine_corrupted_registry_file(&path, &e);
                Ok(Vec::new())
            }
            Err(RegistryParseError::UnsupportedSchema {
                received,
                supported,
            }) => {
                tracing::warn!(
                    path = %path.display(),
                    received,
                    supported,
                    "FileRegistry: registry schema is newer than this build; preserving the file without loading it"
                );
                Err(TransportError::UnsupportedServiceEntrySchemaVersion {
                    received,
                    supported,
                })
            }
        }
    }

    fn looks_like_zero_padded_empty_registry(content: &str) -> bool {
        content.as_bytes().contains(&0)
            && content
                .bytes()
                .all(|byte| byte == 0 || byte.is_ascii_whitespace())
    }

    fn quarantine_zero_padded_registry_file(&self, path: &Path, bytes: usize) {
        let ts = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let quarantined = path.with_extension(format!("json.corrupted-{ts}"));
        match fs::rename(path, &quarantined) {
            Ok(()) => tracing::warn!(
                path = %path.display(),
                quarantined = %quarantined.display(),
                bytes,
                "FileRegistry: registry file looked like a zero-padded NTFS artefact; quarantined and starting empty"
            ),
            Err(error) => tracing::warn!(
                path = %path.display(),
                quarantined = %quarantined.display(),
                bytes,
                error = %error,
                "FileRegistry: registry file looked like a zero-padded NTFS artefact; failed to quarantine but starting empty"
            ),
        }
    }

    fn quarantine_corrupted_registry_file(&self, path: &Path, error: &serde_json::Error) {
        let ts = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let quarantined = path.with_extension(format!("json.corrupted-{ts}"));
        match fs::rename(path, &quarantined) {
            Ok(()) => tracing::warn!(
                path = %path.display(),
                quarantined = %quarantined.display(),
                %error,
                "FileRegistry: failed to parse registry file; quarantined and starting empty"
            ),
            Err(rename_error) => tracing::warn!(
                path = %path.display(),
                quarantined = %quarantined.display(),
                %error,
                rename_error = %rename_error,
                "FileRegistry: failed to parse registry file; failed to quarantine but starting empty"
            ),
        }
    }

    fn read_with_retry(path: &PathBuf) -> TransportResult<Option<String>> {
        const MAX_ATTEMPTS: u32 = 5;
        const BACKOFF_MS: u64 = 5;
        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..MAX_ATTEMPTS {
            match fs::read_to_string(path) {
                Ok(s) => return Ok(Some(s)),
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(BACKOFF_MS * (attempt as u64 + 1)));
                }
            }
        }
        Err(TransportError::RegistryFile(format!(
            "failed to read {} after {} attempts: {}",
            path.display(),
            MAX_ATTEMPTS,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        )))
    }
}
