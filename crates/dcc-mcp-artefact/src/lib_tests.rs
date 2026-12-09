//! Unit tests for the artefact module.

use super::*;

use tempfile::tempdir;

#[test]
fn fileref_round_trips_through_json() {
    let fr = FileRef {
        uri: "artefact://sha256/abc".to_string(),
        mime: Some("image/png".to_string()),
        size_bytes: Some(1024),
        display_name: Some("preview.png".to_string()),
        digest: Some("sha256:abc".to_string()),
        producer_job_id: Some(Uuid::nil()),
        tool_call_id: Some("req-1".to_string()),
        session_id: Some("session-1".to_string()),
        correlation_id: Some("corr-1".to_string()),
        created_at: Utc::now(),
        expires_at: Some(Utc::now() + Duration::seconds(60)),
        metadata: serde_json::json!({"width": 256}),
    };
    let text = serde_json::to_string(&fr).unwrap();
    let round: FileRef = serde_json::from_str(&text).unwrap();
    assert_eq!(round, fr);
}

#[test]
fn sha256_hash_is_stable_for_same_bytes() {
    let a = hash_bytes_sha256(b"hello world");
    let b = hash_bytes_sha256(b"hello world");
    assert_eq!(a, b);
    // Known SHA-256 of "hello world".
    assert_eq!(
        a,
        "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
    );
}

#[test]
fn in_memory_store_put_get_head() {
    let store = InMemoryArtefactStore::new();
    let fr = store.put(ArtefactBody::Inline(b"hello".to_vec())).unwrap();
    assert!(fr.uri.starts_with("artefact://sha256/"));
    assert_eq!(fr.size_bytes, Some(5));
    assert!(fr.digest.as_deref().unwrap().starts_with("sha256:"));

    let body = store.get(&fr.uri).unwrap().unwrap();
    assert_eq!(body.into_bytes().unwrap(), b"hello");

    let head = store.head(&fr.uri).unwrap().unwrap();
    assert_eq!(head.uri, fr.uri);
}

#[test]
fn in_memory_store_dedups_same_bytes() {
    let store = InMemoryArtefactStore::new();
    let a = store.put(ArtefactBody::Inline(b"dup".to_vec())).unwrap();
    let b = store.put(ArtefactBody::Inline(b"dup".to_vec())).unwrap();
    assert_eq!(a.uri, b.uri);
    assert_eq!(a.digest, b.digest);
}

#[test]
fn in_memory_store_unknown_uri_returns_none() {
    let store = InMemoryArtefactStore::new();
    assert!(store.get("artefact://sha256/ffff").unwrap().is_none());
    assert!(store.head("artefact://sha256/ffff").unwrap().is_none());
}

#[test]
fn fs_store_put_get_and_sidecar_exists() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let fr = store
        .put(ArtefactBody::Inline(b"payload".to_vec()))
        .unwrap();
    let hex = fr.sha256_hex().unwrap().to_string();

    assert!(tmp.path().join(format!("{hex}.bin")).exists());
    assert!(tmp.path().join(format!("{hex}.json")).exists());

    let body = store.get(&fr.uri).unwrap().unwrap();
    assert_eq!(body.into_bytes().unwrap(), b"payload");

    // Sidecar round-trip.
    let head = store.head(&fr.uri).unwrap().unwrap();
    assert_eq!(head.uri, fr.uri);
    assert_eq!(head.size_bytes, Some(7));
}

#[test]
fn fs_store_dedups_same_bytes() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let a = store.put(ArtefactBody::Inline(b"same".to_vec())).unwrap();
    let b = store.put(ArtefactBody::Inline(b"same".to_vec())).unwrap();
    assert_eq!(a.uri, b.uri);
}

#[test]
fn fs_store_list_and_filter() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    store.put(ArtefactBody::Inline(b"one".to_vec())).unwrap();
    store.put(ArtefactBody::Inline(b"two".to_vec())).unwrap();
    let all = store.list(ArtefactFilter::default()).unwrap();
    assert_eq!(all.len(), 2);
}

#[test]
fn fs_store_delete_removes_body_and_sidecar() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let fr = store.put(ArtefactBody::Inline(b"gone".to_vec())).unwrap();
    store.delete(&fr.uri).unwrap();
    assert!(store.get(&fr.uri).unwrap().is_none());
    assert!(store.head(&fr.uri).unwrap().is_none());
}

#[test]
fn invalid_uri_rejected() {
    let store = FilesystemArtefactStore::new_in(tempdir().unwrap().path()).unwrap();
    let err = store.get("not-a-uri").unwrap_err();
    assert!(matches!(err, ArtefactError::InvalidUri(_)));
}

#[test]
fn hash_file_matches_bytes() {
    let tmp = tempdir().unwrap();
    let p = tmp.path().join("f.bin");
    fs::write(&p, b"abc123").unwrap();
    let a = hash_file_sha256(&p).unwrap();
    let b = hash_bytes_sha256(b"abc123");
    assert_eq!(a, b);
}

#[test]
fn fs_store_path_body_round_trips() {
    // Path bodies are read into a snapshot once, then hashed and written from
    // the same bytes: no copy of a read-only source and no hash/copy TOCTOU.
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("source.bin");
    let payload = b"payload-bytes";
    fs::write(&src, payload).unwrap();

    let store_root = tmp.path().join("store");
    let store = FilesystemArtefactStore::new_in(&store_root).unwrap();
    let fr = put_file(&store, &src, Some("application/octet-stream".to_string())).unwrap();

    let body = store.get(&fr.uri).unwrap().expect("artefact missing");
    assert_eq!(body.into_bytes().unwrap(), payload);
    assert_eq!(fr.mime.as_deref(), Some("application/octet-stream"));
    store.shutdown();
}

#[test]
fn fs_store_path_body_read_only_source_still_stores() {
    // Regression: a read-only source must still be storable. Copying the source
    // into a temp file with inherited permissions failed on Windows with
    // PermissionDenied when reopening the copy for a write-handle sync.
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("readonly.bin");
    let payload = b"readonly-source-payload";
    fs::write(&src, payload).unwrap();
    let mut perms = fs::metadata(&src).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&src, perms.clone()).unwrap();

    let store = FilesystemArtefactStore::new_in(tmp.path().join("store")).unwrap();
    let result = put_file(&store, &src, None);

    #[allow(clippy::permissions_set_readonly_false)]
    let mut restore = perms;
    #[allow(clippy::permissions_set_readonly_false)]
    {
        restore.set_readonly(false);
    }
    fs::set_permissions(&src, restore).unwrap();

    let fr = result.expect("read-only source must be storable");
    assert_eq!(
        store.get(&fr.uri).unwrap().unwrap().into_bytes().unwrap(),
        payload
    );
    store.shutdown();
}

#[test]
fn fs_store_path_body_hash_and_bytes_are_from_one_snapshot() {
    // Regression: the digest, size and stored body must all come from a single
    // read of the source. Mutating the source between hashing and writing must
    // not produce an artefact whose bytes disagree with its sha256 URI.
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("changing.bin");
    let first = b"first-snapshot-bytes";
    let changed = b"second-snapshot!!!";
    fs::write(&src, first).unwrap();

    let store = FilesystemArtefactStore::new_in(tmp.path().join("store")).unwrap();
    let fr = put_file(&store, &src, None).unwrap();
    // Overwrite the source after the store has snapshotted it.
    fs::write(&src, changed).unwrap();

    let body = store.get(&fr.uri).unwrap().unwrap().into_bytes().unwrap();
    assert_eq!(body, first);
    assert_eq!(fr.size_bytes, Some(first.len() as u64));
    // The stored body must match the digest embedded in the URI.
    assert_eq!(
        fr.uri,
        format!("artefact://sha256/{}", hash_bytes_sha256(&body))
    );
    store.shutdown();
}

#[test]
fn fs_store_peer_shortened_ttl_is_visible_to_all_readers() {
    // Regression: writer shortens the TTL of an existing artefact while the
    // reader's cached mtime is unchanged. get/head/list must all observe the
    // shorter expiry instead of masking it with a stale cached FileRef.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let reader = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let payload = b"peer-ttl-shortening";
    let original = writer
        .put_with_options(
            ArtefactBody::Inline(payload.to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(reader.head(&original.uri).unwrap().is_some());

    // Simulate a peer store rewriting the sidecar in place with an
    // already-expired TTL (same hex + key, body unchanged). `put` dedups and
    // intentionally skips rewriting a live sidecar, so write the JSON directly
    // the way a peer's TTL-refresh/expiry path would.
    let hex = original.sha256_hex().unwrap();
    let prefix = format!("{hex}.");
    let sidecar = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix) || n == format!("{hex}.json"))
        })
        .expect("sidecar must exist");
    let mut shortened: FileRef = original.clone();
    shortened.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
    // Use the same temp+rename mechanism as a real peer store so the directory
    // mtime changes and the reader's cached index is invalidated.
    atomic_write_bytes(&sidecar, &serde_json::to_vec(&shortened).unwrap(), false).unwrap();

    assert!(
        reader.head(&original.uri).unwrap().is_none(),
        "head() must observe the peer's shortened TTL"
    );
    assert!(
        reader.get(&original.uri).unwrap().is_none(),
        "get() must observe the peer's shortened TTL"
    );
    let listed: Vec<String> = reader
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert!(
        !listed.contains(&original.uri),
        "list() must observe the peer's shortened TTL"
    );

    // A `put` of the same content + TTL hits the dedup path. It must not return
    // the cached *expired* TTL from before the peer shortened it; the index was
    // refreshed from disk, so the store writes a new live sidecar instead.
    let reput = reader
        .put_with_options(
            ArtefactBody::Inline(payload.to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert_eq!(reput.uri, original.uri);
    assert!(
        reput.expires_at.is_some_and(|expires| expires > Utc::now()),
        "put() must not return the peer's expired cached TTL: {reput:?}"
    );
    writer.shutdown();
    reader.shutdown();
}

#[test]
fn fs_store_gc_deletes_peer_expired_files() {
    // Regression: once a peer shortens a TTL via atomic sidecar rewrite, the
    // GC must actually remove the expired sidecar and body on the next step.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let sweeper = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let payload = b"peer-expiry-gc-payload";
    let original = writer.put(ArtefactBody::Inline(payload.to_vec())).unwrap();
    let hex = original.sha256_hex().unwrap();
    let sidecar = tmp.path().join(format!("{hex}.json"));
    let body = tmp.path().join(format!("{hex}.bin"));
    assert!(sidecar.exists() && body.exists());

    let mut expired: FileRef = original.clone();
    expired.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
    atomic_write_bytes(&sidecar, &serde_json::to_vec(&expired).unwrap(), false).unwrap();

    sweeper.run_gc_step_for_test();
    assert!(!sidecar.exists(), "GC must delete the peer-expired sidecar");
    assert!(!body.exists(), "GC must delete the now-unreferenced body");
    writer.shutdown();
    sweeper.shutdown();
}

/// Restore a directory's mtime so an mtime-only change detector sees no change.
/// `File::open` cannot open a directory on Windows, so request a directory
/// handle with `FILE_FLAG_BACKUP_SEMANTICS` and write access there; on Unix a
/// read-only handle is sufficient for `File::set_modified`.
fn set_dir_mtime(path: &std::path::Path, time: std::time::SystemTime) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let dir = fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        dir.set_modified(time)
    }
    #[cfg(not(windows))]
    {
        let dir = fs::File::open(path)?;
        dir.set_modified(time)
    }
}

#[test]
fn fs_store_gc_deletes_peer_expired_files_on_same_mtime_tick() {
    // Regression: a sweeper opened before the writer published its artefact
    // must still GC a peer-expired file when the directory mtime has not
    // advanced since the sweeper's initial load. This is the deterministic
    // form of the coarse-mtime flake: `has_gc_work` sees no mtime change and
    // an empty expiry heap, so it must have been forced to rescan at startup.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let sweeper = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    // Capture the directory mtime as the sweeper saw it at construction, before
    // any peer writes. It is pinned back below so the test does not depend on
    // timestamp granularity: without the constructor reset the cached mtime
    // matches this value, `has_gc_work` skips the scan, and the test fails.
    let opened_dir_mtime = fs::metadata(tmp.path()).unwrap().modified().unwrap();

    let payload = b"peer-expiry-same-tick-payload";
    let original = writer.put(ArtefactBody::Inline(payload.to_vec())).unwrap();
    let hex = original.sha256_hex().unwrap();
    let sidecar = tmp.path().join(format!("{hex}.json"));
    let body = tmp.path().join(format!("{hex}.bin"));
    assert!(sidecar.exists() && body.exists());

    let mut expired: FileRef = original.clone();
    expired.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
    atomic_write_bytes(&sidecar, &serde_json::to_vec(&expired).unwrap(), false).unwrap();

    // Restore the construction-time mtime so the peer writes are invisible to
    // mtime-based change detection, then confirm the pin actually took effect.
    set_dir_mtime(tmp.path(), opened_dir_mtime).unwrap();
    assert_eq!(
        fs::metadata(tmp.path()).unwrap().modified().unwrap(),
        opened_dir_mtime,
        "directory mtime must be pinned to its construction-time value"
    );

    // The sweeper was opened on an empty directory and never observed this
    // artefact: its expiry heap is empty. Its first GC step must still rescan
    // from disk (the creation-time fix leaves the cached mtime unset), even
    // though the directory mtime is unchanged.
    sweeper.run_gc_step_for_test();
    assert!(
        !sidecar.exists(),
        "GC must delete the peer-expired sidecar even without an mtime change"
    );
    assert!(!body.exists(), "GC must delete the now-unreferenced body");
    writer.shutdown();
    sweeper.shutdown();
}

#[test]
fn fs_store_list_reflects_peer_size_rewrite_without_per_entry_disk_reads() {
    // Regression: a peer rewriting a sidecar's metadata (e.g. size_bytes) must
    // be visible after the operation-start mtime rescan. The refreshed index,
    // not a per-entry disk read, is the single source of truth for list().
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let reader = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let original = writer
        .put_with_options(
            ArtefactBody::Inline(b"size-original".to_vec()),
            ArtefactPutOptions {
                session_id: Some("maya-size".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let listed_before = reader.list(ArtefactFilter::default()).unwrap();
    assert_eq!(listed_before[0].size_bytes, original.size_bytes);

    // Peer rewrites the sidecar with a new size and session via atomic rename.
    let hex = original.sha256_hex().unwrap();
    let prefix = format!("{hex}.");
    let sidecar = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix) || n == format!("{hex}.json"))
        })
        .expect("sidecar must exist");
    let mut rewritten = original.clone();
    rewritten.size_bytes = Some(999);
    rewritten.session_id = Some("blender-rewritten".to_string());
    atomic_write_bytes(&sidecar, &serde_json::to_vec(&rewritten).unwrap(), false).unwrap();

    let listed_after = reader.list(ArtefactFilter::default()).unwrap();
    assert_eq!(listed_after.len(), 1);
    assert_eq!(listed_after[0].size_bytes, Some(999));
    assert_eq!(
        listed_after[0].session_id.as_deref(),
        Some("blender-rewritten")
    );
    writer.shutdown();
    reader.shutdown();
}

#[test]
fn fs_store_inplace_sidecar_rewrite_is_observed_without_mtime_change() {
    // Regression: an in-place sidecar rewrite does not bump the directory
    // mtime, so mtime-only sync cannot detect it. get/head must verify the
    // single requested entry's sidecar directly (O(1), no global write lock).
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let reader = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let original = writer
        .put_with_options(
            ArtefactBody::Inline(b"inplace-rewrite-payload".to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(reader.head(&original.uri).unwrap().is_some());

    let hex = original.sha256_hex().unwrap();
    let prefix = format!("{hex}.");
    let sidecar = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix) || n == format!("{hex}.json"))
        })
        .expect("sidecar must exist");

    let mut rewritten: FileRef = original.clone();
    rewritten.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
    // Deliberately use fs::write (in-place), not atomic temp+rename: directory
    // mtime must stay unchanged for this regression to be meaningful.
    fs::write(&sidecar, serde_json::to_vec(&rewritten).unwrap()).unwrap();

    assert!(
        reader.head(&original.uri).unwrap().is_none(),
        "head() must observe an in-place sidecar TTL rewrite"
    );
    assert!(
        reader.get(&original.uri).unwrap().is_none(),
        "get() must observe an in-place sidecar TTL rewrite"
    );
    let listed: Vec<String> = reader
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert!(
        !listed.contains(&original.uri),
        "list() must not surface an in-place expired entry: {listed:?}"
    );

    // The disk-verified expiry must reach the index so GC reclaims the file
    // even though the directory mtime never changed.
    reader.run_gc_step_for_test();
    assert!(
        !sidecar.exists(),
        "GC must delete the in-place expired sidecar"
    );
    assert!(
        fs::metadata(tmp.path().join(format!("{hex}.bin"))).is_err(),
        "GC must delete the now-unreferenced body"
    );
    writer.shutdown();
    reader.shutdown();
}

#[test]
fn fs_store_get_falls_back_when_selected_sidecar_is_corrupt() {
    // Regression: `get()` must mirror `head()`'s fallback. With two logical
    // sidecars for one body, if the cached head sidecar is corrupted on disk,
    // get() must reload the hex and serve another live sidecar's body instead of
    // returning None.
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let payload = b"shared-body-fallback";
    let a = store
        .put_with_options(
            ArtefactBody::Inline(payload.to_vec()),
            ArtefactPutOptions {
                session_id: Some("sidecar-a".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let b = store
        .put_with_options(
            ArtefactBody::Inline(payload.to_vec()),
            ArtefactPutOptions {
                session_id: Some("sidecar-b".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert_eq!(a.uri, b.uri);
    // Warm the cache so head() has a selected sidecar.
    assert!(store.head(&a.uri).unwrap().is_some());

    // Corrupt one sidecar in place; the other stays valid and the body exists.
    // Both head() and get() must reload the hex and fall back to the survivor.
    let hex = a.sha256_hex().unwrap();
    let mut sidecars: Vec<PathBuf> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(hex))
        })
        .collect();
    sidecars.sort();
    assert_eq!(sidecars.len(), 2, "expected two logical sidecars");
    fs::write(&sidecars[0], b"{not valid json").unwrap();

    // get() must mirror head(): reload the hex and serve a live sidecar's body
    // rather than returning None for the one corrupted sidecar.
    let head = store.head(&a.uri).unwrap();
    let got = store.get(&a.uri).unwrap();
    assert!(head.is_some(), "head() must fall back to the valid sidecar");
    assert!(got.is_some(), "get() must fall back like head()");
    assert_eq!(got.unwrap().into_bytes().unwrap(), payload);
    store.shutdown();
}

#[test]
fn fs_store_concurrent_peer_writes_are_visible() {
    // Regression: two stores write into the same root with truly overlapping
    // windows. A local write must not absorb a peer's sidecar into last_dir_mtime
    // while omitting it from the index; list() reloads from disk so both writes
    // are always visible afterwards.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let reader = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let barrier_peer = std::sync::Arc::clone(&barrier);
    let peer_root = tmp.path().to_path_buf();
    let peer_thread = std::thread::spawn(move || {
        let p = FilesystemArtefactStore::new_bounded_in(&peer_root, long_gc).unwrap();
        barrier_peer.wait();
        let mut uris = Vec::new();
        for i in 0..20 {
            let fr = p
                .put_with_options(
                    ArtefactBody::Inline(format!("peer-overlap-{i}").into_bytes()),
                    ArtefactPutOptions {
                        session_id: Some(format!("peer-session-{i}")),
                        ..ArtefactPutOptions::default()
                    },
                )
                .unwrap();
            uris.push(fr.uri);
        }
        p.shutdown();
        uris
    });

    // The reader performs its own writes concurrently with the peer, warming
    // and mutating the index in the same mtime window.
    barrier.wait();
    let mut local_uris = Vec::new();
    for i in 0..20 {
        let fr = reader
            .put_with_options(
                ArtefactBody::Inline(format!("local-overlap-{i}").into_bytes()),
                ArtefactPutOptions {
                    session_id: Some(format!("local-session-{i}")),
                    ..ArtefactPutOptions::default()
                },
            )
            .unwrap();
        local_uris.push(fr.uri);
    }
    let peer_uris = peer_thread.join().unwrap();

    let listed: Vec<String> = reader
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    for uri in local_uris.iter().chain(peer_uris.iter()) {
        assert!(
            listed.contains(uri),
            "overlapping write missing from list(): {uri}"
        );
    }
    reader.shutdown();
}

#[test]
fn put_with_options_persists_metadata_and_correlation() {
    let store = InMemoryArtefactStore::new();
    let fr = store
        .put_with_options(
            ArtefactBody::Inline(b"metadata".to_vec()),
            ArtefactPutOptions {
                mime: Some("text/plain".to_string()),
                display_name: Some("log.txt".to_string()),
                tool_call_id: Some("req-42".to_string()),
                session_id: Some("session-a".to_string()),
                correlation_id: Some("trace-a".to_string()),
                metadata: serde_json::json!({"lines": 3}),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    assert_eq!(fr.mime.as_deref(), Some("text/plain"));
    assert_eq!(fr.display_name.as_deref(), Some("log.txt"));
    assert_eq!(fr.tool_call_id.as_deref(), Some("req-42"));
    assert_eq!(fr.metadata["lines"], 3);

    let filtered = store
        .list(ArtefactFilter {
            session_id: Some("session-a".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    assert_eq!(filtered.len(), 1);
}

#[test]
fn in_memory_duplicate_bytes_keep_distinct_logical_metadata() {
    let store = InMemoryArtefactStore::new();
    let first = store
        .put_with_options(
            ArtefactBody::Inline(b"same bytes".to_vec()),
            ArtefactPutOptions {
                tool_call_id: Some("req-1".to_string()),
                session_id: Some("session-a".to_string()),
                correlation_id: Some("corr-a".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let second = store
        .put_with_options(
            ArtefactBody::Inline(b"same bytes".to_vec()),
            ArtefactPutOptions {
                tool_call_id: Some("req-2".to_string()),
                session_id: Some("session-b".to_string()),
                correlation_id: Some("corr-b".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    assert_eq!(first.uri, second.uri);
    assert_eq!(second.tool_call_id.as_deref(), Some("req-2"));

    let first_filtered = store
        .list(ArtefactFilter {
            session_id: Some("session-a".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    let second_filtered = store
        .list(ArtefactFilter {
            tool_call_id: Some("req-2".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    assert_eq!(first_filtered.len(), 1);
    assert_eq!(second_filtered.len(), 1);
    assert_eq!(second_filtered[0].correlation_id.as_deref(), Some("corr-b"));
}

#[test]
fn fs_duplicate_bytes_keep_distinct_logical_metadata() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let first = store
        .put_with_options(
            ArtefactBody::Inline(b"same bytes".to_vec()),
            ArtefactPutOptions {
                tool_call_id: Some("req-1".to_string()),
                session_id: Some("session-a".to_string()),
                correlation_id: Some("corr-a".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let second = store
        .put_with_options(
            ArtefactBody::Inline(b"same bytes".to_vec()),
            ArtefactPutOptions {
                tool_call_id: Some("req-2".to_string()),
                session_id: Some("session-b".to_string()),
                correlation_id: Some("corr-b".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    assert_eq!(first.uri, second.uri);
    assert_eq!(second.session_id.as_deref(), Some("session-b"));

    let first_filtered = store
        .list(ArtefactFilter {
            session_id: Some("session-a".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    let second_filtered = store
        .list(ArtefactFilter {
            tool_call_id: Some("req-2".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    assert_eq!(first_filtered.len(), 1);
    assert_eq!(second_filtered.len(), 1);
    assert_eq!(second_filtered[0].correlation_id.as_deref(), Some("corr-b"));
}

#[test]
fn in_memory_store_rejects_oversized_payloads() {
    let store = InMemoryArtefactStore::with_limits(ArtefactStoreLimits {
        max_body_bytes: Some(4),
        ..ArtefactStoreLimits::default()
    });
    let err = store
        .put(ArtefactBody::Inline(b"too large".to_vec()))
        .unwrap_err();
    assert!(matches!(err, ArtefactError::LimitExceeded(_)));
}

#[test]
fn in_memory_store_expires_ttl_payloads() {
    let store = InMemoryArtefactStore::new();
    let fr = store
        .put_with_options(
            ArtefactBody::Inline(b"short lived".to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(0),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(store.head(&fr.uri).unwrap().is_none());
    assert!(store.get(&fr.uri).unwrap().is_none());
}

#[test]
fn fs_store_enforces_max_entries_by_removing_oldest() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_bounded_in(
        tmp.path(),
        ArtefactStoreLimits {
            max_entries: Some(2),
            ..ArtefactStoreLimits::default()
        },
    )
    .unwrap();
    let first = store.put(ArtefactBody::Inline(b"one".to_vec())).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let second = store.put(ArtefactBody::Inline(b"two".to_vec())).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let third = store.put(ArtefactBody::Inline(b"three".to_vec())).unwrap();

    assert!(store.head(&first.uri).unwrap().is_none());
    assert!(store.head(&second.uri).unwrap().is_some());
    assert!(store.head(&third.uri).unwrap().is_some());
}

#[test]
fn fs_store_scales_to_1500_artefacts_and_evicts_incrementally() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_bounded_in(
        tmp.path(),
        ArtefactStoreLimits {
            max_entries: Some(1200),
            max_total_bytes: Some(64 * 1024),
            ..ArtefactStoreLimits::default()
        },
    )
    .unwrap();

    let sessions = ["maya-01", "photoshop-01", "blender-01"];
    let mut uris = Vec::with_capacity(1500);
    for i in 0..1500usize {
        let session = sessions[i % sessions.len()];
        let payload = format!("{session}-artefact-{i:04}").into_bytes();
        let fr = store
            .put_with_options(
                ArtefactBody::Inline(payload),
                ArtefactPutOptions {
                    mime: Some("application/octet-stream".to_string()),
                    session_id: Some(session.to_string()),
                    ..ArtefactPutOptions::default()
                },
            )
            .unwrap();
        uris.push(fr.uri);
    }

    let all = store.list(ArtefactFilter::default()).unwrap();
    assert_eq!(all.len(), 1200);
    let maya_refs = store
        .list(ArtefactFilter {
            session_id: Some("maya-01".to_string()),
            ..ArtefactFilter::default()
        })
        .unwrap();
    assert!(!maya_refs.is_empty());

    let last_uri = uris.last().unwrap();
    assert!(store.head(last_uri).unwrap().is_some());
    assert!(store.get(last_uri).unwrap().is_some());
    store.shutdown();
}

#[test]
fn fs_store_reopens_existing_dir_with_logical_sidecars() {
    let tmp = tempdir().unwrap();
    let payload = b"shared-render-output".to_vec();
    let uri = {
        let store = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
        let a = store
            .put_with_options(
                ArtefactBody::Inline(payload.clone()),
                ArtefactPutOptions {
                    mime: Some("image/png".to_string()),
                    session_id: Some("maya-scene".to_string()),
                    tool_call_id: Some("call-1".to_string()),
                    ..ArtefactPutOptions::default()
                },
            )
            .unwrap();
        let b = store
            .put_with_options(
                ArtefactBody::Inline(payload.clone()),
                ArtefactPutOptions {
                    mime: Some("image/png".to_string()),
                    session_id: Some("photoshop-comp".to_string()),
                    tool_call_id: Some("call-2".to_string()),
                    ..ArtefactPutOptions::default()
                },
            )
            .unwrap();
        assert_eq!(a.uri, b.uri);
        a.uri
    };

    let reopened = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let all = reopened.list(ArtefactFilter::default()).unwrap();
    assert_eq!(all.len(), 2);
    assert!(reopened.head(&uri).unwrap().is_some());
    assert_eq!(
        reopened.get(&uri).unwrap().unwrap().into_bytes().unwrap(),
        payload
    );

    reopened.delete(&uri).unwrap();
    assert!(reopened.head(&uri).unwrap().is_none());
    assert!(reopened.list(ArtefactFilter::default()).unwrap().is_empty());
    let hex = parse_sha256_uri(&uri).unwrap();
    assert!(!tmp.path().join(format!("{hex}.bin")).exists());
}

#[test]
fn fs_store_background_gc_sync_drop() {
    let tmp = tempdir().unwrap();
    let store = FilesystemArtefactStore::new_bounded_in(
        tmp.path(),
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_millis(20)),
    )
    .unwrap();
    let fr = store
        .put_with_options(
            ArtefactBody::Inline(b"ephemeral-sync".to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(0),
                session_id: Some("zbrush-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let hex = fr.sha256_hex().unwrap().to_string();
    let bin_path = tmp.path().join(format!("{hex}.bin"));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while bin_path.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        !bin_path.exists(),
        "background GC thread did not collect expired body"
    );
    drop(store);
}

#[tokio::test]
async fn fs_store_background_gc_async_drop() {
    let tmp = tempdir().unwrap();
    let store = std::sync::Arc::new(
        FilesystemArtefactStore::new_bounded_in(
            tmp.path(),
            ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_millis(20)),
        )
        .unwrap(),
    );
    let fr = store
        .put_with_options(
            ArtefactBody::Inline(b"ephemeral-async".to_vec()),
            ArtefactPutOptions {
                ttl_secs: Some(0),
                session_id: Some("houdini-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let hex = fr.sha256_hex().unwrap().to_string();
    let bin_path = tmp.path().join(format!("{hex}.bin"));

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while bin_path.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        !bin_path.exists(),
        "background GC tokio task did not collect expired body"
    );
    store.shutdown_async().await;
    drop(store);
}

#[test]
fn fs_store_concurrent_multi_dcc_stress() {
    let tmp = tempdir().unwrap();
    let store = std::sync::Arc::new(
        FilesystemArtefactStore::new_bounded_in(
            tmp.path(),
            ArtefactStoreLimits {
                max_entries: Some(256),
                ..ArtefactStoreLimits::default()
            }
            .with_gc_interval(std::time::Duration::from_millis(25)),
        )
        .unwrap(),
    );

    let dccs = ["maya", "photoshop", "houdini", "blender"];
    let mut handles = Vec::new();
    for tid in 0..8usize {
        let store = std::sync::Arc::clone(&store);
        let dcc = dccs[tid % dccs.len()];
        handles.push(std::thread::spawn(move || {
            for iter in 0..40usize {
                let data = format!("{dcc}-thread-{tid}-iter-{iter}").into_bytes();
                let fr = store
                    .put_with_options(
                        ArtefactBody::Inline(data.clone()),
                        ArtefactPutOptions {
                            session_id: Some(format!("{dcc}-{tid}")),
                            ..ArtefactPutOptions::default()
                        },
                    )
                    .unwrap();
                let _ = store.head(&fr.uri).unwrap();
                let _ = store.get(&fr.uri).unwrap();
                if iter % 5 == 0 {
                    let _ = store.list(ArtefactFilter {
                        session_id: Some(format!("{dcc}-{tid}")),
                        ..ArtefactFilter::default()
                    });
                }
                if iter % 7 == 0 {
                    store.delete(&fr.uri).unwrap();
                }
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }
    assert!(store.list(ArtefactFilter::default()).unwrap().len() <= 256);
}

#[test]
fn fs_store_targeted_get_does_not_mask_peer_writes_from_list() {
    let tmp = tempdir().unwrap();
    let reader = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let writer = FilesystemArtefactStore::new_in(tmp.path()).unwrap();

    // Wait briefly or write multiple entries from peer store after reader initialized.
    let first = writer
        .put_with_options(
            ArtefactBody::Inline(b"peer-first".to_vec()),
            ArtefactPutOptions {
                session_id: Some("maya-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let second = writer
        .put_with_options(
            ArtefactBody::Inline(b"peer-second".to_vec()),
            ArtefactPutOptions {
                session_id: Some("blender-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    // Reading only `first` via cache-miss fallback must not advance `last_dir_mtime`
    // and hide `second` from a subsequent `list()`.
    assert!(reader.get(&first.uri).unwrap().is_some());
    let listed: std::collections::HashSet<String> = reader
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert!(listed.contains(&first.uri));
    assert!(
        listed.contains(&second.uri),
        "targeted get masked peer write from subsequent list()"
    );
}

#[test]
fn fs_store_peer_delete_invalidates_stale_index_and_allows_reput() {
    let tmp = tempdir().unwrap();
    let store_a = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let store_b = FilesystemArtefactStore::new_in(tmp.path()).unwrap();

    // Case 1: warm Store B via head() + get(), peer Store A deletes, check head() -> get() -> reput().
    let payload_x = b"peer-delete-visibility-maya-render".to_vec();
    let fr_x = store_a
        .put(ArtefactBody::Inline(payload_x.clone()))
        .unwrap();
    assert!(store_b.head(&fr_x.uri).unwrap().is_some());
    assert_eq!(
        store_b
            .get(&fr_x.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_x
    );

    store_a.delete(&fr_x.uri).unwrap();
    assert!(
        store_b.head(&fr_x.uri).unwrap().is_none(),
        "peer delete must invalidate Store B head() even without sleep"
    );
    assert!(
        store_b.get(&fr_x.uri).unwrap().is_none(),
        "peer delete must invalidate Store B get()"
    );

    let reput_x = store_b
        .put(ArtefactBody::Inline(payload_x.clone()))
        .unwrap();
    assert_eq!(reput_x.uri, fr_x.uri);
    let hex_x = parse_sha256_uri(&reput_x.uri).unwrap();
    assert!(tmp.path().join(format!("{hex_x}.bin")).exists());
    assert!(tmp.path().join(format!("{hex_x}.json")).exists());
    assert_eq!(
        store_a
            .get(&reput_x.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_x
    );

    // Case 2: warm Store B via put_with_options + get(), peer deletes, check get() first -> head() -> reput().
    let payload_y = b"peer-delete-visibility-photoshop-psd".to_vec();
    let opts_y = ArtefactPutOptions {
        session_id: Some("photoshop-01".to_string()),
        tool_call_id: Some("export-psd".to_string()),
        ..ArtefactPutOptions::default()
    };
    let fr_y = store_a
        .put_with_options(ArtefactBody::Inline(payload_y.clone()), opts_y.clone())
        .unwrap();
    assert!(store_b.get(&fr_y.uri).unwrap().is_some());

    store_a.delete(&fr_y.uri).unwrap();
    assert!(
        store_b.get(&fr_y.uri).unwrap().is_none(),
        "get() after peer delete must return None and evict stale index"
    );
    assert!(
        store_b.head(&fr_y.uri).unwrap().is_none(),
        "head() after get() eviction must remain None"
    );

    let reput_y = store_b
        .put_with_options(ArtefactBody::Inline(payload_y.clone()), opts_y)
        .unwrap();
    assert_eq!(reput_y.uri, fr_y.uri);
    assert!(store_a.head(&reput_y.uri).unwrap().is_some());
    assert_eq!(
        store_a
            .get(&reput_y.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_y
    );
}

#[test]
fn fs_store_peer_refresh_after_ttl_expiry_not_destroyed_by_stale_peer_head() {
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store_a = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let store_b = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let payload_x = b"peer-ttl-refresh-maya-scene".to_vec();
    let fr_x = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_x.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(store_b.head(&fr_x.uri).unwrap().is_some());

    let payload_y = b"peer-ttl-refresh-houdini-hip".to_vec();
    let fr_y = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_y.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(store_b.get(&fr_y.uri).unwrap().is_some());

    std::thread::sleep(std::time::Duration::from_millis(1200));

    let refreshed_x = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_x.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let refreshed_y = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_y.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(store_a.head(&refreshed_x.uri).unwrap().is_some());
    assert!(store_a.head(&refreshed_y.uri).unwrap().is_some());

    // Store B's stale index hits HeadLookup::AllExpired; it must reload from disk
    // and return the refreshed FileRef/body without deleting Store A's live files.
    let head_b = store_b
        .head(&fr_x.uri)
        .unwrap()
        .expect("Store B head() must observe peer TTL refresh instead of destroying it");
    assert_eq!(head_b.expires_at, refreshed_x.expires_at);
    assert!(
        store_a.head(&fr_x.uri).unwrap().is_some(),
        "Store A head() must remain Some after Store B head()"
    );
    assert_eq!(
        store_a
            .get(&fr_x.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_x
    );

    let body_b = store_b
        .get(&fr_y.uri)
        .unwrap()
        .expect("Store B get() must observe peer TTL refresh instead of destroying it");
    assert_eq!(body_b.into_bytes().unwrap(), payload_y);
    assert!(
        store_a.head(&fr_y.uri).unwrap().is_some(),
        "Store A head() must remain Some after Store B get()"
    );
    assert_eq!(
        store_a
            .get(&fr_y.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_y
    );
}

#[test]
fn fs_store_peer_second_sidecar_body_not_deleted_on_first_sidecar_expiry() {
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store_a = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let store_b = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let payload = b"shared-body-two-logical-sidecars".to_vec();
    let fr_short = store_a
        .put_with_options(
            ArtefactBody::Inline(payload.clone()),
            ArtefactPutOptions {
                session_id: Some("maya-short".to_string()),
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    // Warm Store B with only the short-lived logical sidecar.
    assert!(store_b.head(&fr_short.uri).unwrap().is_some());

    std::thread::sleep(std::time::Duration::from_millis(1200));

    let fr_long = store_a
        .put_with_options(
            ArtefactBody::Inline(payload.clone()),
            ArtefactPutOptions {
                session_id: Some("blender-long".to_string()),
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert_eq!(fr_long.uri, fr_short.uri);
    assert!(store_a.get(&fr_long.uri).unwrap().is_some());

    // Store B's partial index hits HeadLookup::AllExpired for maya-short; it must not
    // unlink `<hex>.bin` while Store A's live blender-long sidecar exists on disk.
    let body_b = store_b
        .get(&fr_short.uri)
        .unwrap()
        .expect("Store B get() must preserve shared body for peer's second live sidecar");
    assert_eq!(body_b.into_bytes().unwrap(), payload);
    let head_b = store_b
        .head(&fr_short.uri)
        .unwrap()
        .expect("Store B head() must see peer's live second sidecar");
    assert_eq!(head_b.session_id.as_deref(), Some("blender-long"));

    assert_eq!(
        store_a
            .get(&fr_long.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload
    );
}

#[test]
fn fs_store_gc_step_preserves_peer_refreshed_and_second_sidecar_artefacts() {
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store_a = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let store_b = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();

    let payload_refresh = b"gc-peer-refresh-zbrush-mesh".to_vec();
    let fr_refresh = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_refresh.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    let payload_shared = b"gc-peer-second-sidecar-photoshop".to_vec();
    let fr_shared = store_a
        .put_with_options(
            ArtefactBody::Inline(payload_shared.clone()),
            ArtefactPutOptions {
                session_id: Some("ps-short".to_string()),
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    // Cache both short-lived entries in Store B before peer refreshes/adds sidecars.
    assert!(store_b.head(&fr_refresh.uri).unwrap().is_some());
    assert!(store_b.head(&fr_shared.uri).unwrap().is_some());

    std::thread::sleep(std::time::Duration::from_millis(1200));

    store_a
        .put_with_options(
            ArtefactBody::Inline(payload_refresh.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    store_a
        .put_with_options(
            ArtefactBody::Inline(payload_shared.clone()),
            ArtefactPutOptions {
                session_id: Some("maya-long".to_string()),
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    // Run Store B's GC step directly after expiry.
    store_b.run_gc_step_for_test();

    assert_eq!(
        store_a
            .get(&fr_refresh.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_refresh
    );
    assert_eq!(
        store_a
            .get(&fr_shared.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_shared
    );
    assert!(store_b.head(&fr_refresh.uri).unwrap().is_some());
    let shared_head = store_b.head(&fr_shared.uri).unwrap().unwrap();
    assert_eq!(shared_head.session_id.as_deref(), Some("maya-long"));
    let listed_uris: std::collections::HashSet<String> = store_b
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert!(listed_uris.contains(&fr_refresh.uri));
    assert!(listed_uris.contains(&fr_shared.uri));

    // Also verify the same-mtime-tick case where `dir_mtime == index.last_dir_mtime`
    // (sync_from_disk_if_needed is a no-op): cleanup_expired_locked must still inspect
    // the on-disk sidecar TTL and remaining disk sidecars before unlinking anything.
    let tmp_same_tick = tempdir().unwrap();
    let long_gc_2 =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store_c =
        FilesystemArtefactStore::new_bounded_in(tmp_same_tick.path(), long_gc_2.clone()).unwrap();
    let store_d = FilesystemArtefactStore::new_bounded_in(tmp_same_tick.path(), long_gc_2).unwrap();

    let payload_c1 = b"same-tick-refresh-maya".to_vec();
    let fr_c1 = store_c
        .put_with_options(
            ArtefactBody::Inline(payload_c1.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let payload_c2 = b"same-tick-second-sidecar-nuke".to_vec();
    let fr_c2 = store_c
        .put_with_options(
            ArtefactBody::Inline(payload_c2.clone()),
            ArtefactPutOptions {
                session_id: Some("nuke-short".to_string()),
                ttl_secs: Some(1),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    assert!(store_d.head(&fr_c1.uri).unwrap().is_some());
    assert!(store_d.head(&fr_c2.uri).unwrap().is_some());

    std::thread::sleep(std::time::Duration::from_millis(1200));

    store_c
        .put_with_options(
            ArtefactBody::Inline(payload_c1.clone()),
            ArtefactPutOptions {
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    store_c
        .put_with_options(
            ArtefactBody::Inline(payload_c2.clone()),
            ArtefactPutOptions {
                session_id: Some("houdini-long".to_string()),
                ttl_secs: Some(3600),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    store_d.mark_dir_mtime_synced_for_test();
    store_d.run_gc_step_for_test();

    assert_eq!(
        store_c
            .get(&fr_c1.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_c1
    );
    assert_eq!(
        store_c
            .get(&fr_c2.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        payload_c2
    );
    assert!(store_d.head(&fr_c1.uri).unwrap().is_some());
    assert_eq!(
        store_d
            .head(&fr_c2.uri)
            .unwrap()
            .unwrap()
            .session_id
            .as_deref(),
        Some("houdini-long")
    );
}

#[test]
fn fs_store_list_ignores_orphaned_sidecar_when_body_missing() {
    let tmp = tempdir().unwrap();
    let store_a = FilesystemArtefactStore::new_in(tmp.path()).unwrap();

    let fr_x = store_a
        .put_with_options(
            ArtefactBody::Inline(b"orphan-body-maya".to_vec()),
            ArtefactPutOptions {
                session_id: Some("maya-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();
    let fr_y = store_a
        .put_with_options(
            ArtefactBody::Inline(b"live-body-blender".to_vec()),
            ArtefactPutOptions {
                session_id: Some("blender-01".to_string()),
                ..ArtefactPutOptions::default()
            },
        )
        .unwrap();

    let hex_x = parse_sha256_uri(&fr_x.uri).unwrap();
    std::fs::remove_file(tmp.path().join(format!("{hex_x}.bin"))).unwrap();

    let listed_a: Vec<String> = store_a
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert_eq!(listed_a, vec![fr_y.uri.clone()]);

    // Fresh store loading from disk (`load_from_dir`) must also ignore the orphaned sidecar.
    let store_b = FilesystemArtefactStore::new_in(tmp.path()).unwrap();
    let listed_b: Vec<String> = store_b
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert_eq!(listed_b, vec![fr_y.uri]);
    assert!(store_b.head(&fr_x.uri).unwrap().is_none());
    assert!(store_b.get(&fr_x.uri).unwrap().is_none());
}

#[test]
fn fs_store_list_uses_published_snapshot_without_exclusive_writes() {
    // Regression: list() must not hold the store's exclusive write lock while
    // scanning sidecars. A competing writer that proceeds while the scan is in
    // flight must still be visible when list() publishes its snapshot.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let first = store
        .put_with_options(
            ArtefactBody::Inline(b"snapshot-first".to_vec()),
            ArtefactPutOptions {
                session_id: Some("snapshot-first".into()),
                ..Default::default()
            },
        )
        .unwrap();

    // A peer writes a second artefact that the store's index has never seen.
    let peer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();
    let second = peer
        .put_with_options(
            ArtefactBody::Inline(b"snapshot-second".to_vec()),
            ArtefactPutOptions {
                session_id: Some("snapshot-second".into()),
                ..Default::default()
            },
        )
        .unwrap();

    let listed: Vec<String> = store
        .list(ArtefactFilter::default())
        .unwrap()
        .into_iter()
        .map(|fr| fr.uri)
        .collect();
    assert!(listed.contains(&first.uri));
    assert!(
        listed.contains(&second.uri),
        "peer artefact must be visible via list() snapshot"
    );
    store.shutdown();
    peer.shutdown();
}

#[test]
fn fs_store_concurrent_delete_and_read_are_consistent() {
    // Regression: a read that verifies a sidecar while a concurrent delete
    // removes it must not resurrect the deleted entry in the index.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let store = std::sync::Arc::new(
        FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap(),
    );
    let fr = store
        .put_with_options(
            ArtefactBody::Inline(b"delete-read-race".to_vec()),
            ArtefactPutOptions {
                session_id: Some("delete-read-race".into()),
                ..Default::default()
            },
        )
        .unwrap();

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let store_del = std::sync::Arc::clone(&store);
    let uri_del = fr.uri.clone();
    let b_del = std::sync::Arc::clone(&barrier);
    let deleter = std::thread::spawn(move || {
        b_del.wait();
        store_del.delete(&uri_del).unwrap();
    });

    barrier.wait();
    let _ = store.head(&fr.uri).unwrap();
    let _ = store.get(&fr.uri).unwrap();
    deleter.join().unwrap();

    assert!(
        store.head(&fr.uri).unwrap().is_none(),
        "deleted artefact must not be resurrected by a concurrent read"
    );
    store.shutdown();
}

#[test]
fn fs_store_cross_store_body_publication_survives_gc() {
    // Regression: a peer reusing an existing body file while another store's
    // GC is deciding whether to delete it must leave the published artefact
    // readable. The body is content-addressed and a sidecar makes it live.
    let tmp = tempdir().unwrap();
    let long_gc =
        ArtefactStoreLimits::default().with_gc_interval(std::time::Duration::from_secs(3600));
    let writer = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc.clone()).unwrap();
    let reader = FilesystemArtefactStore::new_bounded_in(tmp.path(), long_gc).unwrap();
    let payload = b"shared-body-publication".to_vec();
    let first = writer.put(ArtefactBody::Inline(payload.clone())).unwrap();

    // Reader observes the body via its own sidecar publication.
    let second = reader
        .put_with_options(
            ArtefactBody::Inline(payload),
            ArtefactPutOptions {
                session_id: Some("second-publication".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(first.uri, second.uri);

    reader.run_gc_step_for_test();
    assert_eq!(
        reader
            .get(&second.uri)
            .unwrap()
            .unwrap()
            .into_bytes()
            .unwrap(),
        b"shared-body-publication"
    );
    writer.shutdown();
    reader.shutdown();
}
