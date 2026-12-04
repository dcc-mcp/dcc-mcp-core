//! Orphan shared-memory segment collection for `SharedBuffer`.
//!
//! Runs at startup (and optionally in an idle loop) on Unix to remove stale
//! `ds_*` mappings whose TTL/age has expired and whose owner process is dead.
//! Windows kernel file-mappings are reference counted, so GC is a no-op there.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use ipckit::SharedMemory;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::atomic::Ordering;
use std::time::Duration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::buffer::{HEADER_MAGIC, SEGMENT_PREFIX, header_ref, ipc_not_found, is_header_expired};
#[cfg(unix)]
use crate::sentinel::{sentinel_dir, sentinel_init_pid, sentinel_lock_path};

#[cfg(unix)]
pub(crate) fn is_pid_alive_unix(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: Signal 0 only checks process existence without delivering a signal.
    let rc = unsafe { libc::kill(raw_pid, 0) };
    let alive = if rc == 0 {
        true
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    };
    if !alive {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        // A process whose main thread called pthread_exit leaves its leader in
        // zombie state while other threads keep writing the payload. Only treat
        // the PID as dead when the leader is a zombie AND no other thread is
        // left; field 20 of /proc/<pid>/stat is the thread count.
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(rparen) = stat.rfind(')')
        {
            let fields: Vec<&str> = stat[rparen + 1..].split_whitespace().collect();
            let zombie = fields
                .first()
                .is_some_and(|s| matches!(s.chars().next(), Some('Z' | 'X')));
            let threads = fields
                .get(17)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1);
            if zombie && threads <= 1 {
                return false;
            }
        }
    }
    true
}

#[cfg(unix)]
enum SentinelProbe {
    /// Sentinel exists and is held by at least one live handle (`EWOULDBLOCK`).
    InUse,
    /// Exclusive lock acquired; caller holds the lock file until dropped.
    Acquired(std::fs::File, std::path::PathBuf),
}

/// Probe the sentinel, creating it when absent so that every GC deletion is
/// serialized against a racing `create`/`open`. Without this, a delayed
/// collector holding no lock could unlink a replacement segment created after
/// the original had already gone.
#[cfg(unix)]
fn probe_sentinel_lock(seg_name: &str) -> SentinelProbe {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;

    let _ = std::fs::create_dir_all(sentinel_dir());
    let path = sentinel_lock_path(seg_name);
    // Retry a few times: a racing GC may replace the sentinel file between our
    // open and flock, in which case the inode check below fails and we re-open.
    for _ in 0..4 {
        let file = match std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o666)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) => return SentinelProbe::InUse,
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));

        // `flock` can be interrupted by a signal; retry on EINTR instead of
        // misclassifying the probe as "another handle is in use".
        let rc = loop {
            // SAFETY: `file` holds a valid open file descriptor.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break rc;
            }
        };
        if rc != 0 {
            return SentinelProbe::InUse;
        }
        // Verify the descriptor we locked is still the file at `path`. Without
        // this, GC could hold a stale inode and unlink a replacement segment.
        if let (Ok(fd_meta), Ok(path_meta)) = (file.metadata(), std::fs::metadata(&path))
            && fd_meta.dev() == path_meta.dev()
            && fd_meta.ino() == path_meta.ino()
        {
            return SentinelProbe::Acquired(file, path);
        }
    }
    SentinelProbe::InUse
}

// ── Orphan GC ───────────────────────────────────────────────────────────────

/// Scan the OS shared-memory namespace for `ds_*` segments whose TTL/age
/// has expired and whose owner/handles are no longer alive, and remove them.
///
/// Returns the number of segments removed.
///
/// # Platform note
/// On **Linux**, scans `/dev/shm` and the sentinel lock directory;
/// on **macOS**, scans the sentinel lock directory (`/tmp/dcc-mcp-shm/`)
/// because `shm_open` registers segments in the kernel `pshm` namespace rather
/// than `/tmp`;
/// on **Windows**, the kernel reference-counts named file-mappings — they
/// vanish when all handles close, so GC is a no-op.
///
/// Call this at startup and optionally in an idle timer.
pub fn gc_orphans(max_age: Duration) -> usize {
    #[cfg(target_os = "linux")]
    {
        gc_orphans_scan("/dev/shm", max_age)
    }
    #[cfg(target_os = "macos")]
    {
        gc_orphans_scan_sentinels(max_age)
    }
    #[cfg(windows)]
    {
        let _ = max_age;
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = max_age;
        0
    }
}

/// Compute the age of a segment, returning `None` for a malformed creation
/// timestamp instead of panicking. One bad entry must not abort the GC scan.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn segment_age(created_at_secs: u64) -> Option<Duration> {
    let created = UNIX_EPOCH.checked_add(Duration::from_secs(created_at_secs))?;
    SystemTime::now().duration_since(created).ok()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn try_gc_segment(fname: &str, max_age: Duration) -> bool {
    use std::ffi::CString;

    // Holding the exclusive sentinel from this point through unlink serializes
    // GC against create/open of the same name (including when the sentinel was
    // absent at probe time).
    let probe = probe_sentinel_lock(fname);
    let (lock_file, lock_path) = match probe {
        SentinelProbe::InUse => return false,
        SentinelProbe::Acquired(file, path) => (file, path),
    };

    // Keep the guard's cleanup path in one place even on early returns.
    struct SentinelGuard {
        file: std::fs::File,
        path: std::path::PathBuf,
        remove_on_drop: bool,
    }
    impl Drop for SentinelGuard {
        fn drop(&mut self) {
            use std::os::unix::fs::MetadataExt;
            if self.remove_on_drop {
                // Never unlink a replacement file created by a live handle.
                let same_inode = self
                    .file
                    .metadata()
                    .ok()
                    .zip(std::fs::metadata(&self.path).ok())
                    .map(|(fd, at_path)| fd.dev() == at_path.dev() && fd.ino() == at_path.ino())
                    .unwrap_or(false);
                if same_inode {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }
    }
    let mut guard = SentinelGuard {
        file: lock_file,
        path: lock_path,
        // Never delete the sentinel on an early return: even a sentinel GC
        // just created may now be protecting a live/expired-but-in-use mapping.
        // On macOS that is the only way `gc_orphans` can find the segment.
        remove_on_drop: false,
    };

    let shm = match SharedMemory::open(fname) {
        Ok(s) => s,
        Err(e) => {
            // Only a confirmed NotFound means the segment is gone and the
            // sentinel is stale. Other errors (permission, EMFILE, mmap) say
            // nothing about existence — deleting the sentinel there could
            // strip a live segment of its GC protection.
            if ipc_not_found(&e) {
                guard.remove_on_drop = true;
            }
            return false;
        }
    };

    // SAFETY: `header_ref` validates `shm.size() >= HEADER_SIZE` and alignment.
    let header = match unsafe { header_ref(&shm) } {
        Ok(h) => h,
        Err(_) => return false,
    };
    let magic = header.magic.load(Ordering::Acquire);
    // A creator that died before publishing `magic` leaves an uninitialized
    // mapping behind. The sentinel has been held exclusively since process
    // start (create acquires it before `SharedMemory::create`), so a magic==0
    // segment under our sentinel can only be an abandoned initialization —
    // provided the recorded owner is dead and the age/TTL has expired.
    let half_initialized = magic == 0;
    if !half_initialized && magic != HEADER_MAGIC {
        // Unrelated foreign mapping with this prefix: never touch it.
        return false;
    }

    // A half-initialized mapping is only ours when the sentinel carries an
    // INIT marker written by `create_with_ttl`; an unmarked zero-magic mapping
    // is unrelated and must never be reclaimed.
    let abandoned_owner = if half_initialized {
        sentinel_init_pid(&guard.path)
    } else {
        None
    };
    if half_initialized && abandoned_owner.is_none() {
        return false;
    }
    let owner_pid = if half_initialized {
        abandoned_owner.unwrap()
    } else {
        header.owner_pid.load(Ordering::Acquire)
    };
    if is_pid_alive_unix(owner_pid) {
        return false;
    }

    let created_at_secs = header.created_at_secs;
    let ttl_secs = header.ttl_secs;
    let expired_by_ttl = is_header_expired(created_at_secs, ttl_secs);
    let age = segment_age(created_at_secs);
    let expired_by_age = ttl_secs == 0 && age.is_some_and(|age| age >= max_age);
    // Half-initialized mappings have no trustworthy timestamp: the sentinel's
    // own modification time is the only reliable age signal. With max_age == ZERO
    // (explicit GC) the dead-owner sentinel is already proof enough.
    let abandoned_init = half_initialized
        && (max_age.is_zero()
            || std::fs::metadata(&guard.path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= max_age));

    if !expired_by_ttl && !expired_by_age && !abandoned_init {
        return false;
    }

    drop(shm);

    let link_name = if fname.starts_with('/') {
        fname.to_string()
    } else {
        format!("/{fname}")
    };
    let Ok(c_name) = CString::new(link_name) else {
        return false;
    };
    // SAFETY: `c_name` is a valid NUL-terminated C string.
    let rc = unsafe { libc::shm_unlink(c_name.as_ptr()) };
    if rc == 0 {
        // The segment is gone; the sentinel is now stale even if it existed
        // before this scan. Remove it under the exclusive lock we still hold.
        guard.remove_on_drop = true;
        drop(guard);
        true
    } else {
        false
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn gc_orphans_scan(shm_dir: &str, max_age: Duration) -> usize {
    let mut removed = 0;

    if let Ok(dir) = std::fs::read_dir(shm_dir) {
        for entry in dir.flatten() {
            let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !fname.starts_with(SEGMENT_PREFIX) {
                continue;
            }
            if try_gc_segment(&fname, max_age) {
                removed += 1;
            }
        }
    }

    // Prune any leftover sentinel `.lock` files whose `/dev/shm` segment is already gone.
    removed += gc_orphans_scan_sentinels(max_age);
    removed
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn gc_orphans_scan_sentinels(max_age: Duration) -> usize {
    let Ok(dir) = std::fs::read_dir(sentinel_dir()) else {
        return 0;
    };

    let mut removed = 0;
    for entry in dir.flatten() {
        let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(seg_name) = fname.strip_suffix(".lock") else {
            continue;
        };
        if !seg_name.starts_with(SEGMENT_PREFIX) {
            continue;
        }
        if try_gc_segment(seg_name, max_age) {
            removed += 1;
        }
    }
    removed
}
