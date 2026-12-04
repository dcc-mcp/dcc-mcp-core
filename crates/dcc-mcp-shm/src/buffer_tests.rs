//! Unit tests for the `SharedBuffer` type and orphan GC.

use super::*;
use crate::gc::gc_orphans;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::gc::segment_age;
#[cfg(unix)]
use crate::sentinel::{sentinel_dir, sentinel_lock_path};

mod test_create {
    use super::*;

    #[test]
    fn test_create_and_capacity() {
        let buf = SharedBuffer::create(1024).unwrap();
        assert_eq!(buf.capacity(), 1024);
    }

    #[test]
    fn test_create_zero_capacity_fails() {
        let result = SharedBuffer::create(0);
        assert!(matches!(result, Err(ShmError::InvalidArgument(_))));
    }

    #[test]
    fn test_initial_data_len_is_zero() {
        let buf = SharedBuffer::create(512).unwrap();
        assert_eq!(buf.data_len().unwrap(), 0);
    }

    #[test]
    fn test_read_empty_returns_empty_vec() {
        let buf = SharedBuffer::create(256).unwrap();
        let data = buf.read().unwrap();
        assert!(data.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn test_create_succeeds_with_cross_process_access() {
        // Permission widening must never make buffer creation fail. Some
        // platforms (e.g. macOS) reject fchmod on a shared-memory descriptor;
        // there creation must still succeed and remain usable by its owner.
        let id = short_id();
        let buf = SharedBuffer::create_with_id(&id, 256).unwrap();
        buf.write(b"cross-process").unwrap();

        // A second handle opened by descriptor can read the same payload,
        // which is the contract cross-user / cross-process sharing relies on.
        let desc = BufferDescriptor::from_buffer(&buf).unwrap();
        let reopened = SharedBuffer::open(&desc.name, &desc.id).unwrap();
        assert_eq!(reopened.read().unwrap(), b"cross-process");

        // On Linux, where fchmod on shm is honoured, confirm the segment was
        // actually widened to 0666 so the cross-user case stays fixed.
        #[cfg(target_os = "linux")]
        {
            use std::ffi::CString;

            let c_name = CString::new(format!("/{}", buf.name())).unwrap();
            let fd = unsafe { libc::shm_open(c_name.as_ptr(), libc::O_RDWR, 0) };
            assert!(fd >= 0, "created segment must be openable by name");
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::fstat(fd, &mut stat) }, 0);
            unsafe { libc::close(fd) };
            assert_eq!(stat.st_mode & 0o777, 0o666);
        }
    }
}

mod test_write_read {
    use super::*;

    #[test]
    fn test_write_and_read_roundtrip() {
        let buf = SharedBuffer::create(4096).unwrap();
        let payload = b"Hello, DCC MCP shared memory!";
        buf.write(payload).unwrap();
        let out = buf.read().unwrap();
        assert_eq!(out, payload);
    }

    #[test]
    fn test_write_updates_data_len() {
        let buf = SharedBuffer::create(1024).unwrap();
        buf.write(b"abc").unwrap();
        assert_eq!(buf.data_len().unwrap(), 3);
    }

    #[test]
    fn test_write_too_large_returns_error() {
        let buf = SharedBuffer::create(4).unwrap();
        let result = buf.write(b"12345");
        assert!(matches!(result, Err(ShmError::BufferTooSmall { .. })));
    }

    #[test]
    fn test_overwrite_replaces_data() {
        let buf = SharedBuffer::create(1024).unwrap();
        buf.write(b"first").unwrap();
        buf.write(b"second").unwrap();
        let out = buf.read().unwrap();
        assert_eq!(out, b"second");
    }

    #[test]
    fn test_clear_resets_data_len() {
        let buf = SharedBuffer::create(256).unwrap();
        buf.write(b"data").unwrap();
        buf.clear().unwrap();
        assert_eq!(buf.data_len().unwrap(), 0);
        let out = buf.read().unwrap();
        assert!(out.is_empty());
    }
}

mod test_descriptor {
    use super::*;

    #[test]
    fn test_descriptor_roundtrip_json() {
        let buf = SharedBuffer::create(2048).unwrap();
        let desc = BufferDescriptor::from_buffer(&buf).unwrap();
        let json = desc.to_json().unwrap();
        let desc2 = BufferDescriptor::from_json(&json).unwrap();
        assert_eq!(desc2.capacity, 2048);
        assert_eq!(desc2.id, buf.id);
    }

    #[test]
    fn test_open_via_descriptor() {
        let buf = SharedBuffer::create(1024).unwrap();
        buf.write(b"cross-process").unwrap();
        let desc = BufferDescriptor::from_buffer(&buf).unwrap();
        let buf2 = SharedBuffer::open(&desc.name, &desc.id).unwrap();
        let out = buf2.read().unwrap();
        assert_eq!(out, b"cross-process");
    }
}

mod test_clone {
    use super::*;

    #[test]
    fn test_clone_shares_same_region() {
        let buf = SharedBuffer::create(512).unwrap();
        buf.write(b"shared").unwrap();
        let buf2 = buf.clone();
        let out = buf2.read().unwrap();
        assert_eq!(out, b"shared");
    }

    #[test]
    fn test_write_via_clone_visible_in_original() {
        let buf = SharedBuffer::create(512).unwrap();
        let buf2 = buf.clone();
        buf2.write(b"written by clone").unwrap();
        let out = buf.read().unwrap();
        assert_eq!(out, b"written by clone");
    }
}

mod test_ttl {
    use super::*;

    #[test]
    fn test_no_ttl_never_expired() {
        let buf = SharedBuffer::create(256).unwrap();
        assert!(!buf.is_expired().unwrap());
    }

    #[test]
    fn test_long_ttl_not_expired() {
        let buf = SharedBuffer::create_with_ttl("ttl-long", 256, Some(Duration::from_secs(3600)))
            .unwrap();
        assert!(!buf.is_expired().unwrap());
    }

    #[test]
    fn test_descriptor_contains_ttl() {
        let buf =
            SharedBuffer::create_with_ttl("ttl-desc", 256, Some(Duration::from_secs(30))).unwrap();
        let desc = BufferDescriptor::from_buffer(&buf).unwrap();
        assert_eq!(desc.ttl_secs, 30);
    }

    #[test]
    fn test_descriptor_zero_ttl_when_none() {
        let buf = SharedBuffer::create(256).unwrap();
        let desc = BufferDescriptor::from_buffer(&buf).unwrap();
        assert_eq!(desc.ttl_secs, 0);
    }
}

mod test_gc {
    use super::*;

    #[test]
    fn test_gc_orphans_returns_usize() {
        // Just ensure the function compiles and returns without panic.
        let _ = gc_orphans(Duration::from_secs(60));
    }

    #[cfg(unix)]
    struct RawSegmentGuard {
        name: String,
        sentinel: std::path::PathBuf,
    }
    #[cfg(unix)]
    impl Drop for RawSegmentGuard {
        fn drop(&mut self) {
            use std::ffi::CString;
            let _ = std::fs::remove_file(&self.sentinel);
            let unlink_name = format!("/{}", self.name.trim_start_matches('/'));
            if let Ok(name) = CString::new(unlink_name) {
                let _ = unsafe { libc::shm_unlink(name.as_ptr()) };
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_gc_reclaims_abandoned_initialization() {
        // Simulate a creator that died right after SharedMemory::create but
        // before publishing magic, with an INIT marker naming a dead PID.
        let name = segment_name(&short_id());
        let sentinel = sentinel_lock_path(&name);
        std::fs::create_dir_all(sentinel_dir()).unwrap();
        std::fs::write(&sentinel, format!("INIT:{}", u32::MAX)).unwrap();
        let shm = SharedMemory::create(&name, HEADER_SIZE + 128).unwrap();
        let guard = RawSegmentGuard {
            name: name.clone(),
            sentinel: sentinel.clone(),
        };
        assert_eq!(
            unsafe { header_ref(&shm) }
                .unwrap()
                .magic
                .load(Ordering::Acquire),
            0
        );
        // Leak the owner handle: a real crash never runs ipckit's Drop (which
        // would unlink the name), leaving the mapping for GC to reclaim.
        std::mem::forget(shm);

        gc_orphans(Duration::ZERO);
        assert!(
            SharedMemory::open(&name).is_err(),
            "abandoned init must be reclaimed"
        );
        drop(guard);
    }

    #[cfg(unix)]
    #[test]
    fn test_cross_user_sentinel_directory_mode() {
        use crate::sentinel::{ensure_sentinel_dir, sentinel_dir_mode_ok};
        use std::os::unix::fs::PermissionsExt;

        // A directory already set to 1777 by another user must be accepted
        // without attempting an EPERM-producing chmod.
        assert!(sentinel_dir_mode_ok(0o1777));
        assert!(sentinel_dir_mode_ok(0o3777));
        assert!(!sentinel_dir_mode_ok(0o777)); // missing sticky bit
        assert!(!sentinel_dir_mode_ok(0o755));

        assert!(ensure_sentinel_dir());
        let meta = std::fs::metadata(sentinel_dir()).unwrap();
        assert!(sentinel_dir_mode_ok(meta.permissions().mode() & 0o7777));
    }

    #[test]
    fn test_gc_orphans_public_paths_compile() {
        // Both the historical module path and the crate-root re-export must
        // remain available on every platform, including Windows.
        let via_module: fn(Duration) -> usize = super::gc_orphans;
        let via_root: fn(Duration) -> usize = crate::gc_orphans;
        let _ = (via_module, via_root);
    }

    #[cfg(unix)]
    #[test]
    fn test_sentinel_never_follows_symlink() {
        use std::os::unix::fs::symlink;

        std::fs::create_dir_all(sentinel_dir()).unwrap();
        let name = segment_name(&short_id());
        let sentinel = sentinel_lock_path(&name);
        let target = std::env::temp_dir().join(format!("dcc-mcp-shm-target-{}", short_id()));
        std::fs::write(&target, b"original").unwrap();
        let _ = std::fs::remove_file(&sentinel);
        symlink(&target, &sentinel).unwrap();

        // Opening for lock must refuse to follow the symlink.
        if let crate::sentinel::SentinelAcquire::Held(_, _) =
            crate::sentinel::acquire_sentinel_lock(&name, libc::LOCK_EX | libc::LOCK_NB)
        {
            panic!("a symlinked sentinel must never be locked")
        }
        // The symlink target must not have been chmod'ed or overwritten.
        let meta = std::fs::metadata(&target).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(meta.permissions().mode() & 0o777, 0o666);
        assert_eq!(std::fs::read(&target).unwrap(), b"original");

        let _ = std::fs::remove_file(&sentinel);
        let _ = std::fs::remove_file(&target);
    }

    #[cfg(unix)]
    #[test]
    fn test_gc_preserves_unmarked_zero_magic_mapping() {
        // A zero-filled ds_* mapping with no INIT marker is unrelated to us;
        // GC must not unlink it even with max_age == ZERO.
        let name = segment_name(&short_id());
        let sentinel = sentinel_lock_path(&name);
        std::fs::create_dir_all(sentinel_dir()).unwrap();
        std::fs::write(&sentinel, b"").unwrap();
        let shm = SharedMemory::create(&name, HEADER_SIZE + 128).unwrap();
        let guard = RawSegmentGuard {
            name: name.clone(),
            sentinel: sentinel.clone(),
        };
        std::mem::forget(shm); // simulate a crashed creator (no Drop/unlink)

        gc_orphans(Duration::ZERO);
        assert!(
            SharedMemory::open(&name).is_ok(),
            "foreign mapping must survive GC"
        );
        drop(guard);
    }
}

mod test_seqlock {
    use super::*;

    #[test]
    fn test_header_layout_and_owner_pid() {
        assert_eq!(std::mem::size_of::<RegionHeader>(), 64);
        assert_eq!(std::mem::align_of::<RegionHeader>(), 64);
        assert_eq!(HEADER_SIZE, 64);

        let buf = SharedBuffer::create(256).unwrap();
        let shm = buf.inner.shm.lock();
        let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
        assert_eq!(header.owner_pid.load(Ordering::Acquire), std::process::id());
        assert_eq!(header.writer_pid.load(Ordering::Acquire), 0);
        assert_eq!(header.seq.load(Ordering::Acquire), 0);
        assert_eq!(
            header.flags.load(Ordering::Acquire) & HEADER_FLAG_COMPRESSED,
            0
        );
    }

    #[test]
    fn test_seq_increments_by_two_on_write_and_clear() {
        let buf = SharedBuffer::create(256).unwrap();
        buf.write_with_compression(b"abc", true).unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            assert_eq!(lw_gen(header.seq.load(Ordering::Acquire)), 1);
            assert_eq!(
                header.flags.load(Ordering::Acquire) & HEADER_FLAG_COMPRESSED,
                HEADER_FLAG_COMPRESSED
            );
            assert_eq!(header.data_len.load(Ordering::Acquire), 3);
        }
        let (data, compressed) = buf.read_with_compressed().unwrap();
        assert_eq!(data, b"abc");
        assert!(compressed);

        buf.clear().unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            assert_eq!(lw_gen(header.seq.load(Ordering::Acquire)), 2);
            assert_eq!(
                header.flags.load(Ordering::Acquire) & HEADER_FLAG_COMPRESSED,
                0
            );
            assert_eq!(header.data_len.load(Ordering::Acquire), 0);
        }
        let (data_after, comp_after) = buf.read_with_compressed().unwrap();
        assert!(data_after.is_empty());
        assert!(!comp_after);
    }

    #[test]
    fn test_seq_write_guard_recovers_on_panic() {
        let buf = SharedBuffer::create(256).unwrap();
        buf.write_with_compression(b"initial", true).unwrap();

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            let word = acquire_write_seq(header, deadline_from(Duration::from_secs(1))).unwrap();
            let _guard = SeqWriteGuard {
                header,
                active_word: word,
                armed: true,
            };
            panic!("simulated mid-write panic");
        }));
        assert!(res.is_err());

        // Guard must have restored even seq and reset data_len/compressed to 0.
        let (data, compressed) = buf.read_with_compressed().unwrap();
        assert!(data.is_empty());
        assert!(!compressed);
        buf.write(b"recovered").unwrap();
        assert_eq!(buf.read().unwrap(), b"recovered");
    }

    #[test]
    fn test_stalled_odd_seq_times_out_cleanly() {
        let buf = SharedBuffer::create(128).unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            // An active word with no recorded owner (pid 0): recovery cannot
            // claim it, so both read and write must time out.
            header.seq.store(lw_active(0, 0), Ordering::Release);
        }

        let t0 = Instant::now();
        let read_err = buf
            .read_with_timeout(Duration::from_millis(40))
            .unwrap_err();
        let write_err = buf
            .write_with_timeout(b"blocked", Duration::from_millis(40))
            .unwrap_err();
        let elapsed = t0.elapsed();

        assert!(read_err.to_string().contains("timed out"));
        assert!(write_err.to_string().contains("timed out"));
        assert!(
            elapsed < Duration::from_millis(500),
            "timeout took too long: {elapsed:?}"
        );
    }

    #[test]
    fn test_corrupt_data_len_rejected_cleanly() {
        let buf = SharedBuffer::create(64).unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            header.data_len.store(999_999, Ordering::Release);
        }
        let err = buf.read().unwrap_err();
        assert!(err.to_string().contains("exceeds"));
    }

    #[test]
    fn test_unaligned_and_tail_byte_roundtrips() {
        let buf = SharedBuffer::create(128).unwrap();
        for len in [0usize, 1, 3, 7, 8, 9, 15, 16, 17, 63, 64, 65, 128] {
            let payload: Vec<u8> = (0..len).map(|i| ((i * 37 + 11) % 251) as u8).collect();
            buf.write(&payload).unwrap();
            assert_eq!(buf.data_len().unwrap(), len);
            assert_eq!(buf.read().unwrap(), payload);
        }
    }

    #[test]
    fn test_pid_liveness_detects_dead_and_live_pids() {
        // The current process must be reported alive on every platform.
        assert!(is_pid_alive(std::process::id()));
        // A PID that no process can hold must be reported dead on platforms
        // with a real liveness probe; unknown platforms stay conservative.
        #[cfg(any(unix, windows))]
        assert!(!is_pid_alive(u32::MAX));
    }

    #[cfg(windows)]
    #[test]
    fn test_pid_liveness_detects_exited_child() {
        // Spawn a process that exits immediately, then reap it. Even if the OS
        // still holds an object reference, WaitForSingleObject must report it
        // as exited (WAIT_OBJECT_0) so recovery is not blocked by a "keeper".
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .expect("spawn cmd");
        let pid = child.id();
        let status = child.wait().expect("wait for child");
        assert!(status.success());
        assert!(
            !is_pid_alive(pid),
            "exited child PID {pid} must be reported dead"
        );
    }

    #[test]
    fn test_dead_writer_pid_recovers_odd_seq() {
        let buf = SharedBuffer::create(128).unwrap();
        buf.write(b"before").unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            // Simulate a writer that died holding the slot: active word at
            // generation 1 with a PID that cannot be alive.
            header.seq.store(lw_active(1, u32::MAX), Ordering::Release);
        }
        // A new write must recover the slot and publish a stable word with a
        // strictly greater generation (no rollback).
        buf.write(b"after").unwrap();
        assert_eq!(buf.read().unwrap(), b"after");
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            let word = header.seq.load(Ordering::Acquire);
            assert!(!lw_is_locked(word));
            assert!(lw_gen(word) > 1, "recovery must not rewind gen: {word}");
        }
    }

    #[test]
    fn test_reader_recovers_dead_writer_without_write() {
        // A crashed writer must not make the segment permanently unreadable:
        // read and data_len both abandon the dead writer's active word.
        let buf = SharedBuffer::create(128).unwrap();
        buf.write(b"before").unwrap();
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            header.seq.store(lw_active(1, u32::MAX), Ordering::Release);
        }
        let data = buf.read().unwrap();
        assert!(data.is_empty(), "abandoned write must expose empty payload");
        assert_eq!(buf.data_len().unwrap(), 0);
        {
            let shm = buf.inner.shm.lock();
            let header = unsafe { SharedBuffer::validated_header(&shm).unwrap() };
            let word = header.seq.load(Ordering::Acquire);
            assert!(!lw_is_locked(word));
            assert!(lw_gen(word) > 1);
        }
        buf.write(b"after").unwrap();
        assert_eq!(buf.read().unwrap(), b"after");
    }

    #[cfg(unix)]
    #[test]
    fn test_open_rejects_traversal_name() {
        // Public open must never let a name escape the fixed sentinel directory.
        let err = SharedBuffer::open("/../../escape", "escape").unwrap_err();
        assert!(matches!(err, ShmError::InvalidArgument(_)));
    }

    #[test]
    fn test_unrepresentable_timeout_does_not_panic() {
        let buf = SharedBuffer::create(64).unwrap();
        // Duration::MAX would overflow Instant::now() + timeout; the operation
        // must either succeed or fail cleanly without panicking.
        let _ = buf.read_with_timeout(Duration::MAX);
        let _ = buf.write_with_timeout(b"x", Duration::MAX);
        assert_eq!(buf.read().unwrap(), b"x");
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_open_process_access_denied_is_not_dead() {
        // ERROR_ACCESS_DENIED proves the PID exists; treating it as dead would
        // let a second writer take over while the first still holds the lock.
        const ERROR_INVALID_PARAMETER: u32 = 87;
        const ERROR_ACCESS_DENIED: u32 = 5;
        assert!(!open_process_failure_means_dead(ERROR_ACCESS_DENIED));
        assert!(open_process_failure_means_dead(ERROR_INVALID_PARAMETER));
        // Any other failure is likewise not proof of death.
        assert!(!open_process_failure_means_dead(1));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn test_malformed_created_at_does_not_panic_gc() {
        // A creation timestamp that cannot be converted to SystemTime must be
        // skipped, not panic the whole GC scan.
        assert_eq!(segment_age(u64::MAX), None);
        // gc_orphans itself must return cleanly even with such segments present.
        let _ = gc_orphans(Duration::ZERO);
    }
}
