//! Regression and concurrency stress tests for out-of-band `.hb` heartbeats,
//! lock-free `read_alive` / `prune_dead_entries`, compact JSON, and snapshot reads.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use fs4::FileExt;

use super::*;
use crate::discovery::types::ServiceEntry;

#[test]
fn heartbeat_does_not_rewrite_services_json_or_take_registry_lock() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(60);
    let maya_key = maya.key();
    let mut blender = ServiceEntry::new("blender", "127.0.0.1", 19090);
    blender.last_heartbeat = SystemTime::now() - Duration::from_secs(60);
    let blender_key = blender.key();

    registry.register(maya).unwrap();
    registry.register(blender).unwrap();

    let services_path = registry.registry_file_path();
    let before_bytes = std::fs::read(&services_path).unwrap();
    let before_str = std::str::from_utf8(&before_bytes).unwrap();
    assert!(
        !before_str.contains('\n'),
        "services.json must use compact JSON without pretty-print newlines"
    );
    let before_tx = registry
        .committed_write_transactions
        .load(Ordering::Relaxed);

    // Hold services.lock exclusively from another file handle to prove heartbeat
    // never blocks on or acquires services.lock.
    let lock_holder = OpenOptions::new()
        .read(true)
        .write(true)
        .open(registry.registry_lock_path())
        .unwrap();
    FileExt::try_lock(&lock_holder).unwrap();

    std::thread::sleep(Duration::from_millis(5));
    assert!(registry.heartbeat(&maya_key).unwrap());
    assert!(registry.heartbeat(&blender_key).unwrap());

    let after_bytes = std::fs::read(&services_path).unwrap();
    assert_eq!(
        after_bytes, before_bytes,
        "heartbeat must not rewrite services.json"
    );
    assert_eq!(
        registry
            .committed_write_transactions
            .load(Ordering::Relaxed),
        before_tx,
        "heartbeat must not enter a write transaction"
    );
    drop(lock_holder);

    let maya_hb = heartbeat::heartbeat_path(dir.path(), &maya_key);
    assert_eq!(std::fs::metadata(&maya_hb).unwrap().len(), 16);

    // A separate reader handle sees the overlaid .hb timestamp via get/list_all/snapshot
    // even though services.json was never modified.
    let reader = FileRegistry::new(dir.path()).unwrap();
    assert!(
        !reader
            .get(&maya_key)
            .unwrap()
            .is_stale(Duration::from_secs(5)),
        "reader.get() must overlay .hb timestamp"
    );
    let snap = reader.snapshot();
    assert_eq!(snap.len(), 2);
    assert!(
        snap.iter()
            .all(|entry| !entry.is_stale(Duration::from_secs(5))),
        "reader.snapshot() must reflect overlaid .hb timestamps"
    );
}

#[test]
fn cleanup_stale_and_read_alive_read_only_respect_hb_files() {
    let dir = tempfile::tempdir().unwrap();
    let writer = FileRegistry::new(dir.path()).unwrap();

    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let maya_key = maya.key();

    let mut unreal = ServiceEntry::new("unreal", "127.0.0.1", 18813);
    unreal.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let unreal_key = unreal.key();

    writer.register(maya).unwrap();
    writer.register(unreal).unwrap();

    // Refresh only maya via .hb; unreal stays stale.
    assert!(writer.heartbeat(&maya_key).unwrap());

    let (ro_entries, ro_dead) = FileRegistry::read_alive_read_only(dir.path()).unwrap();
    assert_eq!(ro_dead, 0);
    let ro_maya = ro_entries
        .iter()
        .find(|entry| entry.key() == maya_key)
        .unwrap();
    assert!(
        !ro_maya.is_stale(Duration::from_secs(30)),
        "read_alive_read_only must overlay .hb timestamp"
    );

    // A separate handle runs cleanup_stale; maya must survive while unreal is evicted.
    let reaper = FileRegistry::new(dir.path()).unwrap();
    let evicted = reaper.cleanup_stale(Duration::from_secs(30)).unwrap();
    assert_eq!(evicted, 1);
    assert!(reaper.get(&maya_key).is_some());
    assert!(reaper.get(&unreal_key).is_none());
    assert!(!heartbeat::heartbeat_path(dir.path(), &unreal_key).exists());
}

#[test]
fn read_alive_and_prune_dead_entries_avoid_write_tx_when_all_live() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let maya = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let houdini = ServiceEntry::new("houdini", "127.0.0.1", 18813);
    registry.register(maya).unwrap();
    registry.register(houdini).unwrap();

    let before_tx = registry
        .committed_write_transactions
        .load(Ordering::Relaxed);

    // Hold services.lock exclusively to prove lock-free read_alive/prune do not
    // enter with_write_transaction when all entries are alive.
    let lock_holder = OpenOptions::new()
        .read(true)
        .write(true)
        .open(registry.registry_lock_path())
        .unwrap();
    FileExt::try_lock(&lock_holder).unwrap();

    let (live, evicted) = registry.read_alive().unwrap();
    assert_eq!(live.len(), 2);
    assert_eq!(evicted, 0);
    assert_eq!(registry.prune_dead_entries().unwrap(), 0);
    assert_eq!(
        registry
            .committed_write_transactions
            .load(Ordering::Relaxed),
        before_tx,
        "read_alive/prune_dead_entries must not take write tx when nothing is dead"
    );
    drop(lock_holder);
}

#[test]
fn prune_dead_entries_evicts_ghost_and_removes_hb_file() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut ghost = ServiceEntry::new("blender", "127.0.0.1", 19091);
    ghost.pid = Some(u32::MAX);
    let ghost_key = ghost.key();
    registry.register(ghost).unwrap();
    assert!(registry.heartbeat(&ghost_key).unwrap());
    let hb_path = heartbeat::heartbeat_path(dir.path(), &ghost_key);
    assert!(hb_path.exists());

    // Drop sentinel so PID fallback runs and sees u32::MAX is dead.
    registry.sentinel_handles.remove(&ghost_key);
    if let Some(entry) = registry.services.write().get_mut(&ghost_key) {
        entry.sentinel_path = None;
    }
    let tx_before = registry
        .committed_write_transactions
        .load(Ordering::Relaxed);

    let (live, evicted) = registry.read_alive().unwrap();
    assert!(live.is_empty());
    assert_eq!(evicted, 1);
    assert!(
        !hb_path.exists(),
        "evicting ghost entry must also unlink its .hb file"
    );
    assert_eq!(
        registry
            .committed_write_transactions
            .load(Ordering::Relaxed),
        tx_before + 1
    );

    // Second read_alive does zero write transactions.
    let (live2, evicted2) = registry.read_alive().unwrap();
    assert!(live2.is_empty());
    assert_eq!(evicted2, 0);
    assert_eq!(
        registry
            .committed_write_transactions
            .load(Ordering::Relaxed),
        tx_before + 1
    );
}

#[test]
fn register_resets_stale_hb_handle_and_deregister_cleans_hb_file() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("photoshop", "127.0.0.1", 18820);
    let key = entry.key();
    registry.register(entry.clone()).unwrap();
    assert!(registry.heartbeat(&key).unwrap());

    let hb_path = heartbeat::heartbeat_path(dir.path(), &key);
    assert!(hb_path.exists());

    // Re-registering with an explicit older timestamp must drop the old .hb file
    // so the caller's explicit timestamp is not masked by a previous .hb.
    entry.last_heartbeat = SystemTime::now() - Duration::from_secs(90);
    registry.register(entry).unwrap();
    assert!(!hb_path.exists());
    assert!(
        registry
            .get(&key)
            .unwrap()
            .is_stale(Duration::from_secs(30))
    );

    assert!(registry.heartbeat(&key).unwrap());
    assert!(hb_path.exists());
    assert!(registry.deregister(&key).unwrap().is_some());
    assert!(!hb_path.exists());
}

#[test]
fn multi_dcc_concurrent_heartbeat_and_snapshot_stress() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let reader = Arc::new(FileRegistry::new(dir.path()).unwrap());

    let dccs = [
        "maya",
        "blender",
        "houdini",
        "unreal",
        "photoshop",
        "zbrush",
    ];
    let mut keys = Vec::new();
    for (idx, dcc) in dccs.iter().enumerate() {
        let entry = ServiceEntry::new(*dcc, "127.0.0.1", 19200 + idx as u16);
        keys.push(entry.key());
        registry.register(entry).unwrap();
    }

    let mut threads = Vec::new();
    for (idx, key) in keys.iter().cloned().enumerate() {
        let reg = Arc::clone(&registry);
        threads.push(std::thread::spawn(move || {
            for iter in 0..40 {
                assert!(reg.heartbeat(&key).unwrap());
                if iter % 10 == 0 {
                    let mut patch = HashMap::new();
                    patch.insert("tick".to_string(), format!("{idx}-{iter}"));
                    assert!(reg.update_instance_metadata(&key, &patch).unwrap());
                }
            }
        }));
    }

    for _ in 0..2 {
        let r = Arc::clone(&reader);
        threads.push(std::thread::spawn(move || {
            for _ in 0..40 {
                let snap = r.snapshot();
                assert_eq!(snap.len(), 6);
                let (alive, evicted) = r.read_alive().unwrap();
                assert_eq!(alive.len(), 6);
                assert_eq!(evicted, 0);
            }
        }));
    }

    for t in threads {
        t.join().unwrap();
    }

    let final_entries = reader.list_all();
    assert_eq!(final_entries.len(), 6);
    assert!(
        final_entries
            .iter()
            .all(|entry| !entry.is_stale(Duration::from_secs(10)))
    );
}

#[tokio::test]
async fn open_async_and_snapshot_async_return_overlaid_entries() {
    let dir = tempfile::tempdir().unwrap();
    let writer = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap());
    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 19300);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(100);
    let key = maya.key();
    writer.register_async(maya).await.unwrap();
    assert!(writer.heartbeat_async(key.clone()).await.unwrap());

    let reader = Arc::new(FileRegistry::open_async(dir.path()).await.unwrap());
    let snap = reader.snapshot_async().await.unwrap();
    assert_eq!(snap.len(), 1);
    assert!(!snap[0].is_stale(Duration::from_secs(10)));

    let mut patch = HashMap::new();
    patch.insert("gateway_guardian_active".to_string(), "true".to_string());
    assert!(
        writer
            .update_instance_metadata_async(key.clone(), patch)
            .await
            .unwrap()
    );
    let fetched = reader.get_async(key).await.unwrap();
    assert!(fetched.is_some());
}

#[test]
fn heartbeat_recreates_externally_deleted_hb_file_and_reader_sees_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let writer = FileRegistry::new(dir.path()).unwrap();

    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 19310);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let maya_key = maya.key();
    writer.register(maya.clone()).unwrap();
    assert!(writer.heartbeat(&maya_key).unwrap());

    let hb_path = heartbeat::heartbeat_path(dir.path(), &maya_key);
    assert!(hb_path.exists());

    // Sub-phase 1: externally unlink the .hb file while writer caches the open FD.
    std::fs::remove_file(&hb_path).unwrap();
    assert!(!hb_path.exists());
    std::thread::sleep(Duration::from_millis(5));
    assert!(writer.heartbeat(&maya_key).unwrap());
    assert!(
        hb_path.exists(),
        "heartbeat must recreate externally deleted .hb file"
    );

    let reader = FileRegistry::new(dir.path()).unwrap();
    let snap = reader.snapshot();
    let observed = snap.iter().find(|entry| entry.key() == maya_key).unwrap();
    assert!(
        !observed.is_stale(Duration::from_secs(30)),
        "reader.snapshot() must observe fresh .hb timestamp after external unlink"
    );

    // Sub-phase 2: re-register stale entry, cache handle, then remove entire heartbeats dir.
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    writer.register(maya).unwrap();
    assert!(writer.heartbeat(&maya_key).unwrap());
    std::fs::remove_dir_all(heartbeat::heartbeat_dir(dir.path())).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    assert!(writer.heartbeat(&maya_key).unwrap());
    assert!(
        hb_path.exists(),
        "heartbeat must recreate heartbeats dir and .hb file when removed externally"
    );

    let reader2 = FileRegistry::new(dir.path()).unwrap();
    let snap2 = reader2.snapshot();
    let observed2 = snap2.iter().find(|entry| entry.key() == maya_key).unwrap();
    assert!(!observed2.is_stale(Duration::from_secs(30)));
}

#[test]
fn heartbeat_detects_externally_replaced_hb_file() {
    let dir = tempfile::tempdir().unwrap();
    let writer = FileRegistry::new(dir.path()).unwrap();

    let mut blender = ServiceEntry::new("blender", "127.0.0.1", 19311);
    blender.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let blender_key = blender.key();
    writer.register(blender).unwrap();
    assert!(writer.heartbeat(&blender_key).unwrap());

    let hb_path = heartbeat::heartbeat_path(dir.path(), &blender_key);
    assert!(hb_path.exists());

    // Unlink and recreate a brand-new .hb file at the same path containing a stale timestamp.
    std::fs::remove_file(&hb_path).unwrap();
    let stale_payload = heartbeat::encode_timestamp(SystemTime::now() - Duration::from_secs(90));
    std::fs::write(&hb_path, stale_payload).unwrap();

    std::thread::sleep(Duration::from_millis(5));
    assert!(writer.heartbeat(&blender_key).unwrap());

    let reader = FileRegistry::new(dir.path()).unwrap();
    let by_get = reader.get(&blender_key).unwrap();
    assert!(
        !by_get.is_stale(Duration::from_secs(30)),
        "writer must detect externally replaced .hb file and update the live path"
    );
    let snap = reader.snapshot();
    let by_snap = snap
        .iter()
        .find(|entry| entry.key() == blender_key)
        .unwrap();
    assert!(!by_snap.is_stale(Duration::from_secs(30)));
}

#[test]
fn concurrent_heartbeat_external_unlink_and_reregister_stress() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let reader = Arc::new(FileRegistry::new(dir.path()).unwrap());

    let dccs = ["maya", "blender", "houdini"];
    let mut keys = Vec::new();
    for (idx, dcc) in dccs.iter().enumerate() {
        let mut entry = ServiceEntry::new(*dcc, "127.0.0.1", 19320 + idx as u16);
        entry.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
        keys.push(entry.key());
        registry.register(entry).unwrap();
    }

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut threads = Vec::new();

    for key in &keys {
        let key = key.clone();
        let reg = Arc::clone(&registry);
        threads.push(std::thread::spawn(move || {
            for _ in 0..80 {
                assert!(reg.heartbeat(&key).unwrap());
                std::thread::yield_now();
            }
        }));
    }

    {
        let dir_path = dir.path().to_path_buf();
        let keys_churn = keys.clone();
        let stop_churn = Arc::clone(&stop);
        threads.push(std::thread::spawn(move || {
            let mut idx = 0usize;
            while !stop_churn.load(Ordering::Relaxed) {
                let key = &keys_churn[idx % keys_churn.len()];
                let _ = std::fs::remove_file(heartbeat::heartbeat_path(&dir_path, key));
                idx += 1;
                std::thread::yield_now();
            }
        }));
    }

    {
        let reg = Arc::clone(&registry);
        let stop_reg = Arc::clone(&stop);
        threads.push(std::thread::spawn(move || {
            let mut iter = 0u32;
            while !stop_reg.load(Ordering::Relaxed) && iter < 20 {
                let entry = ServiceEntry::new("zbrush", "127.0.0.1", 19330);
                let zkey = entry.key();
                reg.register(entry).unwrap();
                let _ = reg.heartbeat(&zkey);
                let _ = reg.deregister(&zkey).unwrap();
                iter += 1;
            }
        }));
    }

    // Wait for heartbeat workers (first 3 threads), then stop churners.
    for t in threads.drain(..3) {
        t.join().unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    for t in threads {
        t.join().unwrap();
    }

    for key in &keys {
        assert!(registry.heartbeat(key).unwrap());
    }
    let final_snap = reader.snapshot();
    assert_eq!(final_snap.len(), 3);
    assert!(
        final_snap
            .iter()
            .all(|entry| !entry.is_stale(Duration::from_secs(10))),
        "all live DCC entries must remain fresh after unlink/reregister stress"
    );
}

#[test]
fn reconcile_unlocked_writer_preserves_unlocked_update_on_hb_refreshed_peer() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 19340);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(60);
    let maya_key = maya.key();
    let blender = ServiceEntry::new("blender", "127.0.0.1", 19341);
    let blender_key = blender.key();

    registry.register(maya).unwrap();
    registry.register(blender).unwrap();

    // Refresh maya via .hb so its in-memory / overlaid timestamp advances while
    // services.json still carries the older timestamp.
    std::thread::sleep(Duration::from_millis(5));
    assert!(registry.heartbeat(&maya_key).unwrap());

    let services_path = registry.registry_file_path();
    let key_for_hook = maya_key.clone();
    set_before_transaction_flush_hook(dir.path(), move || {
        let raw = std::fs::read_to_string(&services_path).unwrap();
        let mut entries: Vec<ServiceEntry> = serde_json::from_str(&raw).unwrap();
        let maya_disk = entries
            .iter_mut()
            .find(|entry| entry.key() == key_for_hook)
            .unwrap();
        maya_disk.scene = Some("shot_042.ma".to_string());
        maya_disk.status = ServiceStatus::Busy;
        maya_disk
            .metadata
            .insert("host_state".to_string(), "rendering".to_string());
        let updated = serde_json::to_string(&entries).unwrap();
        std::fs::write(&services_path, updated).unwrap();
    });

    assert!(
        registry
            .update_status(&blender_key, ServiceStatus::Busy)
            .unwrap()
    );

    let reader = FileRegistry::new(dir.path()).unwrap();
    let observed_maya = reader.get(&maya_key).unwrap();
    assert_eq!(observed_maya.scene.as_deref(), Some("shot_042.ma"));
    assert_eq!(observed_maya.status, ServiceStatus::Busy);
    assert_eq!(
        observed_maya.metadata.get("host_state").map(String::as_str),
        Some("rendering")
    );
    assert!(!observed_maya.is_stale(Duration::from_secs(10)));
    assert_eq!(
        reader.get(&blender_key).unwrap().status,
        ServiceStatus::Busy
    );
}

#[test]
fn reconcile_unlocked_writer_preserves_explicit_reregister_older_heartbeat() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 19350);
    let ps_key = photoshop.key();
    registry.register(photoshop.clone()).unwrap();
    assert!(registry.heartbeat(&ps_key).unwrap());

    let services_path = registry.registry_file_path();
    set_before_transaction_flush_hook(dir.path(), move || {
        let raw = std::fs::read_to_string(&services_path).unwrap();
        let mut entries: Vec<ServiceEntry> = serde_json::from_str(&raw).unwrap();
        entries.push(ServiceEntry::new("houdini", "127.0.0.1", 19351));
        let updated = serde_json::to_string(&entries).unwrap();
        std::fs::write(&services_path, updated).unwrap();
    });

    photoshop.last_heartbeat = SystemTime::now() - Duration::from_secs(90);
    registry.register(photoshop).unwrap();

    let reader = FileRegistry::new(dir.path()).unwrap();
    let all = reader.list_all();
    assert_eq!(all.len(), 2);
    assert!(all.iter().any(|entry| entry.dcc_type == "houdini"));
    let observed_ps = reader.get(&ps_key).unwrap();
    assert!(
        observed_ps.is_stale(Duration::from_secs(30)),
        "explicit older last_heartbeat on re-register must win reconciliation"
    );
}

#[test]
fn future_hb_timestamp_is_clamped_and_live_entry_is_not_stale() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 19411);
    maya.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let maya_key = maya.key();
    registry.register(maya).unwrap();

    // Inject a checksum-valid but far-future `.hb` (simulates clock rollback
    // or a peer with a wrong clock). A fresh reader must not treat the live
    // entry as stale because of it, nor pin it permanently into the future.
    let hb_path = heartbeat::heartbeat_path(dir.path(), &maya_key);
    std::fs::create_dir_all(hb_path.parent().unwrap()).unwrap();
    let far_future = SystemTime::now() + Duration::from_secs(10_000);
    std::fs::write(&hb_path, heartbeat::encode_timestamp(far_future)).unwrap();

    let reader = FileRegistry::new(dir.path()).unwrap();
    let observed = reader.get(&maya_key).unwrap();
    assert!(
        !observed.is_stale(Duration::from_secs(30)),
        "future `.hb` must not make a live entry stale"
    );
    assert!(
        observed.last_heartbeat <= SystemTime::now() + Duration::from_secs(301),
        "future `.hb` timestamp must be clamped to a bounded skew"
    );
}

#[test]
fn heartbeat_self_heals_from_poisoned_future_in_memory_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut blender = ServiceEntry::new("blender", "127.0.0.1", 19412);
    blender.last_heartbeat = SystemTime::now() - Duration::from_secs(120);
    let blender_key = blender.key();
    registry.register(blender.clone()).unwrap();

    // Poison the in-memory timestamp via a far-future `.hb` that an overlay
    // (within the allowed skew window) pulls into memory. Use a value inside
    // the clamp window so it becomes the cached in-memory value.
    let near_future = SystemTime::now() + Duration::from_secs(120);
    let hb_path = heartbeat::heartbeat_path(dir.path(), &blender_key);
    std::fs::create_dir_all(hb_path.parent().unwrap()).unwrap();
    std::fs::write(&hb_path, heartbeat::encode_timestamp(near_future)).unwrap();

    // Pull the future timestamp into the in-memory map and snapshot.
    let _ = registry.snapshot();
    assert!(
        registry
            .services
            .read()
            .get(&blender_key)
            .unwrap()
            .last_heartbeat
            > SystemTime::now(),
        "near-future `.hb` should be overlaid into memory"
    );

    // A real heartbeat must replace the poisoned future value with "now",
    // restoring the ability of subsequent ticks to keep the row fresh.
    assert!(registry.heartbeat(&blender_key).unwrap());
    let healed = registry
        .services
        .read()
        .get(&blender_key)
        .unwrap()
        .last_heartbeat;
    assert!(
        healed <= SystemTime::now() + Duration::from_secs(5),
        "heartbeat must self-heal a future in-memory timestamp to now"
    );
    assert!(
        !registry
            .get(&blender_key)
            .unwrap()
            .is_stale(Duration::from_secs(30)),
        "entry must be fresh after heartbeat self-heal"
    );
}

#[test]
fn same_handle_reload_during_write_transaction_does_not_lose_mutation() {
    // Regression: `read_alive`/`snapshot` on the SAME Arc used to call
    // `force_reload_from_file()` without holding `write_lock`, replacing the
    // in-memory map while a write transaction had an unflushed mutation. The
    // transaction's flush then wrote the stale reloaded baseline and returned
    // success, losing register/patch/deregister/update_status changes.
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    let entry = ServiceEntry::new("maya", "127.0.0.1", 19500);
    let key = entry.key();

    {
        let r = Arc::clone(&registry);
        set_before_transaction_flush_hook(dir.path(), move || {
            // Runs inside the transaction after op() mutated the map but
            // before flush. Simulates another task reading on the same Arc.
            let _ = r.read_alive().unwrap();
            let _ = r.snapshot();
            let _ = r.list_all();
        });
    }

    registry.register(entry).unwrap();

    let reader = FileRegistry::new(dir.path()).unwrap();
    assert!(
        reader.get(&key).is_some(),
        "register must not be lost by a same-handle reload during the write transaction"
    );
}

#[test]
fn same_handle_concurrent_writes_and_reads_never_lose_or_resurrect_entries() {
    // Stress variant: two tasks share ONE Arc<FileRegistry>. One churns
    // register/patch/deregister/update_status; the other loops on the lock-free
    // readers. All mutations must be observable on disk at the end.
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    let mut persistent = ServiceEntry::new("blender", "127.0.0.1", 19501);
    persistent.last_heartbeat = SystemTime::now();
    let persistent_key = persistent.key();
    registry.register(persistent).unwrap();

    let churn = ServiceEntry::new("houdini", "127.0.0.1", 19502);
    let churn_key = churn.key();

    let writer = {
        let reg = Arc::clone(&registry);
        let ck = churn_key.clone();
        let pk = persistent_key.clone();
        let churn_template = churn.clone();
        std::thread::spawn(move || {
            for iter in 0..60u32 {
                reg.register(churn_template.clone()).unwrap();
                let mut patch = HashMap::new();
                patch.insert("tick".to_string(), iter.to_string());
                assert!(reg.update_instance_metadata(&ck, &patch).unwrap());
                registry_debug_status(&reg, &ck);
                assert!(reg.deregister(&ck).unwrap().is_some());
            }
            let mut patch = HashMap::new();
            patch.insert("tick".to_string(), "final".to_string());
            assert!(reg.update_instance_metadata(&pk, &patch).unwrap());
        })
    };

    let reader = {
        let reg = Arc::clone(&registry);
        std::thread::spawn(move || {
            for _ in 0..200 {
                // `snapshot`/`list_all` exercise the `reload_if_stale_checked`
                // path; `read_alive` is covered by the deterministic hook test
                // above (it would prune fresh test entries whose bound port is
                // not actually listening).
                let _ = reg.snapshot();
                let _ = reg.list_all();
            }
        })
    };

    writer.join().unwrap();
    reader.join().unwrap();

    let reader_handle = FileRegistry::new(dir.path()).unwrap();
    let final_entries = reader_handle.list_all();
    let found = final_entries
        .iter()
        .find(|e| e.key() == persistent_key)
        .expect("persistent entry must survive concurrent readers");
    assert_eq!(
        found.metadata.get("tick").map(String::as_str),
        Some("final"),
        "final patch must not be lost by a concurrent same-handle reload"
    );
    assert!(
        !final_entries.iter().any(|e| e.key() == churn_key),
        "deregistered churn entry must not be resurrected by a stale reload"
    );
}

#[cfg(test)]
fn registry_debug_status(registry: &FileRegistry, key: &crate::discovery::types::ServiceKey) {
    // Keep the writer loop honest: the entry must exist right before removal.
    assert!(
        registry.get(key).is_some(),
        "churn entry must be present before deregister"
    );
}
