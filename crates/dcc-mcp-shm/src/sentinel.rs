//! Unix sentinel file lock helpers for `SharedBuffer`.
//!
//! Every create/open is serialized against orphan GC with a per-segment flock
//! file in a fixed directory. The file also carries `INIT:<pid>` / `READY:<pid>`
//! state so GC can distinguish an abandoned initialization from a foreign
//! zero-magic mapping.

// ── Unix sentinel file lock helpers ─────────────────────────────────────────

#[cfg(unix)]
pub(crate) fn sentinel_dir() -> std::path::PathBuf {
    // A fixed directory under /tmp keeps every process on the same host in
    // agreement, regardless of per-process TMPDIR overrides. Processes in
    // different containers still get different filesystems, which is correct.
    std::path::PathBuf::from("/tmp/dcc-mcp-shm")
}

#[cfg(unix)]
pub(crate) fn sentinel_lock_path(seg_name: &str) -> std::path::PathBuf {
    sentinel_dir().join(format!("{seg_name}.lock"))
}

/// Acquire the sentinel lock file with the given `flock` operation.
///
/// `LOCK_EX | LOCK_NB` is used by creation: failing it means a live buffer
/// already holds a shared lock, so a duplicate create can return
/// `AlreadyExists` instead of blocking forever. `LOCK_SH` is used by `open`
/// (brief blocking is fine while GC holds the exclusive lock).
///
/// After every acquisition the locked descriptor's inode is verified against
/// the path: a racing GC may have unlinked the file between `open` and `flock`,
/// and locking that stale inode must not authorize unlinking a replacement.
#[cfg(unix)]
pub(crate) enum SentinelAcquire {
    /// Lock held on the current sentinel file.
    Held(std::fs::File, std::path::PathBuf),
    /// Another live handle holds a conflicting lock (only for LOCK_NB calls).
    Contended,
    /// IO/permission/directory error — unrelated to segment existence.
    Failed,
}

#[cfg(unix)]
pub(crate) fn acquire_sentinel_lock(seg_name: &str, operation: i32) -> SentinelAcquire {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;

    if std::fs::create_dir_all(sentinel_dir()).is_err() {
        return SentinelAcquire::Failed;
    }
    // Shared buffers can be handed between users of the same host. A 0755
    // directory would block another user from creating/opening the sentinel;
    // the sticky bit keeps users from unlinking each other's lock files.
    let _ = std::fs::set_permissions(sentinel_dir(), std::fs::Permissions::from_mode(0o1777));
    let path = sentinel_lock_path(seg_name);
    let nonblocking = operation & libc::LOCK_NB != 0;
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
            Err(_) => return SentinelAcquire::Failed,
        };
        // `mode()` is masked by umask; set the exact mode explicitly so a
        // process running as another user can also lock the same sentinel.
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));

        let mut rc;
        loop {
            // SAFETY: `file` holds a valid open fd.
            rc = unsafe { libc::flock(file.as_raw_fd(), operation) };
            if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
        }
        if rc != 0 {
            let err = std::io::Error::last_os_error().raw_os_error();
            return if nonblocking && err == Some(libc::EWOULDBLOCK) {
                SentinelAcquire::Contended
            } else {
                SentinelAcquire::Failed
            };
        }

        // Confirm the locked inode still matches the path (see function docs).
        if let (Ok(fd_meta), Ok(path_meta)) = (file.metadata(), std::fs::metadata(&path))
            && fd_meta.dev() == path_meta.dev()
            && fd_meta.ino() == path_meta.ino()
        {
            return SentinelAcquire::Held(file, path);
        }
        // Inode mismatch: a GC replaced the file; retry with the new inode.
    }
    SentinelAcquire::Failed
}

/// Mark a sentinel as "initialization in progress" BEFORE creating the
/// mapping. A GC that finds a `ds_*` segment with `magic == 0` can only
/// reclaim it when this marker names a dead PID; an unmarked mapping with a
/// zero magic is foreign/unrelated and must be left alone.
#[cfg(unix)]
pub(crate) fn write_sentinel_state(file: &mut std::fs::File, state: &str) {
    use std::io::{Seek, SeekFrom, Write};
    if file.seek(SeekFrom::Start(0)).is_ok() {
        let _ = file.write_all(state.as_bytes());
        let _ = file.set_len(state.len() as u64);
    }
}

#[cfg(unix)]
fn read_sentinel_state(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 64];
    let n = file.read(&mut buf).ok()?;
    String::from_utf8(buf[..n].to_vec()).ok()
}

/// Return the PID recorded in an `INIT:<pid>` sentinel marker, if any.
#[cfg(unix)]
pub(crate) fn sentinel_init_pid(path: &std::path::Path) -> Option<u32> {
    read_sentinel_state(path)?
        .strip_prefix("INIT:")?
        .trim()
        .parse()
        .ok()
}

/// Downgrade an exclusively held sentinel lock to a shared lock on the same
/// descriptor. `flock` allows this on the same open file description.
#[cfg(unix)]
pub(crate) fn downgrade_sentinel_lock(file: &std::fs::File) -> bool {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `file` holds a valid open file descriptor owned by the caller.
    (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) }) == 0
}
