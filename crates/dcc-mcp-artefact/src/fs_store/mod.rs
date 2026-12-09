//! Content-addressed filesystem artefact store with O(1)/O(log N) indexing and background GC.

mod gc;
mod index;

use std::cmp::Reverse;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use uuid::Uuid;

use crate::{
    ArtefactBody, ArtefactError, ArtefactFilter, ArtefactPutOptions, ArtefactResult, ArtefactStore,
    ArtefactStoreLimits, FileRef, apply_filter, atomic_write_bytes, hash_bytes_sha256,
    make_file_ref, make_uri_sha256, parse_sha256_uri,
};

use self::gc::GcHandle;
use self::index::{
    StoreIndex, body_path, dir_mtime, scan_sidecar_paths_for_hex, sidecar_path_for_key,
};

pub(crate) struct StoreInner {
    pub(crate) root: PathBuf,
    pub(crate) limits: ArtefactStoreLimits,
    pub(crate) index: RwLock<StoreIndex>,
}

impl StoreInner {
    fn write_sidecar(
        &self,
        file_ref: &FileRef,
        hex: &str,
        key: Option<&str>,
    ) -> ArtefactResult<()> {
        let path = sidecar_path_for_key(&self.root, hex, key);
        let bytes = serde_json::to_vec(file_ref)?;
        atomic_write_bytes(&path, &bytes, false)?;
        Ok(())
    }

    fn write_body_if_missing(&self, hex: &str, bytes: &[u8]) -> ArtefactResult<()> {
        let target = body_path(&self.root, hex);
        if target.exists() {
            return Ok(());
        }
        let tmp = self
            .root
            .join(format!(".tmp-{}.part", Uuid::new_v4().simple()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        match fs::rename(&tmp, &target) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists || target.exists() => {
                let _ = fs::remove_file(&tmp);
                Ok(())
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(err.into())
            }
        }
    }

    pub(crate) fn sync_from_disk_if_needed(&self, index: &mut StoreIndex) -> ArtefactResult<bool> {
        if dir_mtime(&self.root) != index.last_dir_mtime {
            index.load_from_dir(&self.root)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn cleanup_expired_locked(
        &self,
        index: &mut StoreIndex,
        now: DateTime<Utc>,
    ) -> ArtefactResult<()> {
        // A peer may have shortened a TTL whose cached expiry is still in the
        // future. Rescan on a directory-mtime change FIRST, then decide whether
        // anything has expired from the refreshed heap — otherwise a freshly
        // loaded expired entry would survive this cleanup call.
        self.sync_from_disk_if_needed(index)?;
        let has_expired = index
            .expiry_heap
            .peek()
            .is_some_and(|Reverse(top)| top.expires_at <= now);
        if !has_expired {
            return Ok(());
        }
        let was_in_sync = dir_mtime(&self.root) == index.last_dir_mtime;
        let mut touched_disk = false;
        while let Some(Reverse(top)) = index.expiry_heap.peek() {
            if top.expires_at > now {
                break;
            }
            let Some(Reverse(item)) = index.expiry_heap.pop() else {
                break;
            };
            let is_current = index.by_hex.get(&item.hex).is_some_and(|entries| {
                entries
                    .iter()
                    .any(|e| e.sidecar_key == item.sidecar_key && e.seq == item.seq)
            });
            if !is_current {
                continue;
            }
            let sidecar_path =
                sidecar_path_for_key(&self.root, &item.hex, item.sidecar_key.as_deref());
            match fs::read(&sidecar_path) {
                Ok(bytes) => {
                    if let Ok(disk_ref) = serde_json::from_slice::<FileRef>(&bytes)
                        && !disk_ref.is_expired_at(now)
                    {
                        if body_path(&self.root, &item.hex).exists() {
                            index.insert_entry(item.hex, item.sidecar_key, disk_ref);
                        } else {
                            index.remove_entry(
                                &item.hex,
                                item.sidecar_key.as_deref(),
                                Some(item.seq),
                            );
                        }
                        continue;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    index.remove_entry(&item.hex, item.sidecar_key.as_deref(), Some(item.seq));
                    continue;
                }
                Err(_) => {
                    continue;
                }
            }

            let (removed, body_unreferenced) =
                index.remove_entry(&item.hex, item.sidecar_key.as_deref(), Some(item.seq));
            if removed.is_none() {
                continue;
            }
            let _ = fs::remove_file(&sidecar_path);
            if body_unreferenced {
                let remaining_sidecars = scan_sidecar_paths_for_hex(&self.root, &item.hex)?;
                if remaining_sidecars.is_empty() {
                    let _ = fs::remove_file(body_path(&self.root, &item.hex));
                } else {
                    for (path, key) in remaining_sidecars {
                        if key == item.sidecar_key {
                            continue;
                        }
                        if let Ok(bytes) = fs::read(&path)
                            && let Ok(file_ref) = serde_json::from_slice::<FileRef>(&bytes)
                        {
                            index.insert_entry(item.hex.clone(), key, file_ref);
                        }
                    }
                }
            }
            touched_disk = true;
        }
        if touched_disk && was_in_sync {
            index.last_dir_mtime = dir_mtime(&self.root);
        }
        Ok(())
    }

    pub(crate) fn enforce_retention_locked(
        &self,
        index: &mut StoreIndex,
        now: DateTime<Utc>,
    ) -> ArtefactResult<()> {
        self.cleanup_expired_locked(index, now)?;
        let over_limit = self
            .limits
            .max_entries
            .is_some_and(|max_entries| index.total_entries > max_entries)
            || self
                .limits
                .max_total_bytes
                .is_some_and(|max_total_bytes| index.total_unique_bytes > max_total_bytes);
        if !over_limit {
            return Ok(());
        }
        self.sync_from_disk_if_needed(index)?;
        let was_in_sync = dir_mtime(&self.root) == index.last_dir_mtime;
        let mut touched_disk = false;
        while self
            .limits
            .max_entries
            .is_some_and(|max_entries| index.total_entries > max_entries)
            || self
                .limits
                .max_total_bytes
                .is_some_and(|max_total_bytes| index.total_unique_bytes > max_total_bytes)
        {
            let Some(Reverse(item)) = index.retention_heap.pop() else {
                break;
            };
            let (removed, body_unreferenced) =
                index.remove_entry(&item.hex, item.sidecar_key.as_deref(), Some(item.seq));
            if removed.is_none() {
                continue;
            }
            let _ = fs::remove_file(sidecar_path_for_key(
                &self.root,
                &item.hex,
                item.sidecar_key.as_deref(),
            ));
            if body_unreferenced {
                let remaining_sidecars = scan_sidecar_paths_for_hex(&self.root, &item.hex)?;
                if remaining_sidecars.is_empty() {
                    let _ = fs::remove_file(body_path(&self.root, &item.hex));
                } else {
                    for (path, key) in remaining_sidecars {
                        if key == item.sidecar_key {
                            continue;
                        }
                        if let Ok(bytes) = fs::read(&path)
                            && let Ok(file_ref) = serde_json::from_slice::<FileRef>(&bytes)
                        {
                            index.insert_entry(item.hex.clone(), key, file_ref);
                        }
                    }
                }
            }
            touched_disk = true;
        }
        if touched_disk && was_in_sync {
            index.last_dir_mtime = dir_mtime(&self.root);
        }
        Ok(())
    }

    fn find_live_head_in_index(
        &self,
        index: &StoreIndex,
        hex: &str,
        now: DateTime<Utc>,
    ) -> HeadLookup {
        let Some(entries) = index.by_hex.get(hex) else {
            return HeadLookup::Missing;
        };
        if let Some(primary) = entries
            .iter()
            .find(|e| e.sidecar_key.is_none() && !e.file_ref.is_expired_at(now))
        {
            return HeadLookup::Live(Box::new(primary.file_ref.clone()), None);
        }
        if let Some(any_live) = entries.iter().find(|e| !e.file_ref.is_expired_at(now)) {
            return HeadLookup::Live(
                Box::new(any_live.file_ref.clone()),
                any_live.sidecar_key.clone(),
            );
        }
        HeadLookup::AllExpired
    }
}

enum HeadLookup {
    Live(Box<FileRef>, Option<String>),
    AllExpired,
    Missing,
}

/// Persistent content-addressed store on local disk.
///
/// Layout (inside the configured root):
///
/// ```text
/// <root>/
///   <hex>.bin    # raw body
///   <hex>.json   # primary FileRef sidecar
///   <hex>.<key>.json # additional logical FileRef sidecars for same bytes
/// ```
///
/// Duplicate content (same SHA-256) reuses the existing body file. Logical
/// metadata such as session/tool/correlation ids is stored as separate sidecars
/// so filters can still find every producer that emitted identical bytes.
pub struct FilesystemArtefactStore {
    inner: Arc<StoreInner>,
    gc: GcHandle,
}

impl FilesystemArtefactStore {
    /// Create or open a store rooted at `path`. The directory is created
    /// recursively if it does not exist.
    pub fn new_in(path: impl Into<PathBuf>) -> io::Result<Self> {
        Self::new_bounded_in(path, ArtefactStoreLimits::default())
    }

    /// Create or open a store with retention/size bounds.
    pub fn new_bounded_in(
        path: impl Into<PathBuf>,
        limits: ArtefactStoreLimits,
    ) -> io::Result<Self> {
        let root = path.into();
        fs::create_dir_all(&root)?;
        let mut initial_index = StoreIndex::default();
        initial_index.load_from_dir(&root).map_err(|e| match e {
            ArtefactError::Io(io_err) => io_err,
            other => io::Error::other(other.to_string()),
        })?;
        // A freshly opened store must verify its index against disk before
        // trusting mtime-based change detection. Peer writes that land in the
        // same directory-mtime tick as the initial load (common on filesystems
        // with coarse mtime resolution) are otherwise invisible to GC: the
        // cached mtime already matches and the expiry heap is still empty, so
        // `has_gc_work` skips the scan and peer-expired files survive. Leaving
        // the cached mtime unset forces the first operation/GC step to rescan.
        initial_index.last_dir_mtime = None;
        let gc_interval = limits.gc_interval;
        let inner = Arc::new(StoreInner {
            root,
            limits,
            index: RwLock::new(initial_index),
        });
        let gc = GcHandle::spawn(&inner, gc_interval);
        Ok(Self { inner, gc })
    }

    /// Root directory this store persists to.
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// Explicitly stop the background garbage collector (sync).
    pub fn shutdown(&self) {
        self.gc.shutdown();
    }

    /// Explicitly stop the background garbage collector and await completion.
    pub async fn shutdown_async(&self) {
        self.gc.shutdown_async().await;
    }

    #[cfg(test)]
    pub(crate) fn run_gc_step_for_test(&self) {
        gc::gc_step(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn mark_dir_mtime_synced_for_test(&self) {
        let mut index = self.inner.index.write();
        index.last_dir_mtime = dir_mtime(&self.inner.root);
    }

    fn put_inner(
        &self,
        body: ArtefactBody,
        options: ArtefactPutOptions,
    ) -> ArtefactResult<FileRef> {
        // Read a path source exactly once so the digest, stored size and body
        // bytes all come from the same snapshot. This handles read-only sources
        // (no exclusive copy target needed) and closes the hash/copy TOCTOU gap.
        let bytes = match body {
            ArtefactBody::Inline(bytes) => bytes,
            ArtefactBody::Path(path) => fs::read(&path)?,
        };
        let size = bytes.len() as u64;
        if let Some(max_body) = self.inner.limits.max_body_bytes
            && size > max_body
        {
            return Err(ArtefactError::LimitExceeded(format!(
                "{size} bytes exceeds max_body_bytes={max_body}"
            )));
        }
        let hex = hash_bytes_sha256(&bytes);

        let uri = make_uri_sha256(&hex);
        let sidecar_key = options.logical_sidecar_key();
        let now = Utc::now();

        let mut index = self.inner.index.write();
        // Refresh from disk on mtime change, and clean expired entries, before
        // any dedup decision. A peer's in-place sidecar rewrite is handled by
        // `verified_live_ref` below (independent of directory mtime).
        self.inner.sync_from_disk_if_needed(&mut index)?;
        self.inner.cleanup_expired_locked(&mut index, now)?;

        let body_exists = body_path(&self.inner.root, &hex).exists();
        if index.by_hex.contains_key(&hex) && !body_exists {
            // A peer store deleted `<hex>.bin`; evict all stale cached sidecars for `hex`.
            index.remove_all_for_hex(&hex);
        } else if let Some(entries) = index.by_hex.get(&hex)
            && entries.iter().any(|e| e.sidecar_key == sidecar_key)
        {
            // Verify the cached entry against its on-disk sidecar so a peer's
            // in-place TTL/size rewrite is not masked by the in-memory index.
            if let Some(live) = self.verified_live_ref(&hex, sidecar_key.as_deref(), now) {
                // Keep the index in sync with the disk truth for GC/retention.
                index.insert_entry(hex.clone(), sidecar_key.clone(), live.clone());
                return Ok(live);
            }
            index.remove_entry(&hex, sidecar_key.as_deref(), None);
        }

        self.inner.write_body_if_missing(&hex, &bytes)?;

        let file_ref = make_file_ref(
            uri,
            &hex,
            size,
            &options,
            self.inner.limits.default_ttl_secs,
        );
        self.inner
            .write_sidecar(&file_ref, &hex, sidecar_key.as_deref())?;
        index.insert_entry(hex, sidecar_key, file_ref.clone());
        // Incorporate our own writes so the next operation does not rescan
        // them; a later peer write still bumps the mtime and is detected.
        index.last_dir_mtime = dir_mtime(&self.inner.root);
        self.inner.enforce_retention_locked(&mut index, now)?;
        Ok(file_ref)
    }
    fn is_live_on_disk(&self, hex: &str, key: Option<&str>) -> bool {
        body_path(&self.inner.root, hex).exists()
            && sidecar_path_for_key(&self.inner.root, hex, key).exists()
    }

    /// Read the on-disk sidecar for a single entry, independent of directory
    /// mtime so in-place sidecar rewrites are observed. Returns `None` when the
    /// sidecar is missing, malformed, expired, or the body is gone. Callers
    /// write the disk truth back into the index under their own lock.
    fn verified_live_ref(
        &self,
        hex: &str,
        key: Option<&str>,
        now: DateTime<Utc>,
    ) -> Option<FileRef> {
        let path = sidecar_path_for_key(&self.inner.root, hex, key);
        let bytes = fs::read(&path).ok()?;
        let disk_ref: FileRef = serde_json::from_slice(&bytes).ok()?;
        if disk_ref.is_expired_at(now) || !body_path(&self.inner.root, hex).exists() {
            return None;
        }
        Some(disk_ref)
    }

    /// Read a sidecar and refresh the cached entry under a single write lock.
    /// Re-checks that the entry is still indexed before writing back, so a
    /// concurrent `delete()` cannot be undone by a stale observation. Returns
    /// `None` when the sidecar vanished, is malformed, or the entry was removed.
    fn verify_and_refresh_entry(
        &self,
        hex: &str,
        key: Option<&str>,
        now: DateTime<Utc>,
    ) -> Option<FileRef> {
        let mut index = self.inner.index.write();
        // Confirm the entry is still present before trusting a disk read.
        let still_indexed = index
            .by_hex
            .get(hex)
            .is_some_and(|entries| entries.iter().any(|e| e.sidecar_key.as_deref() == key));
        if !still_indexed {
            return None;
        }
        let path = sidecar_path_for_key(&self.inner.root, hex, key);
        let bytes = fs::read(&path).ok()?;
        let disk_ref: FileRef = serde_json::from_slice(&bytes).ok()?;
        if disk_ref.is_expired_at(now) || !body_path(&self.inner.root, hex).exists() {
            return None;
        }
        self.sync_entry_locked(&mut index, hex, key, &disk_ref);
        Some(disk_ref)
    }

    /// Write a disk-verified `FileRef` back into the index so expiry/retention
    /// heaps and size counters use current TTL/size/created_at. The caller must
    /// hold the index write lock.
    fn sync_entry_locked(
        &self,
        index: &mut StoreIndex,
        hex: &str,
        key: Option<&str>,
        fr: &FileRef,
    ) {
        let changed = index
            .by_hex
            .get(hex)
            .and_then(|entries| entries.iter().find(|e| e.sidecar_key.as_deref() == key))
            .is_none_or(|entry| entry.file_ref != *fr);
        if changed {
            index.insert_entry(hex.to_string(), key.map(ToOwned::to_owned), fr.clone());
        }
    }

    fn reload_hex_and_lookup_live(
        &self,
        hex: &str,
        now: DateTime<Utc>,
    ) -> ArtefactResult<Option<FileRef>> {
        let mut index = self.inner.index.write();
        index.remove_all_for_hex(hex);
        if !body_path(&self.inner.root, hex).exists() {
            return Ok(None);
        }
        index.load_hex_from_dir(&self.inner.root, hex)?;
        self.inner.cleanup_expired_locked(&mut index, now)?;
        match self.inner.find_live_head_in_index(&index, hex, now) {
            HeadLookup::Live(fr, key) if self.is_live_on_disk(hex, key.as_deref()) => Ok(Some(*fr)),
            _ => Ok(None),
        }
    }
}

impl ArtefactStore for FilesystemArtefactStore {
    fn put(&self, body: ArtefactBody) -> ArtefactResult<FileRef> {
        self.put_inner(body, ArtefactPutOptions::default())
    }

    fn put_with_options(
        &self,
        body: ArtefactBody,
        options: ArtefactPutOptions,
    ) -> ArtefactResult<FileRef> {
        self.put_inner(body, options)
    }

    fn get(&self, uri: &str) -> ArtefactResult<Option<ArtefactBody>> {
        let Some(hex) = parse_sha256_uri(uri) else {
            return Err(ArtefactError::InvalidUri(uri.to_string()));
        };
        let now = Utc::now();

        let lookup = {
            let index = self.inner.index.read();
            self.inner.find_live_head_in_index(&index, hex, now)
        };

        let is_present = match lookup {
            HeadLookup::Live(_, key) => {
                match self.verify_and_refresh_entry(hex, key.as_deref(), now) {
                    Some(_) => true,
                    // Same fallback as head(): a different sidecar for this hex
                    // may still be live even if the cached head is stale.
                    None => self.reload_hex_and_lookup_live(hex, now)?.is_some(),
                }
            }
            HeadLookup::AllExpired => self.reload_hex_and_lookup_live(hex, now)?.is_some(),
            HeadLookup::Missing => {
                if body_path(&self.inner.root, hex).exists() {
                    self.reload_hex_and_lookup_live(hex, now)?.is_some()
                } else {
                    false
                }
            }
        };

        if !is_present {
            return Ok(None);
        }

        let path = body_path(&self.inner.root, hex);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(ArtefactBody::Inline(bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut index = self.inner.index.write();
                if !path.exists() {
                    index.remove_all_for_hex(hex);
                }
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn head(&self, uri: &str) -> ArtefactResult<Option<FileRef>> {
        let Some(hex) = parse_sha256_uri(uri) else {
            return Err(ArtefactError::InvalidUri(uri.to_string()));
        };
        let now = Utc::now();

        let lookup = {
            let index = self.inner.index.read();
            self.inner.find_live_head_in_index(&index, hex, now)
        };

        match lookup {
            HeadLookup::Live(_, key) => {
                match self.verify_and_refresh_entry(hex, key.as_deref(), now) {
                    Some(fr) => Ok(Some(fr)),
                    None => self.reload_hex_and_lookup_live(hex, now),
                }
            }
            HeadLookup::AllExpired => self.reload_hex_and_lookup_live(hex, now),
            HeadLookup::Missing => {
                if !body_path(&self.inner.root, hex).exists() {
                    return Ok(None);
                }
                self.reload_hex_and_lookup_live(hex, now)
            }
        }
    }

    fn delete(&self, uri: &str) -> ArtefactResult<()> {
        let Some(hex) = parse_sha256_uri(uri) else {
            return Err(ArtefactError::InvalidUri(uri.to_string()));
        };
        let mut index = self.inner.index.write();
        let was_in_sync = dir_mtime(&self.inner.root) == index.last_dir_mtime;
        index.remove_all_for_hex(hex);
        // Enumerate every sidecar on disk, not just cached keys: a peer store may
        // have published a sibling sidecar that this store never indexed. Remove
        // all of them plus the body, as the base implementation did.
        for (path, _) in scan_sidecar_paths_for_hex(&self.inner.root, hex)? {
            let _ = fs::remove_file(path);
        }
        let body = body_path(&self.inner.root, hex);
        let _ = fs::remove_file(&body);
        if was_in_sync {
            index.last_dir_mtime = dir_mtime(&self.inner.root);
        }
        Ok(())
    }

    fn list(&self, filter: ArtefactFilter) -> ArtefactResult<Vec<FileRef>> {
        let now = Utc::now();
        // Scan disk into an isolated snapshot WITHOUT holding the write lock.
        // The snapshot already carries the freshest on-disk sidecar bytes, so
        // list() needs no per-entry re-read. It is published only when the
        // directory mtime still matches the scan, discarding stale snapshots
        // if a local or peer write landed concurrently.
        let snapshot = {
            let index = self.inner.index.read();
            index.scan_snapshot_from_dir(&self.inner.root)?
        };

        let mut results = Vec::new();
        for entries in snapshot.by_hex.values() {
            for entry in entries {
                if entry.file_ref.is_expired_at(now) {
                    continue;
                }
                if apply_filter(&entry.file_ref, &filter) {
                    results.push(entry.file_ref.clone());
                }
            }
        }

        {
            let mut index = self.inner.index.write();
            if dir_mtime(&self.inner.root) == snapshot.last_dir_mtime {
                index.adopt_snapshot(snapshot);
                self.inner.cleanup_expired_locked(&mut index, now)?;
            }
        }
        Ok(results)
    }
}
