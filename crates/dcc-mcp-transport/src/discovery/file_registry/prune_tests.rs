//! Regression tests for dead-entry pruning and sidecar/host liveness.
//! Kept separate from `file_registry_tests.rs` to respect the test-file size gate.

use super::*;

fn remove_sentinel_for_pid_fallback(registry: &FileRegistry, key: &ServiceKey) {
    registry.sentinel_handles.remove(key);
    if let Some(entry) = registry.services.write().get_mut(key) {
        entry.sentinel_path = None;
    }
}

// Regression test for issue #227: ghost rows from a crashed DCC process must be reaped.
#[test]
fn test_file_registry_prune_dead_pids() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Live entry (auto-populated pid == our own process id).
    let live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let live_key = live.key();
    registry.register(live).unwrap();

    // Ghost entry with a clearly-dead PID.
    // u32::MAX is a reserved sentinel on every OS we target.
    let ghost = ServiceEntry::new("maya", "127.0.0.1", 18813).with_pid(u32::MAX);
    let ghost_key = ghost.key();
    registry.register(ghost).unwrap();
    remove_sentinel_for_pid_fallback(&registry, &ghost_key);

    let pruned = registry.prune_dead_pids().unwrap();
    assert_eq!(pruned, 1, "exactly one ghost entry should be pruned");
    assert!(registry.get(&live_key).is_some(), "live entry must remain");
    assert!(
        registry.get(&ghost_key).is_none(),
        "ghost entry must be removed"
    );
}

#[test]
fn test_file_registry_legacy_pid_does_not_override_live_owner_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812).with_pid(u32::MAX);
    let key = entry.key();
    registry.register(entry).unwrap();

    assert_eq!(registry.prune_dead_entries().unwrap(), 0);
    assert!(registry.get(&key).is_some());
}

#[test]
fn test_file_registry_prunes_legacy_sidecar_dead_watched_host() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("unreal", "127.0.0.1", 18812).with_pid(u32::MAX);
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry
        .metadata
        .insert("sidecar_pid".into(), std::process::id().to_string());
    let key = entry.key();
    registry.register(entry).unwrap();

    assert_eq!(
        registry.prune_dead_entries().unwrap(),
        1,
        "a live legacy sidecar sentinel must not hide its dead watched DCC"
    );
    assert!(registry.get(&key).is_none());
}

#[test]
fn test_file_registry_prunes_dead_bound_hosts_while_owner_sentinels_are_locked() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut unreal = ServiceEntry::new("unreal", "127.0.0.1", 18812);
    unreal.host_pid = Some(u32::MAX);
    let unreal_key = unreal.key();
    registry.register(unreal).unwrap();

    let mut photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 18813);
    photoshop.host_pid = Some(u32::MAX - 1);
    let photoshop_key = photoshop.key();
    registry.register(photoshop).unwrap();

    let standalone = ServiceEntry::new("renderdoc", "127.0.0.1", 18814);
    let standalone_key = standalone.key();
    registry.register(standalone).unwrap();

    assert_eq!(
        registry.prune_dead_entries().unwrap(),
        2,
        "host-bound rows must be evicted even while their service owner is alive"
    );
    assert!(registry.get(&unreal_key).is_none());
    assert!(registry.get(&photoshop_key).is_none());
    assert!(
        registry.get(&standalone_key).is_some(),
        "a standalone service has no external host lifetime to validate"
    );
}

/// Regression for the Windows gateway startup eviction: a live sidecar whose
/// row holds a locked sentinel **and** binds a live DCC host must survive a
/// fresh reader's prune. Before the fix, the liveness probe used a single
/// `sysinfo` process snapshot; when that snapshot failed to enumerate a live
/// pid, the bound host was reported dead and the row was pruned, leaving the
/// running host undiscoverable.
#[test]
fn test_prune_retains_locked_sentinel_with_live_bound_host() {
    let dir = tempfile::tempdir().unwrap();
    let host_pid = std::process::id();

    // The sidecar registers the row and keeps its sentinel lock held, as a
    // live sidecar does while its DCC host is running.
    let sidecar = FileRegistry::new(dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812)
        .with_pid(host_pid)
        .with_host_pid(host_pid);
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    let key = entry.key();
    sidecar.register(entry).unwrap();

    // A fresh reader simulates the gateway starting up and pruning before
    // election. The sentinel lock is held and the host pid is alive, so the
    // row must be kept even though the reader does not own the sentinel.
    let gateway = FileRegistry::new(dir.path()).unwrap();
    let pruned = gateway.prune_dead_entries().unwrap();
    assert_eq!(
        pruned, 0,
        "a locked sentinel with a live bound host must not be pruned"
    );
    assert!(
        gateway.get(&key).is_some(),
        "the live sidecar row must remain discoverable"
    );
}

/// Same as above for a legacy sidecar row that infers its host from metadata
/// instead of an explicit `host_pid` field.
#[test]
fn test_prune_retains_locked_sentinel_with_live_legacy_host() {
    let dir = tempfile::tempdir().unwrap();
    let host_pid = std::process::id();
    let sidecar_pid = host_pid.wrapping_add(1);

    let sidecar = FileRegistry::new(dir.path()).unwrap();
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812).with_pid(host_pid);
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry
        .metadata
        .insert("sidecar_pid".into(), sidecar_pid.to_string());
    let key = entry.key();
    sidecar.register(entry).unwrap();

    let gateway = FileRegistry::new(dir.path()).unwrap();
    assert_eq!(
        gateway.prune_dead_entries().unwrap(),
        0,
        "a live legacy-bound host must not be pruned"
    );
    assert!(gateway.get(&key).is_some());
}

#[cfg(windows)]
#[test]
fn fixture_exit_with_status_259() {
    if std::env::var_os("DCC_MCP_TEST_CHILD_EXIT_259").is_some() {
        std::process::exit(259);
    }
}

#[cfg(windows)]
#[test]
fn test_prune_removes_exited_259_bound_host_while_handle_remains_open() {
    let dir = tempfile::tempdir().unwrap();
    let test_name = format!(
        "{}::fixture_exit_with_status_259",
        module_path!().trim_start_matches("dcc_mcp_transport::")
    );
    let mut host = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test_name])
        .env("DCC_MCP_TEST_CHILD_EXIT_259", "1")
        .spawn()
        .expect("start disposable host");
    let host_pid = host.id();

    let sidecar = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812)
        .with_pid(std::process::id())
        .with_host_pid(host_pid);
    let key = entry.key();
    sidecar.register(entry).unwrap();

    assert_eq!(
        host.wait().expect("wait for disposable host").code(),
        Some(259)
    );
    let reader = FileRegistry::new(dir.path()).unwrap();
    assert_eq!(reader.prune_dead_entries().unwrap(), 1);
    assert!(reader.get(&key).is_none());
    drop(host);
}

#[test]
fn test_reregister_recreates_missing_owned_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("blender", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry.clone()).unwrap();

    let sentinel_path = registry.sentinel_path_for(&key);
    let (_, stale_handle) = registry.sentinel_handles.remove(&key).unwrap();
    stale_handle.unlock().unwrap();
    std::fs::remove_file(&sentinel_path).unwrap();
    registry.sentinel_handles.insert(key.clone(), stale_handle);

    registry.register(entry).unwrap();

    assert!(sentinel_path.exists());
    let reader = FileRegistry::new(dir.path()).unwrap();
    assert_eq!(reader.prune_dead_entries().unwrap(), 0);
    assert!(reader.get(&key).is_some());
}

#[test]
fn test_file_registry_sentinel_prunes_after_owner_drops_lock() {
    let dir = tempfile::tempdir().unwrap();
    let key = {
        let registry = FileRegistry::new(dir.path()).unwrap();
        let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
        let key = entry.key();
        registry.register(entry).unwrap();
        key
    };

    let reader = FileRegistry::new(dir.path()).unwrap();
    let pruned = reader.prune_dead_entries().unwrap();

    assert_eq!(pruned, 1);
    assert!(reader.get(&key).is_none());
}

#[test]
fn test_file_registry_prune_dead_pids_skips_unknown_pid() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Entry with pid explicitly cleared → liveness unknown, must not be pruned.
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    entry.pid = None;
    registry.register(entry).unwrap();

    let pruned = registry.prune_dead_pids().unwrap();
    assert_eq!(pruned, 0);
    assert_eq!(registry.len(), 1);
}

/// Regression for issue #719: a reader `FileRegistry` that never saw
/// another process's writes must still evict that process's ghost
/// rows when it next calls `prune_dead_entries`. Before the
/// `reload_if_stale()` guard at the top of `prune_dead_entries` the
/// reader's in-memory cache stayed empty, so there was nothing to
/// iterate and the ghost survived every sweep.
#[test]
fn test_prune_dead_entries_reloads_before_iterating() {
    let dir = tempfile::tempdir().unwrap();

    // Writer registers a ghost row, then drops — releasing the
    // sentinel lock as a real crashed DCC process would.
    let ghost_key = {
        let writer = FileRegistry::new(dir.path()).unwrap();
        let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
        let key = entry.key();
        writer.register(entry).unwrap();
        key
    };

    // Reader is created AFTER the writer dropped — so `new()` does
    // load_from_file and sees the row, but that's the one code path
    // that already reloads. To prove `prune_dead_entries` itself now
    // reloads, we need a reader that was already alive when the
    // ghost was written.
    let dir2 = tempfile::tempdir().unwrap();
    let early_reader = FileRegistry::new(dir2.path()).unwrap();
    assert!(early_reader.is_empty());

    // Writer appears in the same dir as `early_reader`.
    let ghost_key2 = {
        let writer = FileRegistry::new(dir2.path()).unwrap();
        let entry = ServiceEntry::new("blender", "127.0.0.1", 18813);
        let key = entry.key();
        writer.register(entry).unwrap();
        key
    };

    // Before reload `early_reader` has nothing in memory — a pre-#719
    // prune would iterate an empty map and return 0. The current
    // impl must reload, see the row, notice the sentinel lock is
    // released, and evict it.
    let pruned = early_reader.prune_dead_entries().unwrap();
    assert_eq!(pruned, 1, "early reader must evict the cross-process ghost");
    assert!(early_reader.get(&ghost_key2).is_none());

    // Keep the first-dir ghost_key referenced so the block above is
    // not optimised out under strict lint profiles.
    assert!(!ghost_key.instance_id.is_nil());
}

#[test]
fn test_prune_dead_entries_ignores_cached_mtime_when_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let reader = FileRegistry::new(dir.path()).unwrap();

    let live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    reader.register(live).unwrap();

    {
        let writer = FileRegistry::new(dir.path()).unwrap();
        let ghost = ServiceEntry::new("blender", "127.0.0.1", 18813);
        writer.register(ghost).unwrap();
    }

    let registry_path = reader.registry_file_path();
    let current_mtime = std::fs::metadata(registry_path)
        .unwrap()
        .modified()
        .unwrap();
    *reader.last_mtime.lock().unwrap() = Some(current_mtime);

    let pruned = reader.prune_dead_entries().unwrap();
    assert_eq!(
        pruned, 1,
        "prune must reload even when cached mtime matches the registry file"
    );
}
