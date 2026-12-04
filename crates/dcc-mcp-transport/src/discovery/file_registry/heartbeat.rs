//! Out-of-band per-instance heartbeat files for [`FileRegistry`].
//!
//! Heartbeats are stored in `<registry_dir>/heartbeats/<dcc_type>-<instance_id>.hb`
//! as a 16-byte little-endian checksummed epoch-nanosecond timestamp. Keeping
//! heartbeats out of `services.json` avoids acquiring `services.lock`,
//! rewriting `services.json`, or invalidating readers' `services.json` mtime
//! caches on every 5-second tick.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::diagnostics::WriterUpdate;
use super::{FileRegistry, elapsed_ms};
use crate::discovery::types::{ServiceEntry, ServiceKey};
use crate::error::{TransportError, TransportResult};

const HEARTBEATS_DIR: &str = "heartbeats";
const HB_MAGIC: u64 = 0x4443_434D_4350_4842; // "DCCMCPHB"
const HB_MULT: u64 = 0x9E37_79B9_7F4A_7C15;
const HB_PAYLOAD_LEN: usize = 16;
/// A `.hb` timestamp further ahead than this is treated as corrupt or the
/// product of a clock rollback and clamped to "now". Bounding future skew
/// prevents a forged/rolled-back timestamp from pinning a live row as stale
/// forever (see `ServiceEntry::is_stale`) or making a dead row look alive.
const HB_MAX_FUTURE_SKEW: Duration = Duration::from_secs(300);

pub(super) fn heartbeat_dir(registry_dir: &Path) -> PathBuf {
    registry_dir.join(HEARTBEATS_DIR)
}

pub(super) fn heartbeat_dir_exists(registry_dir: &Path) -> bool {
    heartbeat_dir(registry_dir).is_dir()
}

pub(super) fn heartbeat_path(registry_dir: &Path, key: &ServiceKey) -> PathBuf {
    heartbeat_dir(registry_dir).join(format!("{}-{}.hb", key.dcc_type, key.instance_id))
}

pub(super) fn encode_timestamp(ts: SystemTime) -> [u8; HB_PAYLOAD_LEN] {
    let nanos = ts
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u64::MAX as u128) as u64;
    let checksum = nanos.wrapping_mul(HB_MULT) ^ HB_MAGIC;
    let mut buf = [0u8; HB_PAYLOAD_LEN];
    buf[..8].copy_from_slice(&nanos.to_le_bytes());
    buf[8..].copy_from_slice(&checksum.to_le_bytes());
    buf
}

fn decode_timestamp(buf: &[u8; HB_PAYLOAD_LEN]) -> Option<SystemTime> {
    let nanos = u64::from_le_bytes(buf[..8].try_into().ok()?);
    let checksum = u64::from_le_bytes(buf[8..].try_into().ok()?);
    let expected = nanos.wrapping_mul(HB_MULT) ^ HB_MAGIC;
    if nanos == 0 || checksum != expected {
        return None;
    }
    let decoded = UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))?;
    // Clamp implausible future timestamps. A checksum-valid future value can
    // come from clock rollback or a stale file written by a peer with a wrong
    // clock; letting it through would make `is_stale()` flag a live instance
    // and defeat subsequent real heartbeats (which are always "earlier").
    let now = SystemTime::now();
    Some(if decoded > now + HB_MAX_FUTURE_SKEW {
        now
    } else {
        decoded
    })
}

/// Read and verify the 16-byte `.hb` timestamp for `key`, returning `None` if
/// the file does not exist or fails validation.
pub(super) fn read_heartbeat_timestamp(
    registry_dir: &Path,
    key: &ServiceKey,
) -> Option<SystemTime> {
    let path = heartbeat_path(registry_dir, key);
    for attempt in 0..2 {
        let mut file = match OpenOptions::new().read(true).open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return None,
            Err(_) if attempt == 0 => {
                std::thread::yield_now();
                continue;
            }
            Err(_) => return None,
        };
        let mut buf = [0u8; HB_PAYLOAD_LEN];
        if file.read_exact(&mut buf).is_ok()
            && let Some(ts) = decode_timestamp(&buf)
        {
            return Some(ts);
        }
        if attempt == 0 {
            std::thread::yield_now();
        }
    }
    None
}

/// Overlay any `.hb` timestamps onto `entry` without creating files/directories.
pub(super) fn overlay_single_entry_from_hb(registry_dir: &Path, entry: &mut ServiceEntry) {
    if let Some(hb_ts) = read_heartbeat_timestamp(registry_dir, &entry.key()) {
        entry.last_heartbeat = entry.last_heartbeat.max(hb_ts);
    }
}

/// Read-only `.hb` overlay for slice readers (`read_alive_read_only`, disk loads).
pub(crate) fn overlay_heartbeats_read_only(registry_dir: &Path, entries: &mut [ServiceEntry]) {
    if entries.is_empty() || !heartbeat_dir_exists(registry_dir) {
        return;
    }
    for entry in entries {
        overlay_single_entry_from_hb(registry_dir, entry);
    }
}

pub(super) struct CachedHbHandle {
    file: File,
    generation: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl CachedHbHandle {
    fn new(file: File, generation: u64, path: &Path) -> TransportResult<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = file.metadata().map_err(|e| {
                TransportError::RegistryFile(format!(
                    "failed to stat heartbeat file {}: {}",
                    path.display(),
                    e
                ))
            })?;
            Ok(Self {
                file,
                generation,
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Ok(Self { file, generation })
        }
    }

    fn matches_live_path(&self, path: &Path) -> bool {
        let Ok(path_meta) = fs::metadata(path) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            path_meta.dev() == self.dev && path_meta.ino() == self.ino
        }
        #[cfg(windows)]
        {
            let _ = path_meta;
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::HANDLE;
            use windows_sys::Win32::Storage::FileSystem::{
                BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
            };
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                GetFileInformationByHandle(self.file.as_raw_handle() as HANDLE, &mut info)
            };
            ok != 0 && info.nNumberOfLinks > 0
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = path_meta;
            true
        }
    }
}

fn write_hb_payload(
    file: &mut File,
    path: &Path,
    payload: &[u8; HB_PAYLOAD_LEN],
) -> TransportResult<()> {
    file.seek(SeekFrom::Start(0)).map_err(|e| {
        TransportError::RegistryFile(format!(
            "failed to seek heartbeat file {}: {}",
            path.display(),
            e
        ))
    })?;
    file.write_all(payload).map_err(|e| {
        TransportError::RegistryFile(format!(
            "failed to write heartbeat file {}: {}",
            path.display(),
            e
        ))
    })
}

impl FileRegistry {
    /// Update heartbeat for a service without rewriting `services.json`.
    ///
    /// Checks `services.json` via [`Self::reload_if_stale_checked`] so external
    /// deletions, empty files, or newer schemas are still observed, then writes
    /// a 16-byte checksummed timestamp into `<registry_dir>/heartbeats/<key>.hb`
    /// using a cached open file handle.
    pub fn heartbeat(&self, key: &ServiceKey) -> TransportResult<bool> {
        let started = Instant::now();
        self.reload_if_stale_checked()?;
        if !self.services.read().contains_key(key) {
            self.remove_heartbeat_file(key);
            return Ok(false);
        }

        let now = SystemTime::now();
        self.write_heartbeat_file(key, now)?;

        let found = {
            let mut services = self.services.write();
            if let Some(entry) = services.get_mut(key) {
                // Always adopt our own fresh tick. The old `if now > entry`
                // guard could never self-heal from a future `.hb` timestamp
                // (clock rollback / forged value) that had been overlaid into
                // memory: subsequent real heartbeats were all "earlier" and
                // the live row stayed stale-evictable forever. Our own write
                // is authoritative for this entry from this moment on.
                entry.last_heartbeat = now;
                self.publish_snapshot_from_map(&services);
                true
            } else {
                false
            }
        };

        if !found {
            self.remove_heartbeat_file(key);
            return Ok(false);
        }

        self.record_write_event(WriterUpdate {
            is_heartbeat: true,
            is_registry_lock: false,
            lock_timeout: false,
            lock_wait_ms: None,
            heartbeat_write_ms: Some(elapsed_ms(started.elapsed())),
        });
        Ok(true)
    }

    pub(super) fn write_heartbeat_file(
        &self,
        key: &ServiceKey,
        ts: SystemTime,
    ) -> TransportResult<()> {
        let payload = encode_timestamp(ts);
        let path = heartbeat_path(&self.registry_dir, key);

        for attempt in 0..2 {
            let stale_gen = if let Some(handle) = self.hb_handles.get(key) {
                let mut cached = handle.lock().unwrap_or_else(|e| e.into_inner());
                if cached.matches_live_path(&path) {
                    return write_hb_payload(&mut cached.file, &path, &payload);
                }
                Some(cached.generation)
            } else {
                None
            };
            // Both DashMap `Ref` and `MutexGuard` are dropped before mutating `hb_handles`.
            if let Some(gen_id) = stale_gen {
                self.hb_handles.remove_if(key, |_, m| {
                    m.lock().unwrap_or_else(|e| e.into_inner()).generation == gen_id
                });
            }

            let dir = heartbeat_dir(&self.registry_dir);
            fs::create_dir_all(&dir).map_err(|e| {
                TransportError::RegistryFile(format!(
                    "failed to create heartbeats dir {}: {}",
                    dir.display(),
                    e
                ))
            })?;

            let entry = self.hb_handles.entry(key.clone());
            let handle = entry.or_try_insert_with(|| {
                let file = OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(&path)
                    .map_err(|e| {
                        TransportError::RegistryFile(format!(
                            "failed to open heartbeat file {}: {}",
                            path.display(),
                            e
                        ))
                    })?;
                let gen_id = self.next_hb_gen.fetch_add(1, Ordering::Relaxed);
                CachedHbHandle::new(file, gen_id, &path).map(Mutex::new)
            })?;

            let mut cached = handle.lock().unwrap_or_else(|e| e.into_inner());
            if attempt == 0 && !cached.matches_live_path(&path) {
                continue;
            }
            return write_hb_payload(&mut cached.file, &path, &payload);
        }
        unreachable!("2-attempt heartbeat write loop always returns by attempt 1")
    }

    /// Close any cached `.hb` file handle for `key` BEFORE unlinking the file
    /// on disk (mandatory on Windows to avoid `SharingViolation` / `DELETE_PENDING`).
    pub(super) fn remove_heartbeat_file(&self, key: &ServiceKey) {
        if let Some((_, file_mutex)) = self.hb_handles.remove(key) {
            drop(file_mutex);
        }
        let path = heartbeat_path(&self.registry_dir, key);
        let _ = fs::remove_file(path);
    }

    /// Refresh in-memory `last_heartbeat` values and the cached snapshot if any
    /// `.hb` file carries a newer timestamp than the in-memory entry.
    pub(super) fn refresh_in_memory_heartbeats(&self) {
        if !heartbeat_dir_exists(&self.registry_dir) {
            return;
        }
        let updates: Vec<(ServiceKey, SystemTime)> = {
            let services = self.services.read();
            services
                .values()
                .filter_map(|entry| {
                    let key = entry.key();
                    let hb_ts = read_heartbeat_timestamp(&self.registry_dir, &key)?;
                    (hb_ts > entry.last_heartbeat).then_some((key, hb_ts))
                })
                .collect()
        };
        if updates.is_empty() {
            return;
        }
        let mut services = self.services.write();
        let mut changed = false;
        for (key, hb_ts) in updates {
            if let Some(entry) = services.get_mut(&key)
                && hb_ts > entry.last_heartbeat
            {
                entry.last_heartbeat = hb_ts;
                changed = true;
            }
        }
        if changed {
            self.publish_snapshot_from_map(&services);
        }
    }
}
