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
//!     cache-line-aligned atomic seqlock (`seq` odd = writer active, even = stable)
//!     with payload written before `data_len`/`compressed` and even `seq` commit.
//!
//! # Header layout (64 bytes)
//! ```text
//! Offset  Size  Content
//! 0       8     magic (AtomicU64: 0xDCC0_0000_5348_4D02)
//! 8       8     seq (AtomicU64: even = stable, odd = active writer)
//! 16      8     data_len (AtomicU64: logical data length)
//! 24      8     capacity (u64: max data bytes, excluding header)
//! 32      8     created_at_secs (u64: UNIX timestamp)
//! 40      8     ttl_secs (u64: 0 = no TTL)
//! 48      4     owner_pid (AtomicU32: std::process::id())
//! 52      1     compressed (AtomicU8: 0 = raw, 1 = LZ4)
//! 53      11    _pad (reserved / alignment padding)
//! 64      ..    User data (up to `capacity` bytes)
//! ```
//!
//! # Orphan GC
//! DCC applications can crash at any time, leaving shared memory segments
//! behind.  Call [`gc_orphans`] at startup (and optionally in an idle loop)
//! to scan for and remove stale segments whose TTL/age has expired and whose
//! owner process and sentinel handles are no longer alive.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering, fence};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ipckit::SharedMemory;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{ShmError, ShmResult};

// ── Header stored at byte 0 of the shared region ────────────────────────────

/// Fixed-size cache-line-aligned header written at the start of every shared region.
///
/// Total size: 64 bytes.
#[repr(C, align(64))]
pub(crate) struct RegionHeader {
    /// Magic marker to detect corruption (0xDCC0_0000_5348_4D02).
    /// Written last with `Ordering::Release` in `create_with_ttl`.
    pub magic: AtomicU64,
    /// Cross-process seqlock counter: even = stable, odd = active writer.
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
    /// Creator process ID (`std::process::id()`).
    pub owner_pid: AtomicU32,
    /// Whether the content is LZ4-compressed (0 = raw, 1 = LZ4).
    pub compressed: AtomicU8,
    /// Alignment padding to 64 bytes.
    pub _pad: [u8; 11],
}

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
    assert!(std::mem::offset_of!(RegionHeader, compressed) == 52);
    assert!(std::mem::offset_of!(RegionHeader, _pad) == 53);
};

pub(crate) const HEADER_MAGIC: u64 = 0xDCC0_0000_5348_4D02;
pub(crate) const HEADER_SIZE: usize = std::mem::size_of::<RegionHeader>();
pub(crate) const DEFAULT_SEQLOCK_TIMEOUT: Duration = Duration::from_secs(2);
const OPEN_MAGIC_TIMEOUT: Duration = Duration::from_millis(100);

/// Prefix used for all ipckit segment names created by dcc-mcp-shm.
const SEGMENT_PREFIX: &str = "ds_";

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
unsafe fn header_ref(shm: &SharedMemory) -> ShmResult<&RegionHeader> {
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

/// Write payload bytes into SHM using atomic operations so every SHM byte
/// access is atomic (zero Rust data-race UB).
///
/// # Safety
/// `payload_ptr` must be 8-byte aligned and point to at least `data.len()`
/// writable bytes inside the shared memory mapping.
unsafe fn write_payload_atomic(payload_ptr: *mut u8, data: &[u8]) {
    let words = data.len() / 8;
    let tail = data.len() % 8;
    let word_base = payload_ptr.cast::<u64>();
    for i in 0..words {
        let off = i * 8;
        let word = u64::from_ne_bytes(data[off..off + 8].try_into().unwrap());
        // SAFETY: `payload_ptr` is 8-byte aligned (`HEADER_SIZE == 64` on a page-aligned base)
        // and `off + 8 <= data.len() <= capacity`.
        unsafe {
            AtomicU64::from_ptr(word_base.add(i)).store(word, Ordering::Relaxed);
        }
    }
    let tail_base = words * 8;
    for j in 0..tail {
        let off = tail_base + j;
        // SAFETY: `off < data.len() <= capacity`.
        unsafe {
            AtomicU8::from_ptr(payload_ptr.add(off)).store(data[off], Ordering::Relaxed);
        }
    }
}

/// Read `out.len()` payload bytes from SHM using atomic operations.
///
/// # Safety
/// `payload_ptr` must be 8-byte aligned and point to at least `out.len()`
/// readable bytes inside the shared memory mapping.
unsafe fn read_payload_atomic(payload_ptr: *const u8, out: &mut [u8]) {
    let words = out.len() / 8;
    let tail = out.len() % 8;
    let word_base = payload_ptr.cast::<u64>().cast_mut();
    for i in 0..words {
        // SAFETY: `payload_ptr` is 8-byte aligned and `i * 8 + 8 <= out.len() <= capacity`.
        let word = unsafe { AtomicU64::from_ptr(word_base.add(i)).load(Ordering::Relaxed) };
        let off = i * 8;
        out[off..off + 8].copy_from_slice(&word.to_ne_bytes());
    }
    let tail_base = words * 8;
    let byte_base = payload_ptr.cast_mut();
    for j in 0..tail {
        let off = tail_base + j;
        // SAFETY: `off < out.len() <= capacity`.
        out[off] = unsafe { AtomicU8::from_ptr(byte_base.add(off)).load(Ordering::Relaxed) };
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

/// Acquire the cross-process writer slot by transitioning an even `seq` to `seq + 1`.
fn acquire_write_seq(seq: &AtomicU64, deadline: Instant) -> ShmResult<u64> {
    let mut spins = 0u32;
    loop {
        let s = seq.load(Ordering::Acquire);
        if s & 1 == 0 {
            if seq
                .compare_exchange_weak(s, s.wrapping_add(1), Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                return Ok(s);
            }
            std::hint::spin_loop();
            continue;
        }
        if Instant::now() >= deadline {
            return Err(ShmError::Internal(
                "timed out waiting for SharedBuffer writer lock (stalled or crashed writer)".into(),
            ));
        }
        contention_backoff(&mut spins);
    }
}

/// RAII guard that recovers the seqlock header if a writer panics mid-write.
struct SeqWriteGuard<'a> {
    header: &'a RegionHeader,
    base_seq: u64,
    armed: bool,
}

impl Drop for SeqWriteGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.header.data_len.store(0, Ordering::Relaxed);
            self.header.compressed.store(0, Ordering::Relaxed);
            self.header
                .seq
                .store(self.base_seq.wrapping_add(2), Ordering::Release);
        }
    }
}

// ── Unix sentinel file lock helpers ─────────────────────────────────────────

#[cfg(unix)]
fn sentinel_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("dcc-mcp-shm")
}

#[cfg(unix)]
fn sentinel_lock_path(seg_name: &str) -> std::path::PathBuf {
    sentinel_dir().join(format!("{seg_name}.lock"))
}

#[cfg(unix)]
fn acquire_sentinel_lock(seg_name: &str) -> (Option<std::fs::File>, Option<std::path::PathBuf>) {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;

    let dir = sentinel_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return (None, None);
    }
    let path = sentinel_lock_path(seg_name);

    for _ in 0..4 {
        let file = match std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) => return (None, None),
        };

        let mut rc;
        loop {
            // SAFETY: `file` holds a valid open fd.
            rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) };
            if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
        }
        if rc != 0 {
            return (None, None);
        }

        // Verify the file we locked was not unlinked by a racing GC pass before
        // `flock` completed.
        if let (Ok(fd_meta), Ok(path_meta)) = (file.metadata(), std::fs::metadata(&path))
            && fd_meta.dev() == path_meta.dev()
            && fd_meta.ino() == path_meta.ino()
        {
            return (Some(file), Some(path));
        }
    }

    (None, None)
}

// ── BufferHandle — the Arc-backed inner state ────────────────────────────────

struct BufferInner {
    /// The ipckit shared memory region (declared before `sentinel_lock` so
    /// `SharedMemory::drop` unmaps/unlinks before releasing the sentinel lock).
    shm: Mutex<SharedMemory>,
    /// Capacity in bytes (does NOT include the header).
    capacity: usize,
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
            // Only remove the sentinel file if we can upgrade to an exclusive
            // lock (meaning no other process or handle still holds LOCK_SH).
            // SAFETY: `file` is an open file descriptor owned by this struct.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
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
        let total = HEADER_SIZE
            .checked_add(capacity)
            .ok_or_else(|| ShmError::InvalidArgument("capacity overflows address space".into()))?;

        let seg_name = segment_name(&id);

        let mut shm = SharedMemory::create(&seg_name, total).map_err(|e| {
            let msg = e.to_string();
            if msg.contains("already exists") || msg.contains("AlreadyExists") {
                ShmError::AlreadyExists { name: id.clone() }
            } else {
                ShmError::Internal(format!("SharedMemory::create failed: {msg}"))
            }
        })?;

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
            std::ptr::addr_of_mut!((*hdr_ptr)._pad).write([0u8; 11]);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).seq).cast::<u64>())
                .store(0, Ordering::Relaxed);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).data_len).cast::<u64>())
                .store(0, Ordering::Relaxed);
            AtomicU32::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).owner_pid).cast::<u32>())
                .store(std::process::id(), Ordering::Relaxed);
            AtomicU8::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).compressed).cast::<u8>())
                .store(0, Ordering::Relaxed);
            AtomicU64::from_ptr(std::ptr::addr_of_mut!((*hdr_ptr).magic).cast::<u64>())
                .store(HEADER_MAGIC, Ordering::Release);
        }

        #[cfg(unix)]
        let (sentinel_lock, sentinel_path) = acquire_sentinel_lock(&seg_name);

        tracing::debug!(id = %id, capacity, ttl_secs, "SharedBuffer created");

        Ok(Self {
            inner: Arc::new(BufferInner {
                shm: Mutex::new(shm),
                capacity,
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

        let shm = SharedMemory::open(&name).map_err(|e| {
            let msg = e.to_string();
            if msg.contains("not found") || msg.contains("NotFound") {
                ShmError::NotFound { name: name.clone() }
            } else {
                ShmError::Internal(format!("SharedMemory::open failed: {msg}"))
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
        if capacity == 0 || HEADER_SIZE.saturating_add(capacity) > total {
            return Err(ShmError::Internal(
                "invalid capacity in SharedBuffer header".into(),
            ));
        }

        #[cfg(unix)]
        let (sentinel_lock, sentinel_path) = acquire_sentinel_lock(&name);

        Ok(Self {
            inner: Arc::new(BufferInner {
                shm: Mutex::new(shm),
                capacity,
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
        let deadline = Instant::now() + timeout;
        let acquired_seq = acquire_write_seq(&header.seq, deadline)?;
        let mut guard = SeqWriteGuard {
            header,
            base_seq: acquired_seq,
            armed: true,
        };

        // Write payload bytes BEFORE updating data_len/compressed and publishing even seq.
        if len > 0 {
            // SAFETY: `HEADER_SIZE == 64` on a page-aligned base => 8-byte aligned,
            // and `HEADER_SIZE + len <= HEADER_SIZE + capacity <= shm_size`.
            let payload_ptr = unsafe { base.add(HEADER_SIZE) };
            unsafe { write_payload_atomic(payload_ptr, data) };
        }

        header.data_len.store(len as u64, Ordering::Relaxed);
        header
            .compressed
            .store(u8::from(compressed), Ordering::Relaxed);

        guard.armed = false;
        header
            .seq
            .store(acquired_seq.wrapping_add(2), Ordering::Release);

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
        let shm = self.inner.shm.lock();
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        let mut spins = 0u32;

        loop {
            let seq1 = header.seq.load(Ordering::Acquire);
            if seq1 & 1 != 0 {
                if Instant::now() >= deadline {
                    return Err(ShmError::Internal(
                        "timed out waiting for SharedBuffer writer to complete".into(),
                    ));
                }
                contention_backoff(&mut spins);
                continue;
            }
            spins = 0;

            let len_u64 = header.data_len.load(Ordering::Relaxed);
            let comp = header.compressed.load(Ordering::Relaxed) != 0;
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
        let shm = self.inner.shm.lock();
        // SAFETY: `shm` is locked and `magic` is checked with `Acquire`.
        let header = unsafe { Self::validated_header(&shm)? };
        let deadline = Instant::now() + DEFAULT_SEQLOCK_TIMEOUT;
        let mut spins = 0u32;

        loop {
            let seq1 = header.seq.load(Ordering::Acquire);
            if seq1 & 1 != 0 {
                if Instant::now() >= deadline {
                    return Err(ShmError::Internal(
                        "timed out waiting for SharedBuffer writer in data_len".into(),
                    ));
                }
                contention_backoff(&mut spins);
                continue;
            }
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
        let deadline = Instant::now() + DEFAULT_SEQLOCK_TIMEOUT;
        let acquired_seq = acquire_write_seq(&header.seq, deadline)?;
        let mut guard = SeqWriteGuard {
            header,
            base_seq: acquired_seq,
            armed: true,
        };

        header.data_len.store(0, Ordering::Relaxed);
        header.compressed.store(0, Ordering::Relaxed);

        guard.armed = false;
        header
            .seq
            .store(acquired_seq.wrapping_add(2), Ordering::Release);
        Ok(())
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

// ── TTL & liveness helpers ──────────────────────────────────────────────────

fn is_header_expired(created_at_secs: u64, ttl_secs: u64) -> bool {
    if ttl_secs == 0 {
        return false;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    now.saturating_sub(created_at_secs) > ttl_secs
}

#[cfg(unix)]
fn is_pid_alive_unix(pid: u32) -> bool {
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
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(rparen) = stat.rfind(')')
            && let Some(state) = stat[rparen + 1..].trim_start().chars().next()
            && matches!(state, 'Z' | 'X')
        {
            return false;
        }
    }
    true
}

#[cfg(unix)]
enum SentinelProbe {
    /// No sentinel lock file exists on disk.
    Missing,
    /// Sentinel exists and is held by at least one live handle (`EWOULDBLOCK`).
    InUse,
    /// Exclusive lock acquired; caller holds the lock file until dropped.
    Acquired(std::fs::File, std::path::PathBuf),
}

#[cfg(unix)]
fn probe_sentinel_lock(seg_name: &str) -> SentinelProbe {
    use std::os::unix::io::AsRawFd;

    let path = sentinel_lock_path(seg_name);
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return SentinelProbe::Missing,
        Err(_) => return SentinelProbe::InUse,
    };

    // SAFETY: `file` holds a valid open file descriptor.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        SentinelProbe::Acquired(file, path)
    } else {
        SentinelProbe::InUse
    }
}

// ── Orphan GC ───────────────────────────────────────────────────────────────

/// Scan the OS shared-memory namespace for `ds_*` segments whose TTL/age
/// has expired and whose owner/handles are no longer alive, and remove them.
///
/// Returns the number of segments removed.
///
/// # Platform note
/// On **Linux**, scans `/dev/shm` and the sentinel lock directory;
/// on **macOS**, scans the sentinel lock directory (`$TMPDIR/dcc-mcp-shm/`)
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn try_gc_segment(fname: &str, max_age: Duration) -> bool {
    use std::ffi::CString;

    let probe = probe_sentinel_lock(fname);
    if matches!(probe, SentinelProbe::InUse) {
        return false;
    }

    let shm = match SharedMemory::open(fname) {
        Ok(s) => s,
        Err(_) => {
            if let SentinelProbe::Acquired(file, path) = probe {
                let _ = std::fs::remove_file(path);
                drop(file);
            }
            return false;
        }
    };

    // SAFETY: `header_ref` validates `shm.size() >= HEADER_SIZE` and alignment.
    let header = match unsafe { header_ref(&shm) } {
        Ok(h) => h,
        Err(_) => return false,
    };
    if header.magic.load(Ordering::Acquire) != HEADER_MAGIC {
        return false;
    }

    let owner_pid = header.owner_pid.load(Ordering::Acquire);
    if is_pid_alive_unix(owner_pid) {
        return false;
    }

    let created_at_secs = header.created_at_secs;
    let ttl_secs = header.ttl_secs;
    let expired_by_ttl = is_header_expired(created_at_secs, ttl_secs);

    let now = SystemTime::now();
    let age = now
        .duration_since(UNIX_EPOCH + Duration::from_secs(created_at_secs))
        .unwrap_or_default();
    let expired_by_age = ttl_secs == 0 && age >= max_age;

    if !expired_by_ttl && !expired_by_age {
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
        if let SentinelProbe::Acquired(file, path) = probe {
            let _ = std::fs::remove_file(path);
            drop(file);
        }
        true
    } else {
        false
    }
}

#[cfg(target_os = "linux")]
fn gc_orphans_scan(shm_dir: &str, max_age: Duration) -> usize {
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
