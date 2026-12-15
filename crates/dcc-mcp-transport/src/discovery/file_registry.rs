//! File-based service registry.
//!
//! Stores service entries as JSON in a registry directory.
//! Uses `(dcc_type, instance_id)` as key to support multiple instances per DCC type.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use dashmap::DashMap;
use fs4::{FileExt, TryLockError};
use parking_lot::RwLock;
use tracing;

use super::entry_patch;
use super::types::{
    GATEWAY_SENTINEL_DCC_TYPE, ServiceEntry, ServiceKey, ServiceSnapshot, ServiceStatus,
};
use crate::error::{TransportError, TransportResult};

mod diagnostics;
mod heartbeat;
mod io;
mod membership;
mod prune;
mod snapshot;

/// File name for the registry JSON.
const REGISTRY_FILE: &str = "services.json";
const REGISTRY_LOCK_FILE: &str = "services.lock";
const LOCKS_DIR: &str = "locks";
const REGISTRY_LOCK_TIMEOUT_ENV: &str = "DCC_MCP_REGISTRY_LOCK_TIMEOUT_MS";
const REGISTRY_LOCK_BACKOFF_ENV: &str = "DCC_MCP_REGISTRY_LOCK_BACKOFF_MS";
const DEFAULT_REGISTRY_LOCK_TIMEOUT_MS: u64 = 2_000;
const DEFAULT_REGISTRY_LOCK_BACKOFF_MS: u64 = 10;

type EntryMap = HashMap<ServiceKey, ServiceEntry>;

fn env_duration_ms(name: &str, default_ms: u64) -> Duration {
    let ms = std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default_ms);
    Duration::from_millis(ms)
}

fn elapsed_ms(elapsed: Duration) -> u64 {
    elapsed.as_millis().min(u64::MAX as u128) as u64
}

/// Read aggregate write-transaction diagnostics from durable writer records.
///
/// The reader only removes stale diagnostic records within a bounded budget.
#[must_use]
pub fn registry_write_diagnostics(registry_dir: &Path) -> diagnostics::WriteDiagnosticsSnapshot {
    diagnostics::snapshot(registry_dir)
}

fn entries_to_map(entries: impl IntoIterator<Item = ServiceEntry>) -> EntryMap {
    entries
        .into_iter()
        .map(|entry| (entry.key(), entry))
        .collect()
}

fn maps_equal(left: &EntryMap, right: &EntryMap) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(key, entry)| right.get(key) == Some(entry))
}

fn entries_equal_excluding_heartbeat(left: &ServiceEntry, right: &ServiceEntry) -> bool {
    let ServiceEntry {
        schema_version: l_schema_version,
        dcc_type: l_dcc_type,
        instance_id: l_instance_id,
        host: l_host,
        port: l_port,
        transport_address: l_transport_address,
        version: l_version,
        adapter_version: l_adapter_version,
        adapter_dcc: l_adapter_dcc,
        scene: l_scene,
        documents: l_documents,
        pid: l_pid,
        host_pid: l_host_pid,
        sentinel_path: l_sentinel_path,
        launch_id: l_launch_id,
        parent_pid: l_parent_pid,
        role: l_role,
        started_at: l_started_at,
        display_name: l_display_name,
        metadata: l_metadata,
        extras: l_extras,
        registered_at: l_registered_at,
        last_heartbeat: _,
        status: l_status,
        capacity: l_capacity,
        lease_owner: l_lease_owner,
        current_job_id: l_current_job_id,
        lease_expires_at: l_lease_expires_at,
    } = left;
    let ServiceEntry {
        schema_version: r_schema_version,
        dcc_type: r_dcc_type,
        instance_id: r_instance_id,
        host: r_host,
        port: r_port,
        transport_address: r_transport_address,
        version: r_version,
        adapter_version: r_adapter_version,
        adapter_dcc: r_adapter_dcc,
        scene: r_scene,
        documents: r_documents,
        pid: r_pid,
        host_pid: r_host_pid,
        sentinel_path: r_sentinel_path,
        launch_id: r_launch_id,
        parent_pid: r_parent_pid,
        role: r_role,
        started_at: r_started_at,
        display_name: r_display_name,
        metadata: r_metadata,
        extras: r_extras,
        registered_at: r_registered_at,
        last_heartbeat: _,
        status: r_status,
        capacity: r_capacity,
        lease_owner: r_lease_owner,
        current_job_id: r_current_job_id,
        lease_expires_at: r_lease_expires_at,
    } = right;

    l_schema_version == r_schema_version
        && l_dcc_type == r_dcc_type
        && l_instance_id == r_instance_id
        && l_host == r_host
        && l_port == r_port
        && l_transport_address == r_transport_address
        && l_version == r_version
        && l_adapter_version == r_adapter_version
        && l_adapter_dcc == r_adapter_dcc
        && l_scene == r_scene
        && l_documents == r_documents
        && l_pid == r_pid
        && l_host_pid == r_host_pid
        && l_sentinel_path == r_sentinel_path
        && l_launch_id == r_launch_id
        && l_parent_pid == r_parent_pid
        && l_role == r_role
        && l_started_at == r_started_at
        && l_display_name == r_display_name
        && l_metadata == r_metadata
        && l_extras == r_extras
        && l_registered_at == r_registered_at
        && l_status == r_status
        && l_capacity == r_capacity
        && l_lease_owner == r_lease_owner
        && l_current_job_id == r_current_job_id
        && l_lease_expires_at == r_lease_expires_at
}

const REG_PENDING: u8 = 0;
const REG_CANCELLED: u8 = 1;
const REG_REGISTERED: u8 = 2;

/// Cancellation token synchronizing [`FileRegistry::register_cancellable_async`]
/// with drop-guard cleanup across `spawn_blocking` scheduling and
/// `services.lock` contention (`R2-P1-13`).
#[derive(Debug)]
pub struct RegistrationCancelToken {
    state: AtomicU8,
}

impl RegistrationCancelToken {
    /// Create a new token in the `PENDING` state.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: AtomicU8::new(REG_PENDING),
        })
    }

    /// Return `true` if [`Self::cancel`] has already been called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == REG_CANCELLED
    }

    /// Cancel an in-flight registration or mark a committed one for deregister.
    ///
    /// Returns `true` iff the registration had already committed (`REGISTERED`),
    /// meaning the caller must deregister the committed key.
    pub fn cancel(&self) -> bool {
        self.state.swap(REG_CANCELLED, Ordering::AcqRel) == REG_REGISTERED
    }

    fn claim_registered(&self) -> Result<(), u8> {
        self.state
            .compare_exchange(
                REG_PENDING,
                REG_REGISTERED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(|_| ())
    }
}

fn ensure_registry_dir(path: &Path) -> TransportResult<()> {
    fs::create_dir_all(path).map_err(|e| {
        TransportError::RegistryFile(format!(
            "failed to create registry dir {}: {}",
            path.display(),
            e
        ))
    })
}

#[cfg(test)]
type BeforeFlushHook = Box<dyn FnOnce() + Send + 'static>;

#[cfg(test)]
static BEFORE_TRANSACTION_FLUSH_HOOKS: Mutex<Option<HashMap<PathBuf, BeforeFlushHook>>> =
    Mutex::new(None);

#[cfg(test)]
type BeforeTempSyncHook = Box<dyn FnOnce(&Path) -> std::io::Result<()> + Send + 'static>;

#[cfg(test)]
static BEFORE_TEMP_SYNC_HOOKS: Mutex<Option<HashMap<PathBuf, BeforeTempSyncHook>>> =
    Mutex::new(None);

#[cfg(test)]
fn set_before_transaction_flush_hook(registry_dir: &Path, hook: impl FnOnce() + Send + 'static) {
    let mut slot = BEFORE_TRANSACTION_FLUSH_HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert_with(HashMap::new)
        .insert(registry_dir.to_path_buf(), Box::new(hook));
}

#[cfg(test)]
fn run_before_transaction_flush_hook(registry_dir: &Path) -> bool {
    let hook = {
        let mut slot = BEFORE_TRANSACTION_FLUSH_HOOKS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.as_mut().and_then(|map| map.remove(registry_dir))
    };
    if let Some(hook) = hook {
        hook();
        true
    } else {
        false
    }
}

#[cfg(test)]
fn set_before_temp_sync_hook(
    registry_dir: &Path,
    hook: impl FnOnce(&Path) -> std::io::Result<()> + Send + 'static,
) {
    let mut slot = BEFORE_TEMP_SYNC_HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert_with(HashMap::new)
        .insert(registry_dir.to_path_buf(), Box::new(hook));
}

#[cfg(test)]
fn run_before_temp_sync_hook(registry_dir: &Path, temp_path: &Path) -> std::io::Result<()> {
    let hook = {
        let mut slot = BEFORE_TEMP_SYNC_HOOKS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.as_mut().and_then(|map| map.remove(registry_dir))
    };
    if let Some(hook) = hook {
        hook(temp_path)?;
    }
    Ok(())
}

/// File-based service registry with instance-level keying.
///
/// Key improvement over the Python implementation: uses `(dcc_type, instance_id)` as key
/// instead of `dcc_type` alone, enabling multiple instances of the same DCC type.
///
/// **Hot-reload feature**: Detects external writes to `services.json` via mtime+len tracking.
/// Heartbeats are stored in per-instance `.hb` files so 5-second ticks never rewrite
/// `services.json` or invalidate readers' mtime caches.
pub struct FileRegistry {
    /// In-memory cache of services. Whole-map publication keeps concurrent
    /// readers from observing an empty or partially rebuilt registry snapshot.
    services: RwLock<EntryMap>,
    /// Cached immutable snapshot vector for O(1) `Arc` cloning on read paths.
    snapshot: RwLock<Arc<Vec<ServiceEntry>>>,
    /// Directory where registry file is stored.
    registry_dir: PathBuf,
    /// Sentinel lock files owned by entries registered in this process.
    sentinel_handles: DashMap<ServiceKey, File>,
    /// Cached open `.hb` file handles keyed by service identity.
    hb_handles: DashMap<ServiceKey, Mutex<heartbeat::CachedHbHandle>>,
    /// Monotonic generation counter assigned to opened `.hb` handles.
    next_hb_gen: AtomicU64,
    /// Last-seen modification time of `services.json`.
    last_mtime: Mutex<Option<SystemTime>>,
    /// Last-seen `(mtime, len)` of `services.json` to skip redundant reloads/reconciles.
    last_file_meta: Mutex<Option<(SystemTime, u64)>>,
    /// Single-flight guard serialising hot-reloads from disk.
    reload_lock: Mutex<()>,
    /// Serialises concurrent in-process write transactions so they share a single
    /// stable temp filename (`.tmp.<pid>.services.json`) instead of
    /// generating a fresh `(pid, tid, seq)` path per write (issue #853).
    write_lock: Mutex<()>,
    /// Number of durable write transactions committed by this handle.
    #[cfg(test)]
    committed_write_transactions: std::sync::atomic::AtomicUsize,
    /// Maximum time a write transaction may wait for the in-process mutex and
    /// cross-process `services.lock` before returning an observable error.
    write_lock_timeout: Duration,
    /// Sleep interval between bounded try-lock attempts.
    write_lock_backoff: Duration,
    /// Durable writer-scoped diagnostics shared across registry handles.
    write_diagnostics: Mutex<diagnostics::WriterDiagnostics>,
}

#[path = "file_registry_read_only.rs"]
mod file_registry_read_only;

impl FileRegistry {
    /// Read persisted rows without creating directories, locking, pruning or repairing files.
    /// Rows are an unverified snapshot; their process liveness is not checked.
    pub fn read_snapshot(registry_dir: &Path) -> TransportResult<Vec<ServiceEntry>> {
        snapshot::read_snapshot(&registry_dir.join(REGISTRY_FILE))
    }

    /// Read live rows without mutating the registry.
    pub fn read_alive_read_only(
        registry_dir: &Path,
    ) -> TransportResult<(Vec<ServiceEntry>, usize)> {
        file_registry_read_only::read_alive_read_only(registry_dir)
    }

    /// Read live rows from read-only legacy registries.
    ///
    /// Hosts that embed an older Core register in these directories. Each row
    /// is tagged with `extras["source_meta"]` (`registry: "legacy"` and its
    /// `registry_dir`); unreadable directories are skipped.
    #[must_use]
    pub fn read_alive_legacy(registry_dirs: &[PathBuf]) -> Vec<ServiceEntry> {
        file_registry_read_only::read_alive_legacy(registry_dirs)
    }

    /// Create a new file registry at the given directory.
    pub fn new(registry_dir: impl Into<PathBuf>) -> TransportResult<Self> {
        Self::new_with_lock_policy(
            registry_dir,
            env_duration_ms(REGISTRY_LOCK_TIMEOUT_ENV, DEFAULT_REGISTRY_LOCK_TIMEOUT_MS),
            env_duration_ms(REGISTRY_LOCK_BACKOFF_ENV, DEFAULT_REGISTRY_LOCK_BACKOFF_MS),
        )
    }

    /// Return the directory shared by registry-adjacent durable state.
    #[must_use]
    pub fn registry_dir(&self) -> &Path {
        &self.registry_dir
    }

    /// Return a snapshot of write-transaction diagnostics.
    #[must_use]
    pub fn write_diagnostics(&self) -> diagnostics::WriteDiagnosticsSnapshot {
        diagnostics::snapshot(&self.registry_dir)
    }

    pub fn owns_sentinel(&self, key: &ServiceKey) -> bool {
        self.sentinel_handles.contains_key(key)
    }

    fn new_with_lock_policy(
        registry_dir: impl Into<PathBuf>,
        write_lock_timeout: Duration,
        write_lock_backoff: Duration,
    ) -> TransportResult<Self> {
        let registry_dir = registry_dir.into();
        ensure_registry_dir(&registry_dir)?;

        let write_diagnostics = diagnostics::WriterDiagnostics::new(&registry_dir);
        let registry = Self {
            services: RwLock::new(EntryMap::new()),
            snapshot: RwLock::new(Arc::new(Vec::new())),
            registry_dir,
            sentinel_handles: DashMap::new(),
            hb_handles: DashMap::new(),
            next_hb_gen: AtomicU64::new(1),
            last_mtime: Mutex::new(None),
            last_file_meta: Mutex::new(None),
            reload_lock: Mutex::new(()),
            write_lock: Mutex::new(()),
            #[cfg(test)]
            committed_write_transactions: std::sync::atomic::AtomicUsize::new(0),
            write_lock_timeout,
            write_lock_backoff: write_lock_backoff.max(Duration::from_millis(1)),
            write_diagnostics: Mutex::new(write_diagnostics),
        };

        registry.load_from_file()?;
        registry.update_mtime()?;

        Ok(registry)
    }

    /// Reload from disk when `services.json` changed in another process.
    pub fn refresh_from_disk(&self) -> TransportResult<()> {
        self.force_reload_from_file().map(|_| ())
    }

    fn locks_dir(&self) -> PathBuf {
        self.registry_dir.join(LOCKS_DIR)
    }

    fn registry_lock_path(&self) -> PathBuf {
        self.registry_dir.join(REGISTRY_LOCK_FILE)
    }

    fn with_write_transaction<T>(
        &self,
        is_heartbeat: bool,
        op: impl FnOnce() -> TransportResult<(T, bool)>,
    ) -> TransportResult<T> {
        let started = Instant::now();
        let _guard = self.acquire_process_write_lock(started, is_heartbeat)?;
        ensure_registry_dir(&self.registry_dir)?;
        let path = self.registry_lock_path();
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| {
                TransportError::RegistryFile(format!(
                    "failed to open registry lock {}: {}",
                    path.display(),
                    e
                ))
            })?;
        let registry_lock_started = Instant::now();
        self.acquire_registry_file_lock(
            &file,
            &path,
            started,
            registry_lock_started,
            is_heartbeat,
        )?;
        self.record_write_event(diagnostics::WriterUpdate {
            is_heartbeat,
            is_registry_lock: true,
            lock_timeout: false,
            lock_wait_ms: Some(elapsed_ms(registry_lock_started.elapsed())),
            heartbeat_write_ms: None,
        });

        let result = (|| {
            let baseline_meta = self.read_current_file_meta();
            let raw_baseline = self.read_entries_from_file()?;
            // This call is inside `with_write_transaction`, which already
            // holds `write_lock`; use the inner variant to avoid a deadlock
            // on the non-reentrant mutex.
            let baseline = self.force_reload_from_file_inner()?;
            let baseline_owned_sentinels = self.owned_sentinel_keys();
            let (value, changed) = match op() {
                Ok(result) => result,
                Err(err) => {
                    self.rollback_failed_transaction(&baseline, &baseline_owned_sentinels);
                    return Err(err);
                }
            };
            if changed {
                #[cfg(test)]
                let force_reconcile = run_before_transaction_flush_hook(&self.registry_dir);
                #[cfg(not(test))]
                let force_reconcile = false;
                if let Err(err) = self.flush_to_file_after_transaction(
                    &raw_baseline,
                    &baseline,
                    baseline_meta,
                    force_reconcile,
                ) {
                    self.rollback_failed_transaction(&baseline, &baseline_owned_sentinels);
                    return Err(err);
                }
                #[cfg(test)]
                self.committed_write_transactions
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(value)
        })();
        let unlock_result = file.unlock().map_err(|e| {
            TransportError::RegistryFile(format!(
                "failed to unlock registry {}: {}",
                path.display(),
                e
            ))
        });

        match (result, unlock_result) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(err), _) => Err(err),
            (Ok(_), Err(err)) => Err(err),
        }
    }

    fn acquire_process_write_lock(
        &self,
        started: Instant,
        is_heartbeat: bool,
    ) -> TransportResult<MutexGuard<'_, ()>> {
        loop {
            match self.write_lock.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(std::sync::TryLockError::Poisoned(err)) => return Ok(err.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    self.sleep_or_timeout(
                        started,
                        started,
                        "in-process registry mutex",
                        is_heartbeat,
                        false,
                    )?;
                }
            }
        }
    }

    fn acquire_registry_file_lock(
        &self,
        file: &File,
        path: &Path,
        started: Instant,
        lock_wait_started: Instant,
        is_heartbeat: bool,
    ) -> TransportResult<()> {
        loop {
            match FileExt::try_lock(file) {
                Ok(()) => return Ok(()),
                Err(TryLockError::WouldBlock) => {
                    self.sleep_or_timeout(
                        started,
                        lock_wait_started,
                        "registry lock file",
                        is_heartbeat,
                        true,
                    )?;
                }
                Err(TryLockError::Error(err)) => {
                    return Err(TransportError::RegistryFile(format!(
                        "failed to lock registry {}: {}",
                        path.display(),
                        err
                    )));
                }
            }
        }
    }

    fn sleep_or_timeout(
        &self,
        started: Instant,
        lock_wait_started: Instant,
        target: &str,
        is_heartbeat: bool,
        is_registry_lock: bool,
    ) -> TransportResult<()> {
        let elapsed = started.elapsed();
        if elapsed >= self.write_lock_timeout {
            let decision = self.record_write_event(diagnostics::WriterUpdate {
                is_heartbeat,
                is_registry_lock,
                lock_timeout: true,
                lock_wait_ms: Some(elapsed_ms(lock_wait_started.elapsed())),
                heartbeat_write_ms: None,
            });
            if decision == diagnostics::WarningDecision::Emit {
                tracing::warn!(
                    waited_ms = elapsed_ms(lock_wait_started.elapsed()),
                    timeout_ms = self.write_lock_timeout.as_millis() as u64,
                    target,
                    "FileRegistry write transaction timed out waiting for lock"
                );
            }
            return Err(TransportError::RegistryFile(format!(
                "timed out waiting for {target} after {}ms",
                self.write_lock_timeout.as_millis()
            )));
        }

        let remaining = self.write_lock_timeout.saturating_sub(elapsed);
        std::thread::sleep(self.write_lock_backoff.min(remaining));
        Ok(())
    }

    fn record_write_event(
        &self,
        update: diagnostics::WriterUpdate,
    ) -> diagnostics::WarningDecision {
        let decision = {
            let mut diagnostics = self
                .write_diagnostics
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            diagnostics.record(update)
        };
        if update.is_registry_lock
            && update
                .lock_wait_ms
                .is_some_and(|ms| ms >= diagnostics::SLOW_WAIT_MS)
            && decision == diagnostics::WarningDecision::Emit
        {
            tracing::warn!(
                waited_ms = update.lock_wait_ms.unwrap_or(0),
                timeout_ms = self.write_lock_timeout.as_millis() as u64,
                "FileRegistry write transaction acquired registry lock after slow wait"
            );
        }
        decision
    }

    pub fn sentinel_path_for(&self, key: &ServiceKey) -> PathBuf {
        self.locks_dir()
            .join(format!("{}-{}.lock", key.dcc_type, key.instance_id))
    }

    fn apply_register_in_tx(&self, mut entry: ServiceEntry) -> TransportResult<()> {
        let key = entry.key();
        tracing::info!(
            dcc_type = %entry.dcc_type,
            instance_id = %entry.instance_id,
            host = %entry.host,
            port = entry.port,
            "registering service"
        );
        // Drop cached .hb handle and unlink any prior .hb file so the
        // newly registered `entry.last_heartbeat` is authoritative.
        self.remove_heartbeat_file(&key);
        let sentinel_path = self.sentinel_path_for(&key);
        if self.sentinel_handles.contains_key(&key) && sentinel_path.exists() {
            // Re-registering a row owned by this process must reuse the
            // existing sentinel handle (R2-P0-4).
            entry.sentinel_path = Some(sentinel_path);
        } else {
            if let Some((_, file)) = self.sentinel_handles.remove(&key) {
                let _ = file.unlock();
            }
            let (sentinel_path, sentinel_file) = self.create_sentinel(&key)?;
            entry.sentinel_path = Some(sentinel_path);
            self.sentinel_handles.insert(key.clone(), sentinel_file);
        }
        self.services.write().insert(key, entry);
        Ok(())
    }

    /// Register a service.
    pub fn register(&self, entry: ServiceEntry) -> TransportResult<()> {
        entry.validate_schema_version()?;
        self.with_write_transaction(false, || {
            self.apply_register_in_tx(entry)?;
            Ok(((), true))
        })
    }

    /// Register a service only if `token` remains `PENDING` once the write
    /// transaction lock is acquired (`R2-P1-13`).
    ///
    /// Returns `Ok(true)` if the service was registered, or `Ok(false)` if
    /// `token` was cancelled before or while waiting for the registry lock.
    pub fn register_if_pending(
        &self,
        entry: ServiceEntry,
        token: &RegistrationCancelToken,
    ) -> TransportResult<bool> {
        if token.is_cancelled() {
            return Ok(false);
        }
        entry.validate_schema_version()?;
        self.with_write_transaction(false, || {
            if token.claim_registered().is_err() {
                return Ok((false, false));
            }
            self.apply_register_in_tx(entry)?;
            Ok((true, true))
        })
    }

    /// Deregister a service by key.
    pub fn deregister(&self, key: &ServiceKey) -> TransportResult<Option<ServiceEntry>> {
        self.with_write_transaction(false, || {
            let removed = self.remove_entry(key);
            let changed = removed.is_some();
            Ok((removed, changed))
        })
    }

    /// Deregister an asynchronously observed row only if its owner has not refreshed it.
    pub fn deregister_if_unchanged(
        &self,
        observed: &ServiceEntry,
    ) -> TransportResult<Option<ServiceEntry>> {
        let key = observed.key();
        self.with_write_transaction(false, || {
            let unchanged = self.services.read().get(&key).is_some_and(|current| {
                current.registered_at == observed.registered_at
                    && current.last_heartbeat == observed.last_heartbeat
            });
            let removed = unchanged.then(|| self.remove_entry(&key)).flatten();
            let changed = removed.is_some();
            Ok((removed, changed))
        })
    }

    fn remove_entry(&self, key: &ServiceKey) -> Option<ServiceEntry> {
        let removed = self.services.write().remove(key);
        if let Some((_, file)) = self.sentinel_handles.remove(key) {
            let _ = file.unlock();
        }
        self.remove_heartbeat_file(key);
        if let Some(entry) = &removed
            && let Some(path) = &entry.sentinel_path
        {
            let _ = fs::remove_file(path);
        }
        if removed.is_some() {
            tracing::info!(
                dcc_type = %key.dcc_type,
                instance_id = %key.instance_id,
                "deregistered service"
            );
        }
        removed
    }

    /// Get a service entry by key (overlaid with any fresher `.hb` timestamp).
    pub fn get(&self, key: &ServiceKey) -> Option<ServiceEntry> {
        let mut entry = self.services.read().get(key).cloned()?;
        heartbeat::overlay_single_entry_from_hb(&self.registry_dir, &mut entry);
        Some(entry)
    }

    /// Return a cheap `Arc` snapshot of all registered services after checking
    /// for external `services.json` or `.hb` updates.
    pub fn snapshot(&self) -> Arc<Vec<ServiceEntry>> {
        let _ = self.reload_if_stale();
        self.refresh_in_memory_heartbeats();
        Arc::clone(&*self.snapshot.read())
    }

    /// List all instances for a given DCC type.
    pub fn list_instances(&self, dcc_type: &str) -> Vec<ServiceEntry> {
        let _ = self.reload_if_stale();
        self.refresh_in_memory_heartbeats();
        self.snapshot
            .read()
            .iter()
            .filter(|entry| entry.dcc_type == dcc_type)
            .cloned()
            .collect()
    }

    /// List all registered services.
    pub fn list_all(&self) -> Vec<ServiceEntry> {
        let _ = self.reload_if_stale();
        self.refresh_in_memory_heartbeats();
        self.snapshot.read().as_ref().clone()
    }

    fn list_all_in_memory(&self) -> Vec<ServiceEntry> {
        self.services.read().values().cloned().collect()
    }

    fn publish_snapshot_from_map(&self, map: &EntryMap) {
        let entries: Vec<ServiceEntry> = map.values().cloned().collect();
        let previous = std::mem::replace(&mut *self.snapshot.write(), Arc::new(entries));
        drop(previous);
    }

    fn replace_services(&self, entries: &[ServiceEntry]) {
        let replacement = entries_to_map(entries.iter().cloned());
        let snap = Arc::new(entries.to_vec());
        let previous = std::mem::replace(&mut *self.services.write(), replacement);
        let previous_snap = std::mem::replace(&mut *self.snapshot.write(), snap);
        drop(previous);
        drop(previous_snap);
    }

    /// Update status for a service.
    pub fn update_status(&self, key: &ServiceKey, status: ServiceStatus) -> TransportResult<bool> {
        self.with_write_transaction(false, || {
            let found = if let Some(entry) = self.services.write().get_mut(key) {
                entry.status = status;
                true
            } else {
                false
            };
            Ok((found, found))
        })
    }

    /// Update an asynchronously observed row only when it has not changed.
    pub fn update_status_if_unchanged(
        &self,
        observed: &ServiceEntry,
        status: ServiceStatus,
    ) -> TransportResult<bool> {
        let key = observed.key();
        self.with_write_transaction(false, || {
            let mut services = self.services.write();
            let unchanged = services
                .get(&key)
                .is_some_and(|current| current == observed);
            if unchanged && let Some(entry) = services.get_mut(&key) {
                entry.status = status;
            }
            Ok((unchanged, unchanged))
        })
    }

    /// Acquire an optional pool lease for an idle instance.
    pub fn acquire_lease(
        &self,
        dcc_type: &str,
        instance_id: Option<&str>,
        owner: impl Into<String>,
        current_job_id: Option<String>,
        ttl: Option<Duration>,
    ) -> TransportResult<Option<ServiceEntry>> {
        let owner = owner.into();
        self.with_write_transaction(false, || {
            let now = SystemTime::now();
            let expires_at = ttl.map(|duration| now + duration);
            let mut selected: Option<ServiceEntry> = None;
            let mut changed = false;

            for entry in self.services.write().values_mut() {
                if entry.lease_expired(now) {
                    entry.clear_lease();
                    changed = true;
                }
                if selected.is_some() || !entry.dcc_type.eq_ignore_ascii_case(dcc_type) {
                    continue;
                }
                if let Some(id) = instance_id {
                    let full = entry.instance_id.to_string();
                    if full != id && !full.starts_with(id) {
                        continue;
                    }
                }
                if entry.status == ServiceStatus::Available && entry.lease_owner.is_none() {
                    entry.acquire_lease(owner.clone(), current_job_id.clone(), expires_at);
                    selected = Some(entry.clone());
                    changed = true;
                }
            }

            Ok((selected, changed))
        })
    }

    /// Release a pool lease only when `owner` matches the current holder.
    pub fn release_lease(
        &self,
        key: &ServiceKey,
        owner: Option<&str>,
    ) -> TransportResult<Option<ServiceEntry>> {
        self.with_write_transaction(false, || {
            let released = if let Some(entry) = self.services.write().get_mut(key) {
                let owner_matches =
                    owner.is_some_and(|expected| entry.lease_owner.as_deref() == Some(expected));
                if owner_matches && entry.lease_owner.is_some() {
                    entry.clear_lease();
                    Some(entry.clone())
                } else {
                    None
                }
            } else {
                None
            };
            let changed = released.is_some();
            Ok((released, changed))
        })
    }

    /// Apply live service metadata and refresh its heartbeat in one write transaction.
    pub fn update_snapshot(
        &self,
        key: &ServiceKey,
        snapshot: ServiceSnapshot<'_>,
    ) -> TransportResult<bool> {
        self.with_write_transaction(false, || {
            let mut services = self.services.write();
            let Some(entry) = services.get_mut(key) else {
                return Ok((false, false));
            };
            entry_patch::apply_snapshot(entry, &snapshot);
            Ok((true, true))
        })
    }

    /// Mutate a registered service entry in place within a single write transaction.
    ///
    /// Reloads from disk inside `services.lock` before invoking `patch`, preserves the
    /// existing sentinel lock and `.hb` file, and returns `Ok(false)` if `key` is absent.
    pub fn patch_entry(
        &self,
        key: &ServiceKey,
        patch: impl FnOnce(&mut ServiceEntry) -> bool,
    ) -> TransportResult<bool> {
        self.with_write_transaction(false, || {
            let mut services = self.services.write();
            let Some(entry) = services.get_mut(key) else {
                return Ok((false, false));
            };
            let changed = patch(entry);
            Ok((true, changed))
        })
    }

    /// Set the registered service owner's OS process ID.
    pub fn set_pid(&self, key: &ServiceKey, pid: u32) -> TransportResult<bool> {
        self.with_write_transaction(false, || {
            let found = if let Some(entry) = self.services.write().get_mut(key) {
                entry.pid = Some(pid);
                entry.touch();
                true
            } else {
                false
            };
            Ok((found, found))
        })
    }

    /// Remove stale services (no heartbeat within timeout).
    ///
    /// The gateway sentinel entry ([`GATEWAY_SENTINEL_DCC_TYPE`]) is never
    /// evicted here (issue #230).
    pub fn cleanup_stale(&self, timeout: Duration) -> TransportResult<usize> {
        self.with_write_transaction(false, || {
            let stale_keys: Vec<ServiceKey> = {
                let services = self.services.read();
                services
                    .values()
                    .filter(|entry| {
                        if entry.dcc_type == GATEWAY_SENTINEL_DCC_TYPE {
                            return false;
                        }
                        let mut candidate = (*entry).clone();
                        heartbeat::overlay_single_entry_from_hb(&self.registry_dir, &mut candidate);
                        candidate.is_stale(timeout)
                    })
                    .map(ServiceEntry::key)
                    .collect()
            };

            let count = stale_keys.len();
            for key in &stale_keys {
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
                    "removed stale service"
                );
            }

            Ok((count, count > 0))
        })
    }

    /// Get the number of registered services.
    pub fn len(&self) -> usize {
        self.services.read().len()
    }

    /// Check if the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.services.read().is_empty()
    }
}

#[cfg(test)]
#[path = "file_registry_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "file_registry/diagnostics_tests.rs"]
mod diagnostics_tests;

#[cfg(test)]
#[path = "file_registry/heartbeat_tests.rs"]
mod heartbeat_tests;

#[cfg(test)]
#[path = "file_registry/prune_tests.rs"]
mod prune_tests;

#[cfg(test)]
mod logging_tests;

#[cfg(test)]
mod snapshot_tests;
