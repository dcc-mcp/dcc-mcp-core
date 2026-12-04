//! Gateway-level non-blocking snapshot cache for `FileRegistry` reads.
//!
//! Avoids repeating `spawn_blocking` + `services.json` stat/read/clone or
//! `services.lock` + sentinel probes under concurrent request load while keeping
//! unit-test `GatewayState` instances deterministic (`Duration::ZERO` TTL by
//! default, coalescing concurrent in-flight readers).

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
        }
    }

    /// Production defaults used by the gateway runtime (`500 ms` / `1 s`).
    #[must_use]
    pub fn for_runtime() -> Self {
        Self::new(Duration::from_millis(500), Duration::from_secs(1))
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
        let entries: Arc<[ServiceEntry]> =
            Arc::from(registry.list_all_async().await.unwrap_or_default());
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
        let entries: Arc<[ServiceEntry]> = Arc::from(raw);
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
}
