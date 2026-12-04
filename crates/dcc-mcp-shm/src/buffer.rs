//! `SharedBuffer` — a named, fixed-size region of memory visible to multiple
//! OS processes via ipckit's OS-native shared memory.
//!
//! # Design
//! We back each buffer with an ipckit `SharedMemory` region (POSIX `shm_open`
//! on Unix, `CreateFileMappingW` on Windows) so that:
//!  1. The same `SharedBuffer` can be opened by another process using the
//!     segment name.
//!  2. The OS reclaims the memory when the last handle is dropped (RAII).
//!  3. On Windows the kernel reference-counts named file-mappings; on Unix
//!     the owner's Drop calls `shm_unlink`.
//!  4. Cross-process reads and writes are synchronized with a 64-byte
//!     cache-line-aligned atomic lock word (see [`RegionHeader::seq`]): bit 0 is
//!     the active-writer flag, bits 1..31 the generation, bits 32..63 the
//!     owning PID. Payload and metadata are published by a single release CAS.
//!
//! # Header layout (64 bytes)
//! ```text
//! Offset  Size  Content
//! 0       8     magic (AtomicU64: 0xDCC0_0000_5348_4D02)
//! 8       8     seq (AtomicU64: lock word — bit 0 = active, bits 1..31 = generation,
//!                     bits 32..63 = owner PID; 0 in every stable word)
//! 16      8     data_len (AtomicU64: logical data length)
//! 24      8     capacity (u64: max data bytes, excluding header)
//! 32      8     created_at_secs (u64: UNIX timestamp)
//! 40      8     ttl_secs (u64: 0 = no TTL)
//! 48      4     owner_pid (AtomicU32: creator process id)
//! 52      4     writer_pid (AtomicU32: reserved legacy field, always 0)
//! 56      8     flags (AtomicU64: bit 0 = compressed, bits 1.. = reserved)
//! 64      ..    User data (up to `capacity` bytes)
//!
//! All mutable header fields and every payload byte are accessed as 64-bit
//! atomics (or aligned 32-bit atomics for PIDs in their own word). Mixing
//! access widths over overlapping bytes would be undefined behaviour on
//! weakly ordered CPUs, so the payload is written/read exclusively through
//! `AtomicU64` with a zero-padded tail.
//! ```
//!
//! # Orphan GC
//! DCC applications can crash at any time, leaving shared memory segments
//! behind.  Call [`gc_orphans`] at startup (and optionally in an idle loop)
//! to scan for and remove stale segments whose TTL/age has expired and whose
//! owner process and sentinel handles are no longer alive.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use crate::sentinel::{
    SentinelAcquire, acquire_sentinel_lock, downgrade_sentinel_lock, write_sentinel_state,
};
use ipckit::{IpcError, SharedMemory};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{ShmError, ShmResult};
pub use crate::gc::gc_orphans;

// ── Header stored at byte 0 of the shared region ────────────────────────────

/// Fixed-size cache-line-aligned header written at the start of every shared region.
///
/// Total size: 64 bytes.
#[repr(C, align(64))]
pub(crate) struct RegionHeader {
    /// Magic marker to detect corruption (0xDCC0_0000_5348_4D02).
    /// Written last with `Ordering::Release` in `create_with_ttl`.
    pub magic: AtomicU64,
    /// Cross-process lock word: bit 0 = active writer, bits 1..31 = generation,
    /// bits 32..63 = owning PID. A single CAS binds generation and owner.
    pub seq: AtomicU64,
    /// Logical data length (may be <= capacity).
    pub data_len: AtomicU64,
    /// Capacity in bytes (excludes header) — stored so `open` can recover
    /// the original value even when the OS rounds up the mapping size.
    pub capacity: u64,
    /// Creation timestamp (seconds since UNIX epoch).
    pub created_at_secs: u64,
    /// Time-to-live in seconds (0 = no TTL / never expires).
    pub ttl_secs: u64,
    /// Creator process ID (`std::process::id()`), used by orphan GC.
    pub owner_pid: AtomicU32,
    /// Reserved (legacy slot; the live writer PID now lives in `seq`'s lock
    /// word). Kept for header layout stability; always zero.
    pub writer_pid: AtomicU32,
    /// Header flags accessed as one 64-bit atomic: bit 0 = compressed.
    pub flags: AtomicU64,
}

const HEADER_FLAG_COMPRESSED: u64 = 1;

const _: () = {
    assert!(std::mem::size_of::<RegionHeader>() == 64);
    assert!(std::mem::align_of::<RegionHeader>() == 64);
    assert!(std::mem::offset_of!(RegionHeader, magic) == 0);
    assert!(std::mem::offset_of!(RegionHeader, seq) == 8);
    assert!(std::mem::offset_of!(RegionHeader, data_len) == 16);
    assert!(std::mem::offset_of!(RegionHeader, capacity) == 24);
    assert!(std::mem::offset_of!(RegionHeader, created_at_secs) == 32);
    assert!(std::mem::offset_of!(RegionHeader, ttl_secs) == 40);
    assert!(std::mem::offset_of!(RegionHeader, owner_pid) == 48);
    assert!(std::mem::offset_of!(RegionHeader, writer_pid) == 52);
    assert!(std::mem::offset_of!(RegionHeader, flags) == 56);
};

pub(crate) const HEADER_MAGIC: u64 = 0xDCC0_0000_5348_4D02;
pub(crate) const HEADER_SIZE: usize = std::mem::size_of::<RegionHeader>();
pub(crate) const SEGMENT_PREFIX: &str = "ds_";
pub(crate) const DEFAULT_SEQLOCK_TIMEOUT: Duration = Duration::from_secs(2);
const OPEN_MAGIC_TIMEOUT: Duration = Duration::from_millis(100);

// ── Seqlock "lock word" encoding ─────────────────────────────────────────────
//
// A single 64-bit atomic (`RegionHeader.seq`) carries both the generation and
// the owning PID so an acquire (or crashed-writer takeover) binds the owner to
// a generation in ONE CAS. This closes the window where a separate writer_pid
// store could race a second recovery and produce two concurrent writers.
//
//   bit  0      : locked flag (1 = writer holds the slot, 0 = stable)
//   bits 1..31  : generation (31 bits, incremented once per committed write)
//   bits 32..63 : owner PID (0 in every stable word)
// The generation mask MUST be 31 bits so it cannot overlap the PID field's
// lowest bit at position 32; otherwise an odd PID corrupts lw_gen().
const LW_LOCKED: u64 = 1;
const LW_GEN_MASK: u64 = 0x7FFF_FFFF;
const LW_PID_SHIFT: u32 = 32;

#[inline]
fn lw_stable(generation: u64) -> u64 {
    (generation & LW_GEN_MASK) << 1
}

#[inline]
fn lw_active(generation: u64, pid: u32) -> u64 {
    lw_stable(generation) | ((u64::from(pid)) << LW_PID_SHIFT) | LW_LOCKED
}

#[inline]
fn lw_gen(word: u64) -> u64 {
    (word >> 1) & LW_GEN_MASK
}

#[inline]
fn lw_pid(word: u64) -> u32 {
    (word >> LW_PID_SHIFT) as u32
}

#[inline]
fn lw_is_locked(word: u64) -> bool {
    word & LW_LOCKED != 0
}

/// Prefix used for all ipckit segment names created by dcc-mcp-shm.
/// Maximum length for a POSIX shared-memory name (macOS limit is ~31 bytes).
const MAX_SEGMENT_NAME_LEN: usize = 31;

/// Build a segment name from an id, ensuring it stays within POSIX limits.
///
/// If `prefix + id` exceeds `MAX_SEGMENT_NAME_LEN`, the id is truncated.
fn segment_name(id: &str) -> String {
    let max_id_len = MAX_SEGMENT_NAME_LEN.saturating_sub(SEGMENT_PREFIX.len());
    if id.len() <= max_id_len {
        format!("{SEGMENT_PREFIX}{id}")
    } else {
        format!("{SEGMENT_PREFIX}{}", &id[..max_id_len])
    }
}

/// Normalize an externally supplied segment name to the bare form used for
/// sentinel paths. ipckit treats `/ds_x` and `ds_x` as the same POSIX name, but
/// `PathBuf::join` would interpret a leading `/` as absolute and write the
/// sentinel outside our fixed directory. Callers hand us `SharedBuffer::name()`
/// (bare), but accept slash-prefixed forms defensively: ipckit normalizes any
/// number of leading slashes, so we must strip ALL of them or a `//ds_x` would
/// still produce an absolute sentinel path outside the fixed directory.
#[cfg(unix)]
fn normalize_segment_name(name: &str) -> &str {
    name.trim_start_matches('/')
}

/// Reject externally supplied names that could escape the fixed sentinel
/// directory (path separators, parent traversal, NUL) or exceed the POSIX
/// `shm_open` name limit. The name is checked AFTER leading-slash removal so
/// `/ds_x` and `ds_x` stay interchangeable, matching ipckit normalization.
fn validate_segment_name(name: &str) -> ShmResult<()> {
    if name.is_empty()
        || name.len() > MAX_SEGMENT_NAME_LEN
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains('\0')
    {
        return Err(ShmError::InvalidArgument(format!(
            "invalid shared-memory segment name: {name:?}"
        )));
    }
    Ok(())
}

/// Classify an ipckit error as "the named segment definitely does not exist".
/// Matching the typed error instead of its Display string keeps this correct
/// if the wording changes.
pub(crate) fn ipc_not_found(err: &IpcError) -> bool {
    matches!(err, IpcError::NotFound(_))
}

/// Generate a short random id suitable for use as a segment name component.
///
/// Returns the first 16 hex characters of a UUID v4 (64 bits of randomness),
/// which keeps the total segment name well under the macOS 31-byte limit.
pub(crate) fn short_id() -> String {
    Uuid::new_v4().simple().to_string()[..16].to_string()
}

// ── Atomic SHM header & payload helpers ─────────────────────────────────────

/// Obtain a shared reference to the [`RegionHeader`] at offset 0 of `shm`.
///
/// # Safety
/// Caller must ensure `shm` has been initialized (or `magic` is checked with
/// `Ordering::Acquire` before reading immutable fields) and remains mapped for
/// the returned lifetime.
pub(crate) unsafe fn header_ref(shm: &SharedMemory) -> ShmResult<&RegionHeader> {
    if shm.size() < HEADER_SIZE {
        return Err(ShmError::Internal("shm too small for header".into()));
    }
    let ptr = shm.as_ptr().cast::<RegionHeader>();
    if !ptr.is_aligned() {
        return Err(ShmError::Mmap(
            "shared memory base pointer is not 64-byte aligned".into(),
        ));
    }
    // SAFETY: `ptr` is non-null, 64-byte aligned, and `shm.size() >= HEADER_SIZE`.
    Ok(unsafe { &*ptr })
}

/// Number of 8-byte words needed to hold `len` payload bytes.
fn payload_words(len: usize) -> usize {
    len.div_ceil(8)
}

/// Write payload bytes into SHM using 64-bit atomics exclusively.
///
/// Every byte in the final word is stored in the same atomic operation: the
/// unused tail bytes are explicitly zeroed. This keeps all payload accesses
/// at one atomic width, which is required to avoid data races when a reader
/// observes a different logical length than the writer.
///
/// # Safety
/// `payload_ptr` must be 8-byte aligned and point to at least
/// `payload_words(data.len()) * 8` writable bytes inside the mapping.
unsafe fn write_payload_atomic(payload_ptr: *mut u8, data: &[u8]) {
    let word_base = payload_ptr.cast::<u64>();
    for i in 0..payload_words(data.len()) {
        let off = i * 8;
        let mut buf = [0u8; 8];
        let available = (data.len() - off).min(8);
        buf[..available].copy_from_slice(&data[off..off + available]);
        // SAFETY: `payload_ptr` is 8-byte aligned and `off + 8` lies inside the
        // region because callers reserve `payload_words(len) * 8` bytes.
        unsafe {
            AtomicU64::from_ptr(word_base.add(i)).store(u64::from_ne_bytes(buf), Ordering::Relaxed);
        }
    }
}

/// Read `out.len()` payload bytes from SHM using 64-bit atomics exclusively.
///
/// # Safety
/// `payload_ptr` must be 8-byte aligned and point to at least
/// `payload_words(out.len()) * 8` readable bytes inside the mapping.
unsafe fn read_payload_atomic(payload_ptr: *const u8, out: &mut [u8]) {
    let word_base = payload_ptr.cast::<u64>().cast_mut();
    for i in 0..payload_words(out.len()) {
        // SAFETY: `payload_ptr` is 8-byte aligned and `i * 8 + 8 <= out.len()` rounded up.
        let word = unsafe { AtomicU64::from_ptr(word_base.add(i)).load(Ordering::Relaxed) };
        let off = i * 8;
        let available = (out.len() - off).min(8);
        out[off..off + available].copy_from_slice(&word.to_ne_bytes()[..available]);
    }
}

/// Bounded backoff helper for seqlock contention loops.
#[inline]
fn contention_backoff(spins: &mut u32) {
    if *spins < 64 {
        std::hint::spin_loop();
    } else if *spins < 128 {
        std::thread::yield_now();
    } else {
        std::thread::sleep(Duration::from_micros(50));
    }
    *spins = spins.saturating_add(1);
}

/// Convert a timeout into a deadline without panicking on unrepresentable
/// values (for example `Duration::MAX`). A saturated deadline means "wait
/// effectively forever"; all loops still make progress via backoff.
fn deadline_from(timeout: Duration) -> Instant {
    Instant::now().checked_add(timeout).unwrap_or_else(|| {
        // `Instant::now() + Duration::MAX` overflows. Far-future sentinel keeps
        // wait loops alive without introducing a panic path.
        Instant::now() + Duration::from_secs(24 * 60 * 60 * 365 * 100)
    })
}

/// Acquire the local mutex with a bounded wait so a zero/short timeout is not
/// defeated by another clone holding the guard while it waits on the
/// cross-process seqlock. The deadline is computed before this call.
fn lock_shm_within<'a>(
    mutex: &'a parking_lot::Mutex<SharedMemory>,
    deadline: Instant,
) -> ShmResult<parking_lot::MutexGuard<'a, SharedMemory>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    mutex
        .try_lock_for(remaining)
        .ok_or_else(|| ShmError::Internal("timed out waiting for local SharedBuffer lock".into()))
}

/// ipckit creates POSIX shm objects with mode `0666 & ~umask`; a common
/// umask of 022 would leave a segment unwritable by another user. Since we
/// just created the object, open it once by name and widen its mode through
/// the descriptor. Failure is reported as a create error so the cross-user
/// contract is never silently broken.
#[cfg(unix)]
fn widen_shm_permissions(seg_name: &str) -> ShmResult<()> {
    use std::ffi::CString;

    let name = format!("/{seg_name}");
    let Ok(c_name) = CString::new(name) else {
        return Err(ShmError::InvalidArgument(
            "shared-memory segment name contains NUL".into(),
        ));
    };
    // SAFETY: `c_name` is a valid NUL-terminated name of the object we just
    // created under the exclusive sentinel lock.
    let fd = unsafe { libc::shm_open(c_name.as_ptr(), libc::O_RDWR, 0o666) };
    if fd < 0 {
        return Err(ShmError::Internal(
            "unable to reopen shared-memory segment for permission setup".into(),
        ));
    }
    let rc = unsafe { libc::fchmod(fd, 0o666) };
    unsafe { libc::close(fd) };
    if rc != 0 {
        return Err(ShmError::Internal(
            "unable to set shared-memory segment permissions".into(),
        ));
    }
    Ok(())
}

/// Acquire the writer slot: CAS a stable lock word to an active one that
/// encodes BOTH the generation and our PID, so no separate writer_pid store
/// can race a recovery and produce two concurrent writers. Returns the active
/// lock word the caller must CAS back to a stable word on commit.
fn acquire_write_seq(header: &RegionHeader, deadline: Instant) -> ShmResult<u64> {
    let seq = &header.seq;
    let me = std::process::id();
    let mut spins = 0u32;
    loop {
        let word = seq.load(Ordering::Acquire);
        if !lw_is_locked(word) {
            let active = lw_active(lw_gen(word), me);
            if seq
                .compare_exchange_weak(word, active, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                fence(Ordering::Release);
                return Ok(active);
            }
        } else if let Some(recovered) = recover_stale_writer(header, word) {
            return Ok(recovered);
        }
        if Instant::now() >= deadline {
            return Err(ShmError::Internal(
                "timed out waiting for SharedBuffer writer lock (stalled or crashed writer)".into(),
            ));
        }
        contention_backoff(&mut spins);
    }
}

/// Recover an active lock word whose recorded owner PID is dead.
///
/// The owner PID is encoded in `word` itself, so the CAS that takes over also
/// replaces the PID atomically — a second contender sees our PID (alive) and
/// cannot take over. Returns the new active word the caller now owns.
fn recover_stale_writer(header: &RegionHeader, word: u64) -> Option<u64> {
    debug_assert!(lw_is_locked(word));
    let owner_pid = lw_pid(word);
    if owner_pid == 0 || is_pid_alive(owner_pid) {
        return None;
    }
    let claimed = lw_active(lw_gen(word), std::process::id());
    if header
        .seq
        .compare_exchange(word, claimed, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return None;
    }
    fence(Ordering::Release);
    header.data_len.store(0, Ordering::Relaxed);
    header.flags.store(0, Ordering::Relaxed);
    Some(claimed)
}

/// Try to abandon a write left behind by a dead process so a reader (or any
/// other handle) can observe a stable snapshot again.
///
/// A reader that sees an active lock word owned by a dead PID takes over the
/// slot with the same single CAS as a writer, then rolls the generation forward
/// with empty payload and flags. The original writer is gone, so no live
/// writer's data can be lost by the rollback. Returns `true` when a takeover
/// happened and the caller should retry its snapshot.
fn recover_for_reader(header: &RegionHeader, word: u64) -> bool {
    match recover_stale_writer(header, word) {
        Some(claimed) => commit_write(header, claimed).is_ok(),
        None => false,
    }
}

/// Commit a written generation by CAS-ing our active word to the next stable
/// word. Fails if we lost ownership (should not happen: only the owner can
/// commit, and it does so before any recovery can observe a dead PID).
fn commit_write(header: &RegionHeader, active_word: u64) -> ShmResult<()> {
    let stable = lw_stable(lw_gen(active_word).wrapping_add(1));
    match header
        .seq
        .compare_exchange(active_word, stable, Ordering::AcqRel, Ordering::Relaxed)
    {
        Ok(_) => Ok(()),
        Err(_) => Err(ShmError::Internal(
            "lost SharedBuffer writer lock during commit".into(),
        )),
    }
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    crate::gc::is_pid_alive_unix(pid)
}

/// Interpret `OpenProcess` failure conservatively: only `ERROR_INVALID_PARAMETER`
/// proves the PID does not exist. In particular `ERROR_ACCESS_DENIED` means the
/// process exists (we just cannot query it), so a live writer must never be
/// mistaken for a crashed one — that would break seqlock mutual exclusion.
#[cfg(windows)]
fn open_process_failure_means_dead(last_error: u32) -> bool {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    last_error == ERROR_INVALID_PARAMETER
}

#[cfg(windows)]
fn is_pid_alive(pid: u32) -> bool {
    // Query the OS process table directly. Raw FFI declarations avoid adding
    // a `windows-sys` dependency for a few calls (same pattern as the gateway
    // process-liveness probe).
    unsafe extern "system" {
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> isize;
        fn WaitForSingleObject(hHandle: isize, dwMilliseconds: u32) -> u32;
        fn CloseHandle(hObject: isize) -> i32;
        fn GetLastError() -> u32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;

    if pid == 0 || pid == u32::MAX {
        return false;
    }
    // SAFETY: every handle is checked before use and closed on all paths.
    unsafe {
        // `SYNCHRONIZE` is required for the handle to be waitable; without it
        // WaitForSingleObject returns WAIT_FAILED even for a live process,
        // which would make a dead writer look alive and block recovery.
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid);
        if handle == 0 {
            return !open_process_failure_means_dead(GetLastError());
        }
        // WAIT_OBJECT_0 -> exited; WAIT_TIMEOUT -> still running. Any other
        // result (e.g. WAIT_FAILED) is indeterminate: stay conservative and
        // treat the writer as alive rather than risk a false takeover.
        let wait = WaitForSingleObject(handle, 0);
        CloseHandle(handle);
        wait != WAIT_OBJECT_0
    }
}

#[cfg(not(any(unix, windows)))]
fn is_pid_alive(_pid: u32) -> bool {
    // Unknown platform: stay conservative, a crashed writer must never cause
    // two processes to believe they both hold the seqlock.
    true
}

/// RAII guard that recovers the seqlock header if a writer panics mid-write.
struct SeqWriteGuard<'a> {
    header: &'a RegionHeader,
    active_word: u64,
    armed: bool,
}

impl Drop for SeqWriteGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.header.data_len.store(0, Ordering::Relaxed);
            self.header.flags.store(0, Ordering::Relaxed);
            // Release-publish the next stable word so readers never see a torn
            // snapshot. Only the owner's active word can be transitioned.
            let _ = commit_write(self.header, self.active_word);
        }
    }
}

// ── BufferHandle — the Arc-backed inner state ────────────────────────────────

struct BufferInner {
    /// The ipckit shared memory region (declared before `sentinel_lock` so
    /// `SharedMemory::drop` unmaps/unlinks before releasing the sentinel lock).
    shm: Mutex<SharedMemory>,
    /// Capacity in bytes (does NOT include the header).
    capacity: usize,
    /// Whether this handle created the segment (the only case where dropping
    /// it may unlink the shared-memory name).
    #[cfg(unix)]
    is_owner: bool,
    /// Shared file lock held on Unix while this handle is alive so
    /// `gc_orphans_scan` never unlinks an in-use segment.
    #[cfg(unix)]
    sentinel_lock: Option<std::fs::File>,
    #[cfg(unix)]
    sentinel_path: Option<std::path::PathBuf>,
}

impl Drop for BufferInner {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let (Some(file), Some(path)) = (self.sentinel_lock.take(), self.sentinel_path.take()) {
            use std::os::unix::io::AsRawFd;
            // Only remove the sentinel file if we are the segment owner, the
            // path still refers to the same inode we locked, and we can take
            // the exclusive lock (no other process or handle holds LOCK_SH).
            // Removing it from a non-owner handle would hide a still-live
            // segment from the macOS sentinel-only GC.
            // SAFETY: `file` is an open file descriptor owned by this struct.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            let inode_matches = file
                .metadata()
                .ok()
                .zip(std::fs::metadata(&path).ok())
                .map(|(fd, at_path)| {
                    use std::os::unix::fs::MetadataExt;
                    fd.dev() == at_path.dev() && fd.ino() == at_path.ino()
                })
                .unwrap_or(false);
            if self.is_owner && rc == 0 && inode_matches {
                let _ = std::fs::remove_file(path);
            }
            drop(file);
        }
    }
}

// ── Public API ───────────────────────────────────────────────────────────────

/// A fixed-capacity shared memory buffer backed by an ipckit shared segment.
///
/// Multiple `SharedBuffer` handles can map the same segment by calling
/// [`SharedBuffer::open`].
#[derive(Clone)]
pub struct SharedBuffer {
    inner: Arc<BufferInner>,
    /// Human-readable name / ID (also part of the ipckit segment name).
    pub id: String,
}

impl fmt::Debug for SharedBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedBuffer")
            .field("id", &self.id)
            .field("capacity", &self.inner.capacity)
            .finish()
    }
}

impl SharedBuffer {
    /// Create a new buffer backed by an ipckit shared memory segment.
    ///
    /// `capacity` is the maximum number of *data* bytes (header is added
    /// automatically).
    pub fn create(capacity: usize) -> ShmResult<Self> {
        Self::create_with_ttl(short_id(), capacity, None)
    }

    /// Create a buffer with an explicit string id (used as the ipckit segment name).
    pub fn create_with_id(id: impl Into<String>, capacity: usize) -> ShmResult<Self> {
        Self::create_with_ttl(id, capacity, None)
    }

    /// Create a buffer with an optional time-to-live.
    ///
    /// When `ttl` is `Some`, the segment header stores the creation timestamp
    /// and TTL so that [`gc_orphans`] can detect and remove stale segments
    /// left behind by crashed DCC processes.
    pub fn create_with_ttl(
        id: impl Into<String>,
        capacity: usize,
        ttl: Option<Duration>,
    ) -> ShmResult<Self> {
        if capacity == 0 {
            return Err(ShmError::InvalidArgument(
                "capacity must be greater than 0".into(),
            ));
        }

        let id = id.into();
        let seg_name = segment_name(&id);
        validate_segment_name(&seg_name)?;
        // Reserve up to 7 bytes of padding so the final payload word can be
        // written as a single 64-bit atomic even when `capacity` is not a
        // multiple of 8. The logical capacity exposed to callers is unchanged.
        let total = HEADER_SIZE
            .checked_add(capacity)
            .and_then(|n| n.checked_add(7))
            .ok_or_else(|| ShmError::InvalidArgument("capacity overflows address space".into()))?;

        // Register the sentinel lock BEFORE creating the segment so a racing
        // `gc_orphans` can never observe a freshly created, headerless mapping
        // and unlink it as an orphan. Registering it after create leaves a
        // window where the mapping exists with magic == 0 and no lock.
        #[cfg(unix)]
        let (mut sentinel_lock, sentinel_path) = {
            // Non-blocking exclusive acquisition: a live buffer of the same
            // name holds LOCK_SH, so a duplicate create fails fast with
            // AlreadyExists instead of waiting forever behind a live segment.
            // IO/permission failures are reported as-is, not mislabeled.
            match acquire_sentinel_lock(&seg_name, libc::LOCK_EX | libc::LOCK_NB) {
                SentinelAcquire::Held(file, path) => (Some(file), Some(path)),
                // Contention only says somebody holds the lock — it does not
                // prove a mapping exists. GC briefly takes the same exclusive
                // lock while pruning sentinels. Verify the name directly (we
                // still hold no lock) before reporting AlreadyExists.
                SentinelAcquire::Contended => {
                    return if SharedMemory::open(&seg_name).is_ok() {
                        Err(ShmError::AlreadyExists { name: id.clone() })
                    } else {
                        Err(ShmError::Internal(
                            "shared-memory sentinel lock is temporarily held".into(),
                        ))
                    };
                }
                SentinelAcquire::Failed => {
                    return Err(ShmError::Internal(
                        "unable to acquire shared-memory sentinel lock".into(),
                    ));
                }
            }
        };

        #[cfg(unix)]
        if let (Some(file), Some(_path)) = (sentinel_lock.as_mut(), sentinel_path.as_ref()) {
            // An existing mapping must not have its READY marker overwritten:
            // duplicate creates must fail and leave the live segment's
            // sentinel state intact.
            if SharedMemory::open(&seg_name).is_ok() {
                return Err(ShmError::AlreadyExists { name: id.clone() });
            }
            // Record the creator under the exclusive sentinel lock BEFORE the
            // mapping exists, so GC can tell an abandoned initialization from
            // an unrelated zero-filled mapping with the same name prefix.
            // `write_sentinel_state` truncates any previous marker.
            if write_sentinel_state(file, &format!("INIT:{}", std::process::id())).is_err() {
                return Err(ShmError::Internal(
                    "unable to write shared-memory sentinel state".into(),
                ));
            }
        }

        let mut shm = match SharedMemory::create(&seg_name, total) {
            Ok(shm) => shm,
            Err(e) => {
                let msg = e.to_string();
                let already_exists = matches!(e, IpcError::AlreadyExists(_));
                #[cfg(unix)]
                {
                    // Only "already exists" can correspond to a live/orphan
                    // segment that GC must still be able to discover via the
                    // sentinel. On every other failure no segment was created,
                    // so remove the sentinel while we STILL hold its exclusive
                    // lock, verifying the inode first so a waiting creator
                    // cannot attach to a replaced file.
                    if let (Some(mut file), Some(path)) = (sentinel_lock, sentinel_path) {
                        if already_exists {
                            // A racing creator won. Restore the marker for the
                            // surviving mapping; our INIT must not make GC
                            // treat its zero-magic window as our orphan.
                            if let Ok(existing) = SharedMemory::open(&seg_name)
                                && let Ok(header) = unsafe { header_ref(&existing) }
                            {
                                let owner = header.owner_pid.load(Ordering::Acquire);
                                if owner != 0 {
                                    let _ =
                                        write_sentinel_state(&mut file, &format!("READY:{owner}"));
                                }
                            }
                        } else if crate::sentinel::sentinel_inode_matches(&file, &path) {
                            let _ = std::fs::remove_file(&path);
                        }
                        // Dropping the file releases the lock last.
                        drop(file);
                    }
                }
                return Err(if already_exists {
                    ShmError::AlreadyExists { name: id.clone() }
                } else {
                    ShmError::Internal(format!("SharedMemory::create failed: {msg}"))
                });
            }
        };

        #[cfg(unix)]
        widen_shm_permissions(&seg_name)?;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let ttl_secs = ttl.map(|d| d.as_secs()).unwrap_or(0);

        let base = shm.as_mut_ptr();
        if shm.size() < total || !base.cast::<RegionHeader>().is_aligned() {
            return Err(ShmError::Mmap(
                "shared memory mapping is unaligned or smaller than requested size".into(),
            ));
        }
        let hdr_ptr = base.cast::<RegionHeader>();
        // SAFETY: `hdr_ptr` is 64-byte aligned and `shm.size() >= total >= HEADER_SIZE`.
        // Non-atomic immutable fields are initialized before publishing `magic` with
        // `Ordering::Release`.
        unsafe {
            std::ptr::addr_of_mut!((*hdr_ptr).capacity).write(capacity as u64);
            std::ptr::addr_of_mut!((*hdr_ptr).created_at_secs).write(now);
            std::ptr::addr_of_mut!((*hdr_ptr).ttl_secs).write(ttl_secs);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).seq).cast::<u64>())
                .store(0, Ordering::Relaxed);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).data_len).cast::<u64>())
                .store(0, Ordering::Relaxed);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).flags).cast::<u64>())
                .store(0, Ordering::Relaxed);
            AtomicU32::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).owner_pid).cast::<u32>())
                .store(std::process::id(), Ordering::Relaxed);
            AtomicU32::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).writer_pid).cast::<u32>())
                .store(0, Ordering::Relaxed);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).magic).cast::<u64>())
                .store(HEADER_MAGIC, Ordering::Release);
        }

        #[cfg(unix)]
        if let Some(file) = sentinel_lock.as_mut()
            && write_sentinel_state(file, &format!("READY:{}", std::process::id())).is_err()
        {
            return Err(ShmError::Internal(
                "unable to publish shared-memory sentinel state".into(),
            ));
        }

        // Downgrade from exclusive (held across create + header publish) to
        // shared so other processes may open the now-initialized segment.
        #[cfg(unix)]
        if let Some(ref file) = sentinel_lock
            && !downgrade_sentinel_lock(file)
        {
            return Err(ShmError::Internal(
                "failed to downgrade shared-memory sentinel lock".into(),
            ));
        }

        tracing::debug!(id = %id, capacity, ttl_secs, "SharedBuffer created");

        Ok(Self {
            inner: Arc::new(BufferInner {
                shm: Mutex::new(shm),
                capacity,
                #[cfg(unix)]
                is_owner: true,
                #[cfg(unix)]
                sentinel_lock,
                #[cfg(unix)]
                sentinel_path,
            }),
            id,
        })
    }

    /// Open an existing buffer by its ipckit segment name (for cross-process use).
    pub fn open(name: impl AsRef<str>, id: impl Into<String>) -> ShmResult<Self> {
        let name = name.as_ref().to_string();
        let id = id.into();
        // Use the bare name for the sentinel path so a leading `/` cannot
        // escape the fixed sentinel directory (POSIX name normalization).
        #[cfg(unix)]
        let sentinel_name = normalize_segment_name(&name);
        #[cfg(unix)]
        validate_segment_name(sentinel_name)?;
        #[cfg(not(unix))]
        validate_segment_name(&name)?;

        // Acquire the shared sentinel BEFORE mapping/validating so GC cannot
        // unlink the segment between a successful open and lock registration.
        #[cfg(unix)]
        let (sentinel_lock, sentinel_path) = {
            match acquire_sentinel_lock(sentinel_name, libc::LOCK_SH) {
                SentinelAcquire::Held(file, path) => (Some(file), Some(path)),
                // A blocking shared lock never reports Contended; treat any
                // other outcome as a failure to secure the segment.
                SentinelAcquire::Contended | SentinelAcquire::Failed => {
                    return Err(ShmError::Internal(
                        "unable to acquire shared-memory sentinel lock".into(),
                    ));
                }
            }
        };

        let shm = SharedMemory::open(&name).map_err(|e| {
            if ipc_not_found(&e) {
                ShmError::NotFound { name: name.clone() }
            } else {
                ShmError::Internal(format!("SharedMemory::open failed: {e}"))
            }
        })?;

        let total = shm.size();
        if total < HEADER_SIZE {
            return Err(ShmError::InvalidArgument(
                "segment too small to be a SharedBuffer".into(),
            ));
        }

        // SAFETY: `total >= HEADER_SIZE`, alignment checked inside `header_ref`.
        let header = unsafe { header_ref(&shm)? };
        let deadline = Instant::now() + OPEN_MAGIC_TIMEOUT;
        let mut spins = 0u32;
        let mut magic = header.magic.load(Ordering::Acquire);
        while magic == 0 {
            if Instant::now() >= deadline {
                return Err(ShmError::Internal(
                    "timed out waiting for header magic initialization".into(),
                ));
            }
            contention_backoff(&mut spins);
            magic = header.magic.load(Ordering::Acquire);
        }
        if magic != HEADER_MAGIC {
            return Err(ShmError::Internal("invalid magic bytes in header".into()));
        }

        let capacity = usize::try_from(header.capacity)
            .map_err(|_| ShmError::Internal("header capacity overflows usize".into()))?;
        // Payload accessors round the logical length up to a whole 8-byte
        // word, so the mapping must hold the padded payload, not just
        // `HEADER_SIZE + capacity`.
        let padded = capacity
            .checked_add(7)
            .and_then(|n| HEADER_SIZE.checked_add(n & !7));
        if capacity == 0 || padded.is_none_or(|needed| needed > total) {
            return Err(ShmError::Internal(
                "invalid capacity in SharedBuffer header".into(),
            ));
        }

        Ok(Self {
            inner: Arc::new(BufferInner {
                shm: Mutex::new(shm),
                capacity,
                #[cfg(unix)]
                is_owner: false,
                #[cfg(unix)]
                sentinel_lock,
                #[cfg(unix)]
                sentinel_path,
            }),
            id,
        })
    }

    /// Maximum data bytes this buffer can hold.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }

    /// Segment name used for cross-process handoff (ipckit name).
    pub fn name(&self) -> String {
        segment_name(&self.id)
    }

    /// Returns `true` if this buffer's TTL has expired.
    ///
    /// Buffers without a TTL (`ttl_secs == 0`) never expire.
    pub fn is_expired(&self) -> ShmResult<bool> {
        let shm = self.inner.shm.lock();
        // SAFETY: `shm` is valid and `magic` is verified with `Ordering::Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        Ok(is_header_expired(header.created_at_secs, header.ttl_secs))
    }

    /// Write `data` into the buffer (uncompressed).
    ///
    /// Returns the number of bytes written.
    pub fn write(&self, data: &[u8]) -> ShmResult<usize> {
        self.write_with_compression_timeout(data, false, DEFAULT_SEQLOCK_TIMEOUT)
    }

    /// Write `data` into the buffer with an explicit seqlock acquisition timeout.
    pub fn write_with_timeout(&self, data: &[u8], timeout: Duration) -> ShmResult<usize> {
        self.write_with_compression_timeout(data, false, timeout)
    }

    /// Write `data` into the buffer and persist `compressed` in `RegionHeader`.
    pub(crate) fn write_with_compression(&self, data: &[u8], compressed: bool) -> ShmResult<usize> {
        self.write_with_compression_timeout(data, compressed, DEFAULT_SEQLOCK_TIMEOUT)
    }

    /// Write `data` and `compressed` flag under the cross-process seqlock.
    pub(crate) fn write_with_compression_timeout(
        &self,
        data: &[u8],
        compressed: bool,
        timeout: Duration,
    ) -> ShmResult<usize> {
        let len = data.len();
        if len > self.inner.capacity {
            return Err(ShmError::BufferTooSmall {
                required: len,
                available: self.inner.capacity,
            });
        }

        let mut shm = self.inner.shm.lock();
        let shm_size = shm.size();
        if shm_size < HEADER_SIZE.saturating_add(self.inner.capacity) {
            return Err(ShmError::Internal(
                "shared memory region smaller than declared capacity".into(),
            ));
        }
        let base = shm.as_mut_ptr();
        if !base.cast::<RegionHeader>().is_aligned() {
            return Err(ShmError::Mmap(
                "shared memory base pointer is not 64-byte aligned".into(),
            ));
        }
        // SAFETY: `base` is derived from `&mut SharedMemory`, 64-byte aligned,
        // and `shm_size >= HEADER_SIZE + capacity`. Header (0..64) and payload
        // (64..64+capacity) are disjoint regions of the mapping.
        let header: &RegionHeader = unsafe { &*base.cast::<RegionHeader>() };
        if header.magic.load(Ordering::Acquire) != HEADER_MAGIC {
            return Err(ShmError::Internal("invalid magic bytes in header".into()));
        }
        let deadline = deadline_from(timeout);
        let active_word = acquire_write_seq(header, deadline)?;
        let mut guard = SeqWriteGuard {
            header,
            active_word,
            armed: true,
        };

        // Write payload bytes BEFORE updating metadata and publishing even seq.
        // The payload is zero-padded to a whole number of 8-byte words so every
        // access uses the same atomic width (no AtomicU8/AtomicU64 overlap).
        if len > 0 {
            // SAFETY: `HEADER_SIZE == 64` on a page-aligned base => 8-byte aligned,
            // and `HEADER_SIZE + payload_words(len) * 8 <= HEADER_SIZE + capacity + 7`.
            // The mapping is page-rounded, so the extra tail word stays in bounds.
            let payload_ptr = unsafe { base.add(HEADER_SIZE) };
            unsafe { write_payload_atomic(payload_ptr, data) };
        }

        header.data_len.store(len as u64, Ordering::Relaxed);
        let flags = if compressed {
            HEADER_FLAG_COMPRESSED
        } else {
            0
        };
        header.flags.store(flags, Ordering::Relaxed);

        guard.armed = false;
        // AcqRel CAS publishes payload + metadata with the stable generation;
        // a reader's acquire load of the stable word sees the coherent snapshot.
        commit_write(header, active_word)?;

        tracing::trace!(id = %self.id, bytes = len, compressed, "SharedBuffer written");
        Ok(len)
    }

    /// Read the logical data slice (up to `data_len` bytes).
    ///
    /// Returns a `Vec<u8>` copy (safe to hold across lock boundaries).
    pub fn read(&self) -> ShmResult<Vec<u8>> {
        self.read_with_compressed_timeout(DEFAULT_SEQLOCK_TIMEOUT)
            .map(|(data, _)| data)
    }

    /// Read the logical data slice with an explicit seqlock timeout.
    pub fn read_with_timeout(&self, timeout: Duration) -> ShmResult<Vec<u8>> {
        self.read_with_compressed_timeout(timeout)
            .map(|(data, _)| data)
    }

    /// Read the logical data slice together with the persisted `compressed` flag.
    pub(crate) fn read_with_compressed(&self) -> ShmResult<(Vec<u8>, bool)> {
        self.read_with_compressed_timeout(DEFAULT_SEQLOCK_TIMEOUT)
    }

    /// Read the logical data slice and `compressed` flag under the cross-process seqlock.
    pub(crate) fn read_with_compressed_timeout(
        &self,
        timeout: Duration,
    ) -> ShmResult<(Vec<u8>, bool)> {
        // Start the timeout BEFORE waiting for the local mutex: a clone that
        // is blocked on a cross-process writer must not be able to stall this
        // read indefinitely with a zero/short timeout.
        let deadline = deadline_from(timeout);
        let shm = lock_shm_within(&self.inner.shm, deadline)?;
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        let mut out = Vec::new();
        let mut spins = 0u32;

        loop {
            let seq1 = header.seq.load(Ordering::Acquire);
            if lw_is_locked(seq1) {
                // A reader must also be able to abandon a writer that died
                // mid-write; otherwise an active word makes the mapping
                // permanently unreadable for every other process.
                if recover_for_reader(header, seq1) {
                    spins = 0;
                    continue;
                }
                if Instant::now() >= deadline {
                    return Err(ShmError::Internal(
                        "timed out waiting for SharedBuffer writer to complete".into(),
                    ));
                }
                contention_backoff(&mut spins);
                continue;
            }
            // Acquire pairs with the writer's release fence: from here the
            // payload and metadata reads are ordered after the seq observation.
            fence(Ordering::Acquire);
            spins = 0;

            let len_u64 = header.data_len.load(Ordering::Relaxed);
            let comp = header.flags.load(Ordering::Relaxed) & HEADER_FLAG_COMPRESSED != 0;
            let len = usize::try_from(len_u64).unwrap_or(usize::MAX);

            if len > self.inner.capacity || HEADER_SIZE.saturating_add(len) > shm.size() {
                fence(Ordering::Acquire);
                let seq2 = header.seq.load(Ordering::Relaxed);
                if seq2 != seq1 {
                    if Instant::now() >= deadline {
                        return Err(ShmError::Internal(
                            "timed out reading SharedBuffer under writer contention".into(),
                        ));
                    }
                    std::thread::yield_now();
                    continue;
                }
                return Err(ShmError::Internal(
                    "header data_len exceeds shm capacity/size".into(),
                ));
            }

            if len > 0 {
                out.resize(len, 0);
                // SAFETY: `HEADER_SIZE == 64` on a page-aligned base => 8-byte aligned,
                // and `HEADER_SIZE + len <= shm.size()`.
                let payload_ptr = unsafe { shm.as_ptr().add(HEADER_SIZE) };
                unsafe { read_payload_atomic(payload_ptr, &mut out) };
            } else {
                out.clear();
            }

            fence(Ordering::Acquire);
            let seq2 = header.seq.load(Ordering::Relaxed);
            if seq1 == seq2 {
                return Ok((out, comp));
            }

            if Instant::now() >= deadline {
                return Err(ShmError::Internal(
                    "timed out reading SharedBuffer under writer contention".into(),
                ));
            }
            std::hint::spin_loop();
        }
    }

    /// Returns the number of bytes currently stored (from header, seqlock-consistent).
    pub fn data_len(&self) -> ShmResult<usize> {
        let deadline = deadline_from(DEFAULT_SEQLOCK_TIMEOUT);
        let shm = lock_shm_within(&self.inner.shm, deadline)?;
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        let mut spins = 0u32;

        loop {
            let seq1 = header.seq.load(Ordering::Acquire);
            if lw_is_locked(seq1) {
                if recover_for_reader(header, seq1) {
                    spins = 0;
                    continue;
                }
                if Instant::now() >= deadline {
                    return Err(ShmError::Internal(
                        "timed out waiting for SharedBuffer writer in data_len".into(),
                    ));
                }
                contention_backoff(&mut spins);
                continue;
            }
            fence(Ordering::Acquire);
            spins = 0;

            let len_u64 = header.data_len.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            let seq2 = header.seq.load(Ordering::Relaxed);
            if seq1 == seq2 {
                let len = usize::try_from(len_u64)
                    .map_err(|_| ShmError::Internal("header data_len overflows usize".into()))?;
                if len > self.inner.capacity || HEADER_SIZE.saturating_add(len) > shm.size() {
                    return Err(ShmError::Internal(
                        "header data_len exceeds shm capacity/size".into(),
                    ));
                }
                return Ok(len);
            }

            if Instant::now() >= deadline {
                return Err(ShmError::Internal(
                    "timed out reading SharedBuffer data_len under writer contention".into(),
                ));
            }
            std::hint::spin_loop();
        }
    }

    /// Reset `data_len` and `compressed` to 0 under the cross-process seqlock.
    pub fn clear(&self) -> ShmResult<()> {
        let shm = self.inner.shm.lock();
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        let deadline = deadline_from(DEFAULT_SEQLOCK_TIMEOUT);
        let active_word = acquire_write_seq(header, deadline)?;
        let mut guard = SeqWriteGuard {
            header,
            active_word,
            armed: true,
        };

        header.data_len.store(0, Ordering::Relaxed);
        header.flags.store(0, Ordering::Relaxed);

        guard.armed = false;
        commit_write(header, active_word)
    }

    // ── Helpers ──────────────────────────────────────────────────────────────

    /// Validate `HEADER_SIZE` and `HEADER_MAGIC` and return a reference to the header.
    ///
    /// # Safety
    /// Caller must hold `self.inner.shm.lock()` so `shm` remains mapped for the
    /// lifetime of the returned reference.
    unsafe fn validated_header(shm: &SharedMemory) -> ShmResult<&RegionHeader> {
        let header = unsafe { header_ref(shm)? };
        if header.magic.load(Ordering::Acquire) != HEADER_MAGIC {
            return Err(ShmError::Internal("invalid magic bytes in header".into()));
        }
        Ok(header)
    }
}

// ── TTL helpers ─────────────────────────────────────────────────────────────

pub(crate) fn is_header_expired(created_at_secs: u64, ttl_secs: u64) -> bool {
    if ttl_secs == 0 {
        return false;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    now.saturating_sub(created_at_secs) > ttl_secs
}

// ── Serialisable descriptor for cross-process handoff ───────────────────────

/// A JSON-serialisable descriptor that the producer sends to the consumer so
/// the consumer can call [`SharedBuffer::open`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BufferDescriptor {
    /// Human-readable id.
    pub id: String,
    /// ipckit segment name (used by `SharedBuffer::open`).
    pub name: String,
    /// Capacity in bytes.
    pub capacity: usize,
    /// Optional TTL in seconds (0 = no TTL).
    #[serde(default)]
    pub ttl_secs: u64,
}

impl BufferDescriptor {
    /// Build a descriptor from an existing [`SharedBuffer`].
    pub fn from_buffer(buf: &SharedBuffer) -> ShmResult<Self> {
        let shm = buf.inner.shm.lock();
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { SharedBuffer::validated_header(&shm)? };
        Ok(Self {
            id: buf.id.clone(),
            name: buf.name(),
            capacity: buf.capacity(),
            ttl_secs: header.ttl_secs,
        })
    }

    /// Serialise to JSON.
    pub fn to_json(&self) -> ShmResult<String> {
        serde_json::to_string(self).map_err(|e| ShmError::Internal(e.to_string()))
    }

    /// Deserialise from JSON.
    pub fn from_json(s: &str) -> ShmResult<Self> {
        serde_json::from_str(s).map_err(|e| ShmError::Internal(e.to_string()))
    }
}

#[cfg(test)]
#[path = "buffer_tests.rs"]
mod tests;
