//! Gateway-level non-blocking snapshot cache for `FileRegistry` reads.
//!
//! Avoids repeating `spawn_blocking` + `services.json` stat/read/clone or
//! `services.lock` + sentinel probes under concurrent request load while keeping
//! unit-test `GatewayState` instances deterministic (`Duration::ZERO` TTL by
//! default, coalescing concurrent in-flight readers).
//!
//! A runtime cache may also merge live rows from read-only legacy registries
//! (see [`dcc_mcp_gateway_ensure::legacy_registry_dirs_for`]) so hosts that
//! embed an older Core stay discoverable and routable.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use tokio::sync::Mutex;
use uuid::Uuid;

use dcc_mcp_transport::TransportResult;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::ServiceEntry;

#[derive(Debug, Clone)]
struct CachedEntries {
    entries: Arc<[ServiceEntry]>,
    refreshed_at: Option<Instant>,
}

impl Default for CachedEntries {
    fn default() -> Self {
        Self {
            entries: Arc::from(Vec::<ServiceEntry>::new()),
            refreshed_at: None,
        }
    }
}

#[derive(Debug, Clone)]
struct CachedAlive {
    entries: Arc<[ServiceEntry]>,
    evicted: usize,
    refreshed_at: Option<Instant>,
}

impl Default for CachedAlive {
    fn default() -> Self {
        Self {
            entries: Arc::from(Vec::<ServiceEntry>::new()),
            evicted: 0,
            refreshed_at: None,
        }
    }
}

/// Non-blocking single-flight snapshot cache for [`FileRegistry`] reads.
pub struct RegistrySnapshotCache {
    all_entries: ArcSwap<CachedEntries>,
    all_refresh_lock: Mutex<()>,
    all_epoch: AtomicU64,
    all_ttl: Duration,
    alive_entries: ArcSwap<CachedAlive>,
    alive_refresh_lock: Mutex<()>,
    alive_epoch: AtomicU64,
    alive_ttl: Duration,
    legacy_registry_dirs: Vec<PathBuf>,
    reported_legacy_instances: parking_lot::Mutex<Vec<Uuid>>,
}

impl Default for RegistrySnapshotCache {
    fn default() -> Self {
        Self::new(Duration::ZERO, Duration::ZERO)
    }
}

impl RegistrySnapshotCache {
    /// Create a cache with explicit TTLs for `list_all` and `read_alive`.
    ///
    /// A zero TTL disables time-based caching while preserving single-flight
    /// coalescing across concurrent callers.
    #[must_use]
    pub fn new(all_ttl: Duration, alive_ttl: Duration) -> Self {
        Self {
            all_entries: ArcSwap::from_pointee(CachedEntries::default()),
            all_refresh_lock: Mutex::new(()),
            all_epoch: AtomicU64::new(0),
            all_ttl,
            alive_entries: ArcSwap::from_pointee(CachedAlive::default()),
            alive_refresh_lock: Mutex::new(()),
            alive_epoch: AtomicU64::new(0),
            alive_ttl,
            legacy_registry_dirs: Vec::new(),
            reported_legacy_instances: parking_lot::Mutex::new(Vec::new()),
        }
    }

    /// Production defaults used by the gateway runtime (`500 ms` / `1 s`).
    #[must_use]
    pub fn for_runtime() -> Self {
        Self::new(Duration::from_millis(500), Duration::from_secs(1))
    }

    /// Also serve live rows from read-only legacy registry directories.
    ///
    /// Rows in the primary registry win when an instance id appears in both.
    #[must_use]
    pub fn with_legacy_registry_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.legacy_registry_dirs = dirs;
        self
    }

    /// Return a coherent cached `list_all` slice or run a single-flight async
    /// refresh on `spawn_blocking`.
    pub async fn get_all_async(&self, registry: &Arc<FileRegistry>) -> Arc<[ServiceEntry]> {
        let now = Instant::now();
        let snap = self.all_entries.load();
        if !self.all_ttl.is_zero()
            && let Some(refreshed_at) = snap.refreshed_at
            && now.saturating_duration_since(refreshed_at) < self.all_ttl
        {
            return Arc::clone(&snap.entries);
        }

        let seen_epoch = self.all_epoch.load(Ordering::Acquire);
        let _guard = self.all_refresh_lock.lock().await;
        let current_epoch = self.all_epoch.load(Ordering::Acquire);
        let snap_after = self.all_entries.load();
        if current_epoch != seen_epoch && snap_after.refreshed_at.is_some() {
            return Arc::clone(&snap_after.entries);
        }
        if !self.all_ttl.is_zero()
            && let Some(refreshed_at) = snap_after.refreshed_at
            && Instant::now().saturating_duration_since(refreshed_at) < self.all_ttl
        {
            return Arc::clone(&snap_after.entries);
        }

        let pre_refresh_epoch = self.all_epoch.load(Ordering::Acquire);
        let primary = registry.list_all_async().await.unwrap_or_default();
        let entries: Arc<[ServiceEntry]> = Arc::from(self.merge_legacy_rows(primary).await);
        if self.all_epoch.load(Ordering::Acquire) == pre_refresh_epoch {
            self.all_entries.store(Arc::new(CachedEntries {
                entries: Arc::clone(&entries),
                refreshed_at: Some(Instant::now()),
            }));
            self.all_epoch.fetch_add(1, Ordering::Release);
        }
        entries
    }

    /// Return a single `ServiceEntry` by instance UUID using the cached
    /// non-blocking `list_all` snapshot.
    pub async fn get_by_instance_id_async(
        &self,
        registry: &Arc<FileRegistry>,
        instance_id: Uuid,
    ) -> Option<ServiceEntry> {
        let entries = self.get_all_async(registry).await;
        entries
            .iter()
            .find(|entry| entry.instance_id == instance_id)
            .cloned()
    }

    /// Return a coherent cached `read_alive` slice or run a single-flight
    /// async `read_alive_async()` on `spawn_blocking`.
    pub async fn read_alive_async(
        &self,
        registry: &Arc<FileRegistry>,
    ) -> TransportResult<(Arc<[ServiceEntry]>, usize)> {
        let now = Instant::now();
        let snap = self.alive_entries.load();
        if !self.alive_ttl.is_zero()
            && let Some(refreshed_at) = snap.refreshed_at
            && now.saturating_duration_since(refreshed_at) < self.alive_ttl
        {
            return Ok((Arc::clone(&snap.entries), snap.evicted));
        }

        let seen_epoch = self.alive_epoch.load(Ordering::Acquire);
        let _guard = self.alive_refresh_lock.lock().await;
        let current_epoch = self.alive_epoch.load(Ordering::Acquire);
        let snap_after = self.alive_entries.load();
        if current_epoch != seen_epoch && snap_after.refreshed_at.is_some() {
            return Ok((Arc::clone(&snap_after.entries), snap_after.evicted));
        }
        if !self.alive_ttl.is_zero()
            && let Some(refreshed_at) = snap_after.refreshed_at
            && Instant::now().saturating_duration_since(refreshed_at) < self.alive_ttl
        {
            return Ok((Arc::clone(&snap_after.entries), snap_after.evicted));
        }

        let pre_refresh_epoch = self.alive_epoch.load(Ordering::Acquire);
        let (raw, evicted) = registry.read_alive_async().await?;
        let entries: Arc<[ServiceEntry]> = Arc::from(self.merge_legacy_rows(raw).await);
        if self.alive_epoch.load(Ordering::Acquire) == pre_refresh_epoch {
            self.alive_entries.store(Arc::new(CachedAlive {
                entries: Arc::clone(&entries),
                evicted,
                refreshed_at: Some(Instant::now()),
            }));
            self.alive_epoch.fetch_add(1, Ordering::Release);
        }
        Ok((entries, evicted))
    }

    /// Push a freshly-read `list_all` snapshot into the cache (e.g. from the
    /// periodic instance watcher).
    pub fn update_all(&self, entries: Vec<ServiceEntry>) {
        self.all_entries.store(Arc::new(CachedEntries {
            entries: Arc::from(entries),
            refreshed_at: Some(Instant::now()),
        }));
        self.all_epoch.fetch_add(1, Ordering::Release);
    }

    /// Invalidate both TTL caches so the next read refreshes from `FileRegistry`.
    pub fn invalidate(&self) {
        let all = self.all_entries.load();
        self.all_entries.store(Arc::new(CachedEntries {
            entries: Arc::clone(&all.entries),
            refreshed_at: None,
        }));
        self.all_epoch.fetch_add(1, Ordering::Release);
        let alive = self.alive_entries.load();
        self.alive_entries.store(Arc::new(CachedAlive {
            entries: Arc::clone(&alive.entries),
            evicted: alive.evicted,
            refreshed_at: None,
        }));
        self.alive_epoch.fetch_add(1, Ordering::Release);
    }

    async fn merge_legacy_rows(&self, mut entries: Vec<ServiceEntry>) -> Vec<ServiceEntry> {
        if self.legacy_registry_dirs.is_empty() {
            return entries;
        }
        let dirs = self.legacy_registry_dirs.clone();
        let legacy = tokio::task::spawn_blocking(move || FileRegistry::read_alive_legacy(&dirs))
            .await
            .unwrap_or_default();
        self.report_legacy_rows(&legacy);
        let mut known: HashSet<Uuid> = entries.iter().map(|entry| entry.instance_id).collect();
        entries.extend(
            legacy
                .into_iter()
                .filter(|entry| known.insert(entry.instance_id)),
        );
        entries
    }

    fn report_legacy_rows(&self, legacy: &[ServiceEntry]) {
        let mut instance_ids: Vec<Uuid> = legacy.iter().map(|entry| entry.instance_id).collect();
        instance_ids.sort_unstable();
        let mut reported = self.reported_legacy_instances.lock();
        if *reported == instance_ids {
            return;
        }
        if !legacy.is_empty() {
            let dcc_types: Vec<&str> = legacy.iter().map(|entry| entry.dcc_type.as_str()).collect();
            tracing::warn!(
                count = legacy.len(),
                ?dcc_types,
                "gateway is serving instances from a legacy registry; upgrade those adapters \
                 to a Core release that registers in the shared user registry"
            );
        }
        *reported = instance_ids;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn serves_live_legacy_rows_without_shadowing_primary_rows() {
        let primary_dir = tempfile::tempdir().unwrap();
        let legacy_dir = tempfile::tempdir().unwrap();
        let primary = Arc::new(FileRegistry::new(primary_dir.path()).unwrap());
        // A host embedding an older Core keeps its legacy registry handle open.
        let legacy_host = FileRegistry::new(legacy_dir.path()).unwrap();

        let maya = ServiceEntry::new("maya", "127.0.0.1", 9331);
        primary.register(maya.clone()).unwrap();
        let nuke = ServiceEntry::new("nuke", "127.0.0.1", 9332);
        legacy_host.register(nuke.clone()).unwrap();
        let mut duplicate = ServiceEntry::new("maya", "127.0.0.1", 9333);
        duplicate.instance_id = maya.instance_id;
        legacy_host.register(duplicate).unwrap();
        {
            // A crashed legacy host releases its sentinel when its handle drops.
            let crashed = FileRegistry::new(legacy_dir.path()).unwrap();
            let mut houdini = ServiceEntry::new("houdini", "127.0.0.1", 9334);
            houdini.pid = Some(u32::MAX - 1);
            crashed.register(houdini).unwrap();
        }

        let cache = RegistrySnapshotCache::default()
            .with_legacy_registry_dirs(vec![legacy_dir.path().to_path_buf()]);
        let all = cache.get_all_async(&primary).await;
        let (alive, evicted) = cache.read_alive_async(&primary).await.unwrap();

        assert_eq!(evicted, 0, "legacy registries are never pruned");
        for rows in [all.as_ref(), alive.as_ref()] {
            let maya_rows: Vec<_> = rows
                .iter()
                .filter(|entry| entry.instance_id == maya.instance_id)
                .collect();
            assert_eq!(maya_rows.len(), 1, "the primary row wins a duplicate id");
            assert_eq!(maya_rows[0].port, 9331);

            let nuke_row = rows
                .iter()
                .find(|entry| entry.instance_id == nuke.instance_id)
                .expect("a live legacy host is served");
            assert_eq!(nuke_row.extras["source_meta"]["registry"], "legacy");
            assert_eq!(
                nuke_row.extras["source_meta"]["registry_dir"],
                legacy_dir.path().display().to_string()
            );
            assert!(
                rows.iter().all(|entry| entry.dcc_type != "houdini"),
                "dead legacy rows are never served"
            );
        }
    }

    #[tokio::test]
    async fn missing_legacy_registry_is_ignored_and_never_created() {
        let primary_dir = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let missing = parent.path().join("dcc-mcp-registry");
        let primary = Arc::new(FileRegistry::new(primary_dir.path()).unwrap());
        primary
            .register(ServiceEntry::new("photoshop", "127.0.0.1", 9335))
            .unwrap();

        let cache =
            RegistrySnapshotCache::default().with_legacy_registry_dirs(vec![missing.clone()]);

        assert_eq!(cache.get_all_async(&primary).await.len(), 1);
        assert!(!missing.exists());
    }
}
