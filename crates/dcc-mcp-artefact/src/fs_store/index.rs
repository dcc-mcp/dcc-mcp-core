//! In-memory index and priority-heap structures for [`super::FilesystemArtefactStore`].

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};

use crate::{ArtefactResult, FileRef};

#[derive(Debug, Clone)]
pub(crate) struct SidecarEntry {
    pub(crate) sidecar_key: Option<String>,
    pub(crate) file_ref: FileRef,
    pub(crate) seq: u64,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct ExpiryItem {
    pub(crate) expires_at: DateTime<Utc>,
    pub(crate) seq: u64,
    pub(crate) hex: String,
    pub(crate) sidecar_key: Option<String>,
}

impl Ord for ExpiryItem {
    fn cmp(&self, other: &Self) -> Ordering {
        self.expires_at
            .cmp(&other.expires_at)
            .then_with(|| self.seq.cmp(&other.seq))
            .then_with(|| self.hex.cmp(&other.hex))
            .then_with(|| self.sidecar_key.cmp(&other.sidecar_key))
    }
}

impl PartialOrd for ExpiryItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct RetentionItem {
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) seq: u64,
    pub(crate) hex: String,
    pub(crate) sidecar_key: Option<String>,
}

impl Ord for RetentionItem {
    fn cmp(&self, other: &Self) -> Ordering {
        self.created_at
            .cmp(&other.created_at)
            .then_with(|| self.seq.cmp(&other.seq))
            .then_with(|| self.hex.cmp(&other.hex))
            .then_with(|| self.sidecar_key.cmp(&other.sidecar_key))
    }
}

impl PartialOrd for RetentionItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Default)]
pub(crate) struct StoreIndex {
    pub(crate) by_hex: HashMap<String, Vec<SidecarEntry>>,
    pub(crate) body_sizes: HashMap<String, u64>,
    pub(crate) total_unique_bytes: u64,
    pub(crate) total_entries: usize,
    pub(crate) next_seq: u64,
    pub(crate) expiry_heap: BinaryHeap<Reverse<ExpiryItem>>,
    pub(crate) retention_heap: BinaryHeap<Reverse<RetentionItem>>,
    pub(crate) last_dir_mtime: Option<SystemTime>,
}

impl StoreIndex {
    pub(crate) fn insert_entry(
        &mut self,
        hex: String,
        sidecar_key: Option<String>,
        file_ref: FileRef,
    ) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);

        let entries = self.by_hex.entry(hex.clone()).or_default();
        if let Some(pos) = entries.iter().position(|e| e.sidecar_key == sidecar_key) {
            entries.swap_remove(pos);
            self.total_entries = self.total_entries.saturating_sub(1);
        }
        entries.push(SidecarEntry {
            sidecar_key: sidecar_key.clone(),
            file_ref: file_ref.clone(),
            seq,
        });
        self.total_entries = self.total_entries.saturating_add(1);

        // Keep the byte accounting in sync with the current size: a peer may
        // rewrite a sidecar with a different size_bytes, which must be reflected
        // in `total_unique_bytes` for retention decisions.
        let sz = file_ref.size_bytes.unwrap_or(0);
        let previous = self.body_sizes.insert(hex.clone(), sz);
        match previous {
            Some(old) if old != sz => {
                self.total_unique_bytes = self
                    .total_unique_bytes
                    .saturating_sub(old)
                    .saturating_add(sz);
            }
            None => {
                self.total_unique_bytes = self.total_unique_bytes.saturating_add(sz);
            }
            _ => {}
        }

        if let Some(expires_at) = file_ref.expires_at {
            self.expiry_heap.push(Reverse(ExpiryItem {
                expires_at,
                seq,
                hex: hex.clone(),
                sidecar_key: sidecar_key.clone(),
            }));
        }

        self.retention_heap.push(Reverse(RetentionItem {
            created_at: file_ref.created_at,
            seq,
            hex,
            sidecar_key,
        }));
    }

    pub(crate) fn remove_entry(
        &mut self,
        hex: &str,
        sidecar_key: Option<&str>,
        expected_seq: Option<u64>,
    ) -> (Option<SidecarEntry>, bool) {
        let Some(entries) = self.by_hex.get_mut(hex) else {
            return (None, false);
        };
        let Some(pos) = entries.iter().position(|e| {
            e.sidecar_key.as_deref() == sidecar_key && expected_seq.is_none_or(|seq| e.seq == seq)
        }) else {
            return (None, false);
        };
        let removed = entries.swap_remove(pos);
        self.total_entries = self.total_entries.saturating_sub(1);
        let body_unreferenced = if entries.is_empty() {
            self.by_hex.remove(hex);
            if let Some(sz) = self.body_sizes.remove(hex) {
                self.total_unique_bytes = self.total_unique_bytes.saturating_sub(sz);
            }
            true
        } else {
            false
        };
        (Some(removed), body_unreferenced)
    }

    pub(crate) fn remove_all_for_hex(&mut self, hex: &str) -> Vec<Option<String>> {
        let Some(entries) = self.by_hex.remove(hex) else {
            return Vec::new();
        };
        self.total_entries = self.total_entries.saturating_sub(entries.len());
        if let Some(sz) = self.body_sizes.remove(hex) {
            self.total_unique_bytes = self.total_unique_bytes.saturating_sub(sz);
        }
        entries.into_iter().map(|e| e.sidecar_key).collect()
    }

    pub(crate) fn scan_snapshot_from_dir(&self, root: &Path) -> ArtefactResult<StoreIndex> {
        // Build a fresh index without touching `self`: callers can do the disk
        // scan without holding the store's write lock and swap the result only
        // on success, so a failed scan keeps the previous index intact.
        let mut next = StoreIndex {
            next_seq: self.next_seq,
            ..Default::default()
        };
        // Capture dir mtime BEFORE scanning so any peer write that lands while
        // `read_dir` is in flight invalidates `last_dir_mtime` on the next check.
        let snapshot_mtime = dir_mtime(root);
        let entries = match fs::read_dir(root) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                next.last_dir_mtime = None;
                return Ok(next);
            }
            Err(e) => return Err(e.into()),
        };

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some((hex_from_name, sidecar_key)) = parse_sidecar_filename(name) else {
                continue;
            };
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let Ok(file_ref) = serde_json::from_slice::<FileRef>(&bytes) else {
                continue;
            };
            // A sidecar is authoritative for the hex named in its filename;
            // do not use an untrusted embedded digest to override it.
            if !body_path(root, hex_from_name).exists() {
                continue;
            }
            next.insert_entry(
                hex_from_name.to_owned(),
                sidecar_key.map(ToOwned::to_owned),
                file_ref,
            );
        }

        next.last_dir_mtime = snapshot_mtime;
        Ok(next)
    }

    /// Adopt a published snapshot while preserving sequence numbers allocated
    /// by concurrent local writes that happened during the scan.
    pub(crate) fn adopt_snapshot(&mut self, mut next: StoreIndex) {
        next.next_seq = self.next_seq.max(next.next_seq);
        *self = next;
    }

    /// Load the index from disk in place. Kept for startup; runtime refresh
    /// uses [`Self::scan_snapshot_from_dir`] outside the store's write lock.
    pub(crate) fn load_from_dir(&mut self, root: &Path) -> ArtefactResult<()> {
        let next = self.scan_snapshot_from_dir(root)?;
        *self = next;
        Ok(())
    }

    pub(crate) fn load_hex_from_dir(&mut self, root: &Path, hex: &str) -> ArtefactResult<()> {
        if !body_path(root, hex).exists() {
            return Ok(());
        }
        let paths = scan_sidecar_paths_for_hex(root, hex)?;
        for (path, sidecar_key) in paths {
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(_) => continue,
            };
            if let Ok(file_ref) = serde_json::from_slice::<FileRef>(&bytes) {
                self.insert_entry(hex.to_owned(), sidecar_key, file_ref);
            }
        }
        Ok(())
    }
}

pub(crate) fn parse_sidecar_filename(name: &str) -> Option<(&str, Option<&str>)> {
    let stem = name.strip_suffix(".json")?;
    if stem.is_empty() {
        return None;
    }
    match stem.split_once('.') {
        Some((hex, key)) if !hex.is_empty() && !key.is_empty() && !key.contains('.') => {
            Some((hex, Some(key)))
        }
        Some(_) => None,
        None => Some((stem, None)),
    }
}

pub(crate) fn dir_mtime(root: &Path) -> Option<SystemTime> {
    fs::metadata(root).and_then(|m| m.modified()).ok()
}

pub(crate) fn body_path(root: &Path, hex: &str) -> PathBuf {
    root.join(format!("{hex}.bin"))
}

pub(crate) fn sidecar_path_for_key(root: &Path, hex: &str, key: Option<&str>) -> PathBuf {
    match key {
        Some(key) => root.join(format!("{hex}.{key}.json")),
        None => root.join(format!("{hex}.json")),
    }
}

pub(crate) fn scan_sidecar_paths_for_hex(
    root: &Path,
    hex: &str,
) -> ArtefactResult<Vec<(PathBuf, Option<String>)>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    let primary = format!("{hex}.json");
    let logical_prefix = format!("{hex}.");
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == primary {
            out.push((path, None));
        } else if name.starts_with(&logical_prefix)
            && let Some(key) = parse_sidecar_filename(name)
                .and_then(|(_, k)| k)
                .map(ToOwned::to_owned)
        {
            out.push((path, Some(key)));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}
