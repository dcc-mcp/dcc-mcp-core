//! Unit tests for `FileRegistry`.

use super::membership::membership_delta;
use super::*;
use crate::discovery::types::{
    GATEWAY_SENTINEL_DCC_TYPE, SERVICE_ENTRY_LEGACY_SCHEMA_VERSION, SERVICE_ENTRY_SCHEMA_VERSION,
};
use std::sync::Arc;
use uuid::Uuid;

fn remove_sentinel_for_pid_fallback(registry: &FileRegistry, key: &ServiceKey) {
    registry.sentinel_handles.remove(key);
    if let Some(entry) = registry.services.write().get_mut(key) {
        entry.sentinel_path = None;
    }
}

fn corrupted_registry_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("services.json.corrupted-"))
        })
        .collect();
    paths.sort();
    paths
}

fn temp_registry_file_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tmp."))
        .collect();
    names.sort();
    names
}

#[test]
fn test_membership_delta_ignores_metadata_only_changes() {
    let original = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let mut refreshed = original.clone();
    refreshed.port = 18813;
    refreshed.touch();

    let current = entries_to_map([original]);
    let refreshed = entries_to_map([refreshed]);
    assert_eq!(membership_delta(&current, &refreshed), (0, 0));

    let added = ServiceEntry::new("blender", "127.0.0.1", 9090);
    let expanded = entries_to_map(refreshed.into_values().chain([added]));
    assert_eq!(membership_delta(&current, &expanded), (1, 0));
    assert_eq!(membership_delta(&expanded, &current), (0, 1));
}

#[test]
fn read_alive_read_only_filters_dead_rows_without_rewriting() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join(REGISTRY_LOCK_FILE);
    std::fs::File::create(&lock).unwrap();

    let mut live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    live.pid = Some(std::process::id());
    let mut dead = ServiceEntry::new("blender", "127.0.0.1", 18813);
    dead.pid = Some(u32::MAX);
    let content = serde_json::to_string(&[live, dead]).unwrap();
    std::fs::write(dir.path().join(REGISTRY_FILE), &content).unwrap();

    let (entries, evicted) = FileRegistry::read_alive_read_only(dir.path()).unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].dcc_type, "maya");
    assert_eq!(evicted, 1);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(REGISTRY_FILE)).unwrap(),
        content
    );
    assert!(lock.exists());
}

#[test]
fn read_alive_read_only_respects_owned_sentinel_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    let (entries, evicted) = FileRegistry::read_alive_read_only(dir.path()).unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].key(), key);
    assert_eq!(evicted, 0);
    drop(registry);
}

#[test]
fn read_alive_legacy_tags_live_rows_and_skips_unreadable_dirs() {
    let unreadable = tempfile::tempdir().unwrap();
    std::fs::write(unreadable.path().join(REGISTRY_FILE), "not json").unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let mut live = ServiceEntry::new("nuke", "127.0.0.1", 18820);
    live.pid = Some(std::process::id());
    let mut dead = ServiceEntry::new("blender", "127.0.0.1", 18821);
    dead.pid = Some(u32::MAX);
    std::fs::write(
        legacy.path().join(REGISTRY_FILE),
        serde_json::to_string(&[live, dead]).unwrap(),
    )
    .unwrap();

    let entries = FileRegistry::read_alive_legacy(&[
        unreadable.path().to_path_buf(),
        legacy.path().to_path_buf(),
    ]);

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].dcc_type, "nuke");
    assert_eq!(
        entries[0].extras.get("source_meta"),
        Some(&serde_json::json!({
            "registry": "legacy",
            "registry_dir": legacy.path().display().to_string(),
        }))
    );
}

#[test]
fn test_file_registry_register_and_list() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry1 = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let entry2 = ServiceEntry::new("maya", "127.0.0.1", 18813);
    let entry3 = ServiceEntry::new("blender", "127.0.0.1", 9090);

    registry.register(entry1).unwrap();
    registry.register(entry2).unwrap();
    registry.register(entry3).unwrap();

    assert_eq!(registry.len(), 3);

    let maya_instances = registry.list_instances("maya");
    assert_eq!(maya_instances.len(), 2);

    let blender_instances = registry.list_instances("blender");
    assert_eq!(blender_instances.len(), 1);
}

#[test]
fn force_reload_reads_external_identity_replacement_even_without_mtime_change() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry.clone()).unwrap();

    let mut replacement = entry;
    replacement.host = "192.0.2.55".to_string();
    let path = dir.path().join(REGISTRY_FILE);
    std::fs::write(&path, serde_json::to_string(&[replacement]).unwrap()).unwrap();

    registry.refresh_from_disk().unwrap();
    let rows = registry.list_all();
    let observed = rows.into_iter().find(|row| row.key() == key).unwrap();
    assert_eq!(observed.host, "192.0.2.55");
    assert_eq!(registry.get(&key).unwrap().host, "192.0.2.55");
}

#[test]
fn test_file_registry_recreates_registry_dir_before_write() {
    let dir = tempfile::tempdir().unwrap();
    let registry_dir = dir.path().to_path_buf();
    let registry = FileRegistry::new(&registry_dir).unwrap();
    drop(dir);

    assert!(!registry_dir.exists());

    registry
        .register(ServiceEntry::new("maya", "127.0.0.1", 18812))
        .unwrap();

    assert!(registry.registry_lock_path().exists());
    assert!(registry.registry_file_path().exists());
    assert_eq!(FileRegistry::new(&registry_dir).unwrap().len(), 1);
}

#[test]
fn test_file_registry_deregister() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();
    assert_eq!(registry.len(), 1);

    let removed = registry.deregister(&key).unwrap();
    assert!(removed.is_some());
    assert!(registry.is_empty());
}

#[test]
fn test_file_registry_persistence() {
    let dir = tempfile::tempdir().unwrap();

    let instance_id;
    {
        let registry = FileRegistry::new(dir.path()).unwrap();
        let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
        instance_id = entry.instance_id;
        registry.register(entry).unwrap();
    }

    // Reload from file
    let registry = FileRegistry::new(dir.path()).unwrap();
    assert_eq!(registry.len(), 1);
    let entries = registry.list_instances("maya");
    assert_eq!(entries[0].instance_id, instance_id);
}

#[test]
fn test_file_registry_heartbeat() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    assert!(registry.heartbeat(&key).unwrap());

    // Non-existent key
    let fake_key = ServiceKey {
        dcc_type: "nuke".to_string(),
        instance_id: Uuid::new_v4(),
    };
    assert!(!registry.heartbeat(&fake_key).unwrap());
}

#[test]
fn test_update_status_if_unchanged_rejects_refreshed_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("houdini", "127.0.0.1", 18814);
    let key = entry.key();
    registry.register(entry).unwrap();

    let observed = registry.get(&key).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1));
    assert!(registry.heartbeat(&key).unwrap());

    assert!(
        !registry
            .update_status_if_unchanged(&observed, ServiceStatus::Unreachable)
            .unwrap()
    );
    assert_eq!(registry.get(&key).unwrap().status, ServiceStatus::Available);
}

#[test]
fn test_update_status_if_unchanged_updates_current_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("houdini", "127.0.0.1", 18814);
    let key = entry.key();
    registry.register(entry).unwrap();

    let observed = registry.get(&key).unwrap();
    assert!(
        registry
            .update_status_if_unchanged(&observed, ServiceStatus::Unreachable)
            .unwrap()
    );
    assert_eq!(
        registry.get(&key).unwrap().status,
        ServiceStatus::Unreachable
    );
}

#[test]
fn test_file_registry_update_instance_metadata_merges_and_clears_keys() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    entry.metadata.insert("existing".into(), "kept".into());
    entry.metadata.insert("remove_me".into(), "old".into());
    let key = entry.key();
    registry.register(entry).unwrap();

    let mut metadata = std::collections::HashMap::new();
    metadata.insert("gateway_runtime_mode".into(), "daemon-backed".into());
    metadata.insert("remove_me".into(), "".into());

    assert!(registry.update_instance_metadata(&key, &metadata).unwrap());

    let updated = registry.get(&key).unwrap();
    assert_eq!(
        updated.metadata.get("existing").map(String::as_str),
        Some("kept")
    );
    assert_eq!(
        updated
            .metadata
            .get("gateway_runtime_mode")
            .map(String::as_str),
        Some("daemon-backed")
    );
    assert!(!updated.metadata.contains_key("remove_me"));
}

// Regression test for issue #2500: `ServiceEntry.extras` must have a write
// path that preserves JSON types. Unlike `metadata`, an int stays an int and
// nested containers survive the `services.json` round-trip.
#[test]
fn test_file_registry_update_instance_extras_keeps_json_types() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("auroraview", "127.0.0.1", 18812);
    entry
        .extras
        .insert("host_dcc".into(), serde_json::json!("maya-2024"));
    entry
        .extras
        .insert("remove_me".into(), serde_json::json!(1));
    let key = entry.key();
    registry.register(entry).unwrap();

    let mut extras = std::collections::HashMap::new();
    extras.insert("cdp_port".into(), serde_json::json!(9222));
    extras.insert("url".into(), serde_json::json!("http://localhost:3000"));
    extras.insert("enabled".into(), serde_json::json!(true));
    extras.insert(
        "viewport".into(),
        serde_json::json!({"width": 1920, "scale": 1.5}),
    );
    // Null clears the key, mirroring the empty-string rule for metadata.
    extras.insert("remove_me".into(), serde_json::Value::Null);

    assert!(registry.update_instance_extras(&key, &extras).unwrap());

    let updated = registry.get(&key).unwrap();
    assert_eq!(
        updated.extras.get("cdp_port"),
        Some(&serde_json::json!(9222))
    );
    assert_eq!(
        updated.extras.get("url"),
        Some(&serde_json::json!("http://localhost:3000"))
    );
    assert_eq!(
        updated.extras.get("enabled"),
        Some(&serde_json::json!(true))
    );
    assert_eq!(
        updated.extras.get("viewport"),
        Some(&serde_json::json!({"width": 1920, "scale": 1.5}))
    );
    // Unrelated and pre-existing extras survive the merge.
    assert_eq!(
        updated.extras.get("host_dcc"),
        Some(&serde_json::json!("maya-2024"))
    );
    assert!(!updated.extras.contains_key("remove_me"));
}

// Issue #2500: extras must round-trip through services.json without being
// coerced to strings — that type fidelity is the whole point of the field.
#[test]
fn test_file_registry_extras_round_trip_through_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut entry = ServiceEntry::new("auroraview", "127.0.0.1", 18812);
    entry
        .extras
        .insert("cdp_port".into(), serde_json::json!(9222));
    entry
        .extras
        .insert("nested".into(), serde_json::json!(["a", 1, false]));
    let key = entry.key();

    {
        let registry = FileRegistry::new(dir.path()).unwrap();
        registry.register(entry).unwrap();
    }

    let reloaded = FileRegistry::new(dir.path()).unwrap();
    let stored = reloaded
        .get(&key)
        .expect("entry survives a registry reload");
    assert_eq!(
        stored.extras.get("cdp_port"),
        Some(&serde_json::json!(9222))
    );
    assert_eq!(
        stored.extras.get("nested"),
        Some(&serde_json::json!(["a", 1, false]))
    );
}

#[test]
fn test_file_registry_update_instance_extras_unknown_key_is_noop() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();

    let extras = std::collections::HashMap::new();
    assert!(!registry.update_instance_extras(&key, &extras).unwrap());
}

#[test]
fn test_file_registry_cleanup_stale() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    // Force old heartbeat
    entry.last_heartbeat = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
    registry.register(entry).unwrap();

    let cleaned = registry
        .cleanup_stale(std::time::Duration::from_secs(10))
        .unwrap();
    assert_eq!(cleaned, 1);
    assert!(registry.is_empty());
}

// Regression test for issue #230: cleanup_stale must never evict the gateway sentinel,
// even when its heartbeat appears stale, because that record is the source of truth
// for "who is the gateway" and a live but non-heartbeating sentinel is valid.
#[test]
fn test_file_registry_cleanup_stale_preserves_gateway_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut sentinel = ServiceEntry::new(GATEWAY_SENTINEL_DCC_TYPE, "127.0.0.1", 9765);
    sentinel.last_heartbeat = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    registry.register(sentinel).unwrap();

    let mut stale_instance = ServiceEntry::new("maya", "127.0.0.1", 18812);
    stale_instance.last_heartbeat =
        std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    registry.register(stale_instance).unwrap();

    let cleaned = registry
        .cleanup_stale(std::time::Duration::from_secs(30))
        .unwrap();
    // Only the maya row gets evicted; sentinel survives.
    assert_eq!(cleaned, 1);
    assert_eq!(registry.len(), 1);
    assert_eq!(
        registry.list_instances(GATEWAY_SENTINEL_DCC_TYPE).len(),
        1,
        "gateway sentinel must not be evicted by cleanup_stale"
    );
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

#[test]
fn test_file_registry_multiple_instances_same_dcc() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Register multiple Maya instances — this is the critical fix
    for port in 18812..18815 {
        let entry = ServiceEntry::new("maya", "127.0.0.1", port);
        registry.register(entry).unwrap();
    }

    assert_eq!(registry.len(), 3);
    let maya_instances = registry.list_instances("maya");
    assert_eq!(maya_instances.len(), 3);

    // Each should have a unique port
    let ports: Vec<u16> = maya_instances.iter().map(|e| e.port).collect();
    assert!(ports.contains(&18812));
    assert!(ports.contains(&18813));
    assert!(ports.contains(&18814));
}

#[test]
fn test_file_registry_acquire_and_release_lease() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    let leased = registry
        .acquire_lease(
            "maya",
            None,
            "workflow-1",
            Some("job-1".to_string()),
            Some(Duration::from_secs(60)),
        )
        .unwrap()
        .expect("idle instance should be leased");
    assert_eq!(leased.status, ServiceStatus::Busy);
    assert_eq!(leased.lease_owner.as_deref(), Some("workflow-1"));
    assert_eq!(leased.current_job_id.as_deref(), Some("job-1"));

    assert!(
        registry
            .acquire_lease("maya", None, "workflow-2", None, None)
            .unwrap()
            .is_none(),
        "busy leased instance must not be acquired twice"
    );

    assert!(registry.release_lease(&key, None).unwrap().is_none());
    assert_eq!(
        registry.get(&key).unwrap().lease_owner.as_deref(),
        Some("workflow-1")
    );

    let released = registry
        .release_lease(&key, Some("workflow-1"))
        .unwrap()
        .expect("matching owner can release");
    assert_eq!(released.status, ServiceStatus::Available);
    assert!(released.lease_owner.is_none());
}

#[test]
fn test_file_registry_acquire_clears_expired_lease() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    entry.acquire_lease(
        "old-owner",
        Some("old-job".to_string()),
        Some(SystemTime::now() - Duration::from_secs(1)),
    );
    registry.register(entry).unwrap();

    let leased = registry
        .acquire_lease(
            "maya",
            None,
            "new-owner",
            None,
            Some(Duration::from_secs(60)),
        )
        .unwrap()
        .expect("expired lease should be reusable");

    assert_eq!(leased.status, ServiceStatus::Busy);
    assert_eq!(leased.lease_owner.as_deref(), Some("new-owner"));
    assert!(leased.current_job_id.is_none());
}

#[test]
fn test_file_registry_hot_reload() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Register entry in process A
    let entry_a = ServiceEntry::new("maya", "127.0.0.1", 18812);
    registry.register(entry_a).unwrap();
    assert_eq!(registry.len(), 1);

    // Small sleep to ensure filesystem mtime granularity is observed
    // (on some systems, mtime has 1-second or coarser precision)
    std::thread::sleep(Duration::from_millis(100));

    // Simulate external write by another process: create a new registry instance
    // that writes a new entry to the same file
    {
        let registry_b = FileRegistry::new(dir.path()).unwrap();
        let entry_b = ServiceEntry::new("blender", "127.0.0.1", 8888);
        registry_b.register(entry_b).unwrap();
    }

    // Process A should detect the new entry via hot-reload
    let all = registry.list_all();
    assert_eq!(all.len(), 2, "hot-reload should discover external entry");

    let maya = registry.list_instances("maya");
    assert_eq!(maya.len(), 1);

    let blender = registry.list_instances("blender");
    assert_eq!(blender.len(), 1);
}

#[test]
fn test_file_registry_hot_reload_is_lazy() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Register initial entry
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    registry.register(entry).unwrap();

    // Multiple list_all() calls on unchanged file should all hit fast path
    for _ in 0..5 {
        let _ = registry.list_all();
    }

    // All calls should succeed without error
    assert_eq!(registry.len(), 1);
}

#[test]
fn test_heartbeat_survives_external_write_between_register_and_flush() {
    let dir = tempfile::tempdir().unwrap();
    let registry_a = FileRegistry::new(dir.path()).unwrap();

    let sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 57677);
    let sidecar_key = sidecar.key();
    registry_a.register(sidecar).unwrap();
    let registered_heartbeat = registry_a.get(&sidecar_key).unwrap().last_heartbeat;

    std::thread::sleep(Duration::from_millis(100));

    {
        let registry_b = FileRegistry::new(dir.path()).unwrap();
        let maya = ServiceEntry::new("maya", "127.0.0.1", 50492);
        registry_b.register(maya).unwrap();
    }

    std::thread::sleep(Duration::from_millis(100));
    assert!(registry_a.heartbeat(&sidecar_key).unwrap());

    let reread = FileRegistry::new(dir.path()).unwrap();
    let sidecar_after = reread
        .get(&sidecar_key)
        .expect("sidecar row must survive heartbeat");
    assert!(
        sidecar_after.last_heartbeat > registered_heartbeat,
        "heartbeat must persist the touched timestamp after another registry handle wrote services.json"
    );
    assert_eq!(
        reread.list_instances("maya").len(),
        1,
        "heartbeat flush must preserve rows written by other registry handles"
    );
}

#[test]
fn test_heartbeat_does_not_resurrect_externally_deregistered_row() {
    let dir = tempfile::tempdir().unwrap();
    let registry_a = FileRegistry::new(dir.path()).unwrap();

    let sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 57677);
    let sidecar_key = sidecar.key();
    registry_a.register(sidecar).unwrap();

    let maya_key = {
        let registry_b = FileRegistry::new(dir.path()).unwrap();
        let maya = ServiceEntry::new("maya", "127.0.0.1", 50492);
        let maya_key = maya.key();
        registry_b.register(maya).unwrap();
        registry_a.list_all();
        registry_b.deregister(&maya_key).unwrap();
        maya_key
    };

    assert!(
        registry_a.heartbeat(&sidecar_key).unwrap(),
        "sidecar heartbeat should still succeed"
    );

    let reread = FileRegistry::new(dir.path()).unwrap();
    assert!(
        reread.get(&maya_key).is_none(),
        "heartbeat flush must not resurrect a row removed by another registry handle"
    );
}

#[test]
fn test_write_transaction_times_out_when_in_process_lock_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new_with_lock_policy(
        dir.path(),
        Duration::from_millis(40),
        Duration::from_millis(5),
    )
    .unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    let _held = registry.write_lock.lock().unwrap();
    let started = std::time::Instant::now();
    let err = registry
        .update_status(&key, ServiceStatus::Busy)
        .unwrap_err();

    assert!(
        started.elapsed() < Duration::from_secs(1),
        "bounded write lock wait must not hang the caller"
    );
    assert!(
        err.to_string()
            .contains("timed out waiting for in-process registry mutex"),
        "unexpected error: {err}"
    );
}

#[tokio::test(flavor = "current_thread")]
#[allow(clippy::await_holding_lock)] // Intentional: proves the async writer waits off-runtime.
async fn async_register_keeps_the_runtime_responsive_while_registry_is_contended() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(
        FileRegistry::new_with_lock_policy(
            dir.path(),
            Duration::from_millis(500),
            Duration::from_millis(5),
        )
        .unwrap(),
    );
    let held = registry.write_lock.lock().unwrap();
    let writer = {
        let registry = Arc::clone(&registry);
        tokio::spawn(async move {
            registry
                .register_async(ServiceEntry::new("photoshop", "127.0.0.1", 18814))
                .await
        })
    };

    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(
        !writer.is_finished(),
        "contended registry write should wait on the blocking pool"
    );
    drop(held);
    tokio::time::timeout(Duration::from_secs(1), writer)
        .await
        .expect("writer should finish after the lock is released")
        .expect("blocking task should not panic")
        .expect("registry write should succeed");
}

#[test]
fn test_write_transaction_merges_legacy_unlocked_writer_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 57677);
    let sidecar_key = sidecar.key();
    registry.register(sidecar).unwrap();
    let photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 18080);
    let photoshop_key = photoshop.key();
    registry.register(photoshop).unwrap();

    let legacy = ServiceEntry::new("maya", "127.0.0.1", 50492);
    let legacy_key = legacy.key();
    let legacy_path = dir.path().join("services.json");
    set_before_transaction_flush_hook(dir.path(), move || {
        let content = serde_json::to_string_pretty(&vec![legacy]).unwrap();
        std::fs::write(&legacy_path, content).unwrap();
    });

    assert!(
        registry
            .update_status(&sidecar_key, ServiceStatus::Busy)
            .unwrap(),
        "sidecar status update should still succeed"
    );

    let reread = FileRegistry::new(dir.path()).unwrap();
    let sidecar_after = reread
        .get(&sidecar_key)
        .expect("new writer row must survive legacy unlocked overwrite");
    assert_eq!(
        sidecar_after.status,
        ServiceStatus::Busy,
        "new writer's status update must win for its own row"
    );
    assert!(
        reread.get(&legacy_key).is_some(),
        "legacy unlocked writer row must be merged instead of being lost"
    );
    assert!(
        reread.get(&photoshop_key).is_some(),
        "unchanged baseline rows must survive a legacy stale snapshot"
    );
}

#[test]
fn test_missing_registry_file_during_transaction_clears_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 57677);
    let sidecar_key = sidecar.key();
    registry.register(sidecar).unwrap();
    std::fs::remove_file(registry.registry_file_path()).unwrap();

    assert!(
        !registry.heartbeat(&sidecar_key).unwrap(),
        "deleted services.json is authoritative during a transaction"
    );
    assert!(
        FileRegistry::new(dir.path()).unwrap().is_empty(),
        "missing services.json must not be repopulated from stale memory"
    );
}

#[test]
fn test_register_same_owned_key_reuses_sentinel_lock() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 61142);
    let key = entry.key();
    registry.register(entry.clone()).unwrap();

    std::fs::remove_file(registry.registry_file_path()).unwrap();
    entry.version = Some("5.0.1".to_string());
    registry.register(entry).unwrap();

    let recovered = FileRegistry::new(dir.path())
        .unwrap()
        .get(&key)
        .expect("same process should republish its missing row");
    assert_eq!(recovered.version.as_deref(), Some("5.0.1"));
    assert_eq!(registry.sentinel_handles.len(), 1);
}

#[test]
fn test_empty_registry_file_during_transaction_clears_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 57677);
    let sidecar_key = sidecar.key();
    registry.register(sidecar).unwrap();
    std::fs::write(registry.registry_file_path(), "").unwrap();

    assert!(
        !registry.heartbeat(&sidecar_key).unwrap(),
        "empty services.json is authoritative during a transaction"
    );
    assert!(
        FileRegistry::new(dir.path()).unwrap().is_empty(),
        "empty services.json must not be repopulated from stale memory"
    );
}

#[test]
fn test_zero_padded_registry_file_is_quarantined_and_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(REGISTRY_FILE);
    std::fs::write(&path, vec![0u8; 1466]).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();

    assert!(registry.is_empty());
    assert!(!path.exists());
    let quarantined = corrupted_registry_files(dir.path());
    assert_eq!(quarantined.len(), 1);
    assert_eq!(std::fs::metadata(&quarantined[0]).unwrap().len(), 1466);
    assert!(
        std::fs::read(&quarantined[0])
            .unwrap()
            .iter()
            .all(|byte| *byte == 0)
    );
}

#[test]
fn test_zero_padded_registry_file_with_trailing_newline_is_quarantined() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(REGISTRY_FILE);
    std::fs::write(&path, [0, 0, 0, b'\r', b'\n']).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();

    assert!(registry.is_empty());
    assert!(!path.exists());
    let quarantined = corrupted_registry_files(dir.path());
    assert_eq!(quarantined.len(), 1);
    assert_eq!(
        std::fs::read(&quarantined[0]).unwrap(),
        vec![0, 0, 0, b'\r', b'\n']
    );
}

#[test]
fn test_whitespace_only_registry_file_stays_empty_without_quarantine() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(REGISTRY_FILE);
    std::fs::write(&path, " \r\n\t").unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();

    assert!(registry.is_empty());
    assert!(path.exists());
    assert!(corrupted_registry_files(dir.path()).is_empty());
}

#[test]
fn test_file_registry_update_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    // Initially no scene
    let e = registry.get(&key).unwrap();
    assert!(e.scene.is_none());
    assert!(e.version.is_none());

    // Update scene
    assert!(
        registry
            .update_metadata(&key, Some("my_scene.ma"), None)
            .unwrap()
    );
    let e = registry.get(&key).unwrap();
    assert_eq!(e.scene.as_deref(), Some("my_scene.ma"));
    assert!(e.version.is_none());

    // Update version
    assert!(registry.update_metadata(&key, None, Some("2025")).unwrap());
    let e = registry.get(&key).unwrap();
    assert_eq!(e.scene.as_deref(), Some("my_scene.ma"));
    assert_eq!(e.version.as_deref(), Some("2025"));

    // Update both
    assert!(
        registry
            .update_metadata(&key, Some("other.ma"), Some("2026"))
            .unwrap()
    );
    let e = registry.get(&key).unwrap();
    assert_eq!(e.scene.as_deref(), Some("other.ma"));
    assert_eq!(e.version.as_deref(), Some("2026"));

    // Clear scene with empty string
    assert!(registry.update_metadata(&key, Some(""), None).unwrap());
    let e = registry.get(&key).unwrap();
    assert!(e.scene.is_none());

    // Non-existent key
    let fake_key = ServiceKey {
        dcc_type: "nuke".to_string(),
        instance_id: Uuid::new_v4(),
    };
    assert!(
        !registry
            .update_metadata(&fake_key, Some("x"), None)
            .unwrap()
    );
}

// ── read_alive auto-eviction (issue #523) ─────────────────────────────────

#[test]
fn test_file_registry_update_snapshot_persists_complete_metadata_patch() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let mut entry = ServiceEntry::new("houdini", "127.0.0.1", 18812);
    entry.last_heartbeat = std::time::UNIX_EPOCH;
    entry.metadata.insert("preserved".into(), "yes".into());
    entry.metadata.insert("remove_me".into(), "old".into());
    let key = entry.key();
    registry.register(entry).unwrap();

    let documents = vec!["solar_system.hip".to_string(), String::new()];
    let metadata = std::collections::HashMap::from([
        (
            "gateway_runtime_mode".to_string(),
            "daemon-backed".to_string(),
        ),
        ("remove_me".to_string(), String::new()),
    ]);
    let extras = std::collections::HashMap::from([
        ("cdp_port".to_string(), serde_json::json!(9222)),
        ("remove_me_extra".to_string(), serde_json::Value::Null),
    ]);
    let snapshot = super::super::types::ServiceSnapshot {
        scene: Some("solar_system.hip"),
        version: Some("21.0"),
        documents: Some(&documents),
        display_name: Some("Houdini-Solar"),
        metadata: Some(&metadata),
        extras: Some(&extras),
    };
    let transactions_before = registry
        .committed_write_transactions
        .load(std::sync::atomic::Ordering::Relaxed);

    assert!(registry.update_snapshot(&key, snapshot).unwrap());
    assert_eq!(
        registry
            .committed_write_transactions
            .load(std::sync::atomic::Ordering::Relaxed)
            - transactions_before,
        1,
        "a complete snapshot must commit exactly one registry write transaction"
    );

    let reread = FileRegistry::new(dir.path()).unwrap();
    let updated = reread.get(&key).unwrap();
    assert_eq!(updated.scene.as_deref(), Some("solar_system.hip"));
    assert_eq!(updated.version.as_deref(), Some("21.0"));
    assert_eq!(updated.documents, vec!["solar_system.hip"]);
    assert_eq!(updated.display_name.as_deref(), Some("Houdini-Solar"));
    assert_eq!(
        updated.metadata.get("preserved").map(String::as_str),
        Some("yes")
    );
    assert_eq!(
        updated
            .metadata
            .get("gateway_runtime_mode")
            .map(String::as_str),
        Some("daemon-backed")
    );
    assert!(!updated.metadata.contains_key("remove_me"));
    assert_eq!(
        updated.extras.get("cdp_port"),
        Some(&serde_json::json!(9222)),
        "extras must keep their JSON type through the registry round-trip"
    );
    assert!(!updated.extras.contains_key("remove_me_extra"));
    assert!(updated.last_heartbeat > std::time::UNIX_EPOCH);
}

#[test]
fn test_concurrent_snapshot_writers_preserve_complete_rows() {
    let dir = tempfile::tempdir().unwrap();
    let seed = FileRegistry::new(dir.path()).unwrap();
    let houdini = ServiceEntry::new("houdini", "127.0.0.1", 18812);
    let nuke = ServiceEntry::new("nuke", "127.0.0.1", 18813);
    let houdini_key = houdini.key();
    let nuke_key = nuke.key();
    seed.register(houdini).unwrap();
    seed.register(nuke).unwrap();

    let houdini_registry = FileRegistry::new(dir.path()).unwrap();
    let nuke_registry = FileRegistry::new(dir.path()).unwrap();
    let houdini_thread = std::thread::spawn(move || {
        for frame in 0..25 {
            let scene = format!("solar-{frame}.hip");
            let metadata =
                std::collections::HashMap::from([("frame".to_string(), frame.to_string())]);
            houdini_registry
                .update_snapshot(
                    &houdini_key,
                    super::super::types::ServiceSnapshot {
                        scene: Some(&scene),
                        metadata: Some(&metadata),
                        ..super::super::types::ServiceSnapshot::default()
                    },
                )
                .unwrap();
        }
    });
    let nuke_thread = std::thread::spawn(move || {
        for frame in 0..25 {
            let scene = format!("comp-{frame}.nk");
            let metadata =
                std::collections::HashMap::from([("frame".to_string(), frame.to_string())]);
            nuke_registry
                .update_snapshot(
                    &nuke_key,
                    super::super::types::ServiceSnapshot {
                        scene: Some(&scene),
                        metadata: Some(&metadata),
                        ..super::super::types::ServiceSnapshot::default()
                    },
                )
                .unwrap();
        }
    });
    houdini_thread.join().unwrap();
    nuke_thread.join().unwrap();

    let reread = FileRegistry::new(dir.path()).unwrap();
    let houdini = reread.list_instances("houdini").pop().unwrap();
    let nuke = reread.list_instances("nuke").pop().unwrap();
    assert_eq!(houdini.scene.as_deref(), Some("solar-24.hip"));
    assert_eq!(
        houdini.metadata.get("frame").map(String::as_str),
        Some("24")
    );
    assert_eq!(nuke.scene.as_deref(), Some("comp-24.nk"));
    assert_eq!(nuke.metadata.get("frame").map(String::as_str), Some("24"));
}

#[test]
fn test_read_alive_evicts_ghost_and_returns_live() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    // Live entry (auto-populated pid == our own process id).
    let live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let live_key = live.key();
    registry.register(live).unwrap();

    // Ghost entry with a clearly-dead PID.
    let ghost = ServiceEntry::new("maya", "127.0.0.1", 18813).with_pid(u32::MAX);
    let ghost_key = ghost.key();
    registry.register(ghost).unwrap();
    remove_sentinel_for_pid_fallback(&registry, &ghost_key);

    let (entries, evicted) = registry.read_alive().unwrap();
    assert_eq!(evicted, 1, "exactly one ghost row must be evicted");
    assert_eq!(entries.len(), 1, "only the live row must remain");
    assert!(registry.get(&live_key).is_some());
    assert!(registry.get(&ghost_key).is_none());
}

#[test]
fn test_read_alive_returns_zero_evicted_when_all_live() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let entry_a = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let entry_b = ServiceEntry::new("blender", "127.0.0.1", 9090);
    registry.register(entry_a).unwrap();
    registry.register(entry_b).unwrap();

    let (entries, evicted) = registry.read_alive().unwrap();
    assert_eq!(evicted, 0);
    assert_eq!(entries.len(), 2);
}

#[test]
fn test_read_alive_idempotent_after_first_call() {
    // Once a ghost has been evicted, subsequent read_alive calls report
    // evicted == 0 and the file rewrite is not repeated.
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    registry.register(live).unwrap();
    let ghost = ServiceEntry::new("maya", "127.0.0.1", 18813).with_pid(u32::MAX);
    let ghost_key = ghost.key();
    registry.register(ghost).unwrap();
    remove_sentinel_for_pid_fallback(&registry, &ghost_key);

    let (_, evicted_first) = registry.read_alive().unwrap();
    assert_eq!(evicted_first, 1);
    let (entries, evicted_second) = registry.read_alive().unwrap();
    assert_eq!(evicted_second, 0);
    assert_eq!(entries.len(), 1);
}

#[test]
fn test_read_alive_with_log_returns_same_result() {
    // The logging variant must behave identically apart from emitting a
    // warn on the threshold cross — verify the data path here, leave the
    // log assertion to a manual smoke (tracing-test would be a heavy dep).
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let live = ServiceEntry::new("maya", "127.0.0.1", 18812);
    registry.register(live).unwrap();
    let ghost = ServiceEntry::new("maya", "127.0.0.1", 18813).with_pid(u32::MAX);
    let ghost_key = ghost.key();
    registry.register(ghost).unwrap();
    remove_sentinel_for_pid_fallback(&registry, &ghost_key);

    // Threshold larger than the eviction count → no warn, but counts match.
    let (entries, evicted) = registry.read_alive_with_log(100).unwrap();
    assert_eq!(evicted, 1);
    assert_eq!(entries.len(), 1);
}

#[test]
fn test_read_alive_handles_multiple_ghosts_for_dcc_maya_126() {
    // Reproduces dcc-mcp/dcc-mcp-maya#126: gateway sees N stale instances
    // because Maya crashed N times without cleanup. read_alive should
    // evict them all in a single sweep.
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    for port in 18812..18812 + 5 {
        let ghost = ServiceEntry::new("maya", "127.0.0.1", port).with_pid(u32::MAX - port as u32);
        let ghost_key = ghost.key();
        registry.register(ghost).unwrap();
        remove_sentinel_for_pid_fallback(&registry, &ghost_key);
    }
    let live = ServiceEntry::new("maya", "127.0.0.1", 19000);
    registry.register(live).unwrap();

    let (entries, evicted) = registry.read_alive().unwrap();
    assert_eq!(evicted, 5);
    assert_eq!(entries.len(), 1);
}

/// Regression for the #560 follow-up: two threads heartbeating different
/// `ServiceEntry` rows at the same time must both succeed and the resulting
/// `services.json` must contain *both* entries, not just one.
///
/// One broken #554-era implementation opened a shared lock file with
/// `share_mode(0)` (exclusive) — concurrent writers would fail the lock open
/// with `PermissionDenied` and silently drop their entry, which manifested as
/// the gateway facade only seeing one of two backends in
/// `tests/test_gateway_facade_aggregation.py` on Windows. The current path
/// uses a shared `services.lock` with bounded try-lock/backoff.
///
/// # Known low-frequency flake — status as of 2026-10
///
/// This test has failed 4 times in CI, all on Windows: 2026-08-17, 2026-09-07,
/// and twice on 2026-09-21. No commit has ever fixed it, and it has not been
/// seen since 2026-09-21. "Not reproduced" is not "fixed", so the current
/// standing is **known low-frequency flake**, not resolved.
///
/// What has been ruled out, so it is not re-investigated from scratch:
///
/// * The write path is correct. `with_write_transaction` takes the in-process
///   mutex *and* the registry file lock, rolls the in-memory map and the
///   sentinel set back on any failure, and bounds its wait
///   (`DCC_MCP_REGISTRY_LOCK_TIMEOUT_MS`, default 2000 ms, 10 ms backoff).
/// * Under deliberate contention it passes: 2-core affinity with 40 spinning
///   processes, 10/10 runs. The full file_registry suite is 62/62.
/// * The historical `share_mode(0)` defect is gone; nothing in the current
///   lock acquisition opens exclusively.
///
/// So the remaining hypothesis is environmental on Windows runners —
/// lock-file acquisition losing its wait budget to scheduler or filesystem
/// latency — which is why the assertions below now report *which* step and
/// *which* iteration failed instead of a bare `unwrap()` panic.
///
/// ## Triage recipe for the next occurrence
///
/// 1. Read the panic: "heartbeat i/50 failed" plus the error text. The error
///    names the step — `in-process registry mutex` or `registry lock file`.
/// 2. If it names a lock, it is contention; the fix belongs in the timeout /
///    backoff policy, not in this test. Capture `waited_ms` from the
///    `FileRegistry write transaction timed out waiting for lock` warn.
/// 3. If the heartbeat loop passed and the post-run assertion failed
///    instead, an entry really was dropped — that is the #554 regression
///    again, and the on-disk dump in the assertion is the evidence.
#[test]
fn test_concurrent_heartbeat_does_not_drop_entries() {
    use std::sync::Arc;
    use std::thread;

    const HEARTBEATS: usize = 50;

    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());

    // Pre-register both rows so each thread only heartbeats (the path that
    // hammered `flush_to_file` in production).
    let maya = ServiceEntry::new("maya", "127.0.0.1", 18900);
    let blender = ServiceEntry::new("blender", "127.0.0.1", 18901);
    let maya_key = maya.key();
    let blender_key = blender.key();
    registry.register(maya).unwrap();
    registry.register(blender).unwrap();

    let r1 = Arc::clone(&registry);
    let r2 = Arc::clone(&registry);
    let t1 = thread::spawn(move || {
        for i in 0..HEARTBEATS {
            r1.heartbeat(&maya_key).unwrap_or_else(|err| {
                panic!(
                    "thread A (maya) heartbeat {}/{HEARTBEATS} failed: {err} \
                     — a lock error is contention, not a dropped entry",
                    i + 1
                )
            });
        }
    });
    let t2 = thread::spawn(move || {
        for i in 0..HEARTBEATS {
            r2.heartbeat(&blender_key).unwrap_or_else(|err| {
                panic!(
                    "thread B (blender) heartbeat {}/{HEARTBEATS} failed: {err} \
                     — a lock error is contention, not a dropped entry",
                    i + 1
                )
            });
        }
    });
    t1.join().unwrap();
    t2.join().unwrap();

    // Re-load from disk in a second registry to verify both entries
    // survived every flush, not just the in-memory snapshot.
    let reread = FileRegistry::new(dir.path()).unwrap();
    let dccs: std::collections::HashSet<_> =
        reread.list_all().into_iter().map(|e| e.dcc_type).collect();
    assert!(
        dccs.contains("maya"),
        "maya entry lost in concurrent heartbeat; on disk: {dccs:?}"
    );
    assert!(
        dccs.contains("blender"),
        "blender entry lost in concurrent heartbeat; on disk: {dccs:?}"
    );
}

/// Regression test for issue #853 — `write_atomic` must produce exactly one
/// stable temp filename (`.tmp.<pid>.services.json`) across multiple
/// concurrent flushes within the same process, rather than a fresh
/// `(pid, tid, seq)` path per write.
///
/// The test verifies the invariant by:
/// 1. Running N concurrent heartbeat threads, each flushing several times.
/// 2. Scanning the registry directory for `.tmp.*` files after the flushes.
/// 3. Asserting that no file whose name contains a thread-id or sequence
///    number fragment ever appears on disk.
#[test]
fn test_write_atomic_stable_temp_filename() {
    let dir = tempfile::tempdir().unwrap();
    let registry = std::sync::Arc::new(
        FileRegistry::new_with_lock_policy(
            dir.path(),
            Duration::from_secs(10),
            Duration::from_millis(5),
        )
        .unwrap(),
    );

    // Register an entry so there is something to flush.
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 7001);
    entry.instance_id = Uuid::new_v4();
    let key = entry.key();
    registry.register(entry).unwrap();

    // Spawn N threads that flush concurrently.
    const THREADS: usize = 4;
    const FLUSHES_PER_THREAD: usize = 8;
    let mut handles = Vec::with_capacity(THREADS);
    for _ in 0..THREADS {
        let r = std::sync::Arc::clone(&registry);
        let k = key.clone();
        handles.push(std::thread::spawn(move || {
            for idx in 0..FLUSHES_PER_THREAD {
                let status = if idx % 2 == 0 {
                    ServiceStatus::Busy
                } else {
                    ServiceStatus::Available
                };
                r.update_status(&k, status).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    // After all flushes, the registry dir must contain at most one
    // `.tmp.*` file (the stable one), and if it exists its name must
    // match exactly `.tmp.<pid>.services.json`.
    let pid = std::process::id();
    let stable_name = format!(".tmp.{pid}.services.json");
    let tmp_files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tmp."))
        .collect();

    for name in &tmp_files {
        assert_eq!(
            name, &stable_name,
            "unexpected temp filename found — expected only '{stable_name}', got '{name}'"
        );
    }
    // The stable file is usually renamed away; it is acceptable (but not
    // required) for it to be absent after all flushes complete.
}

#[test]
fn test_write_atomic_sync_failure_does_not_replace_registry_and_cleans_temp() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();

    let maya = ServiceEntry::new("maya", "127.0.0.1", 7001);
    let maya_key = maya.key();
    registry.register(maya).unwrap();

    let registry_path = dir.path().join(REGISTRY_FILE);
    let baseline = std::fs::read_to_string(&registry_path).unwrap();
    assert!(baseline.contains("maya"));

    set_before_temp_sync_hook(dir.path(), |temp_path| {
        let temp_content = std::fs::read_to_string(temp_path).unwrap();
        assert!(
            temp_content.contains("photoshop"),
            "temp file should contain the new snapshot before fsync"
        );
        Err(std::io::Error::other("simulated crash before fsync"))
    });

    let photoshop = ServiceEntry::new("photoshop", "127.0.0.1", 7002);
    let photoshop_key = photoshop.key();
    let err = registry.register(photoshop).unwrap_err();
    let err = err.to_string();
    assert!(err.contains("failed to sync temp file"), "{err}");
    assert!(err.contains("simulated crash before fsync"), "{err}");

    assert_eq!(
        std::fs::read_to_string(&registry_path).unwrap(),
        baseline,
        "a failed temp-file fsync must not replace the last durable services.json"
    );
    assert!(registry.get(&maya_key).is_some());
    assert!(
        registry.get(&photoshop_key).is_none(),
        "a failed write must roll back the current registry handle"
    );
    assert!(
        registry
            .list_all()
            .into_iter()
            .all(|entry| entry.key() != photoshop_key),
        "the failed write must not leak into list_all on the current handle"
    );
    assert!(
        !registry.heartbeat(&photoshop_key).unwrap(),
        "heartbeat must not re-persist an entry from the failed transaction"
    );
    assert!(
        !registry.sentinel_handles.contains_key(&photoshop_key),
        "failed register must not retain ownership of the new sentinel"
    );
    assert!(
        temp_registry_file_names(dir.path()).is_empty(),
        "failed fsync should clean up the stable temp file"
    );

    let reread = FileRegistry::new(dir.path()).unwrap();
    assert!(reread.get(&maya_key).is_some());
    assert!(
        reread.get(&photoshop_key).is_none(),
        "the failed write must not leak into the durable registry"
    );
}

/// Corrupted registry file is quarantined and the registry starts empty
/// instead of returning an error that crashes the gateway at startup.
#[test]
fn test_corrupted_registry_file_is_quarantined_and_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let services_json = dir.path().join("services.json");

    // Write garbage that is valid JSON but not a valid ServiceEntry array
    std::fs::write(&services_json, r#"{"garbage": true}"#).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();
    assert!(
        registry.is_empty(),
        "registry must start empty on parse failure"
    );

    // Corrupted file must be moved aside
    let corrupt_files = corrupted_registry_files(dir.path());
    assert_eq!(
        corrupt_files.len(),
        1,
        "garbage file must be quarantined as corrupted, found: {corrupt_files:?}"
    );
    assert!(
        !services_json.exists(),
        "original corrupted file must be renamed away"
    );
}

/// A registry file with malformed JSON (incomplete write) is quarantined
/// and the registry starts empty.
#[test]
fn test_malformed_json_registry_file_is_quarantined() {
    let dir = tempfile::tempdir().unwrap();
    let services_json = dir.path().join("services.json");

    // Write truncated JSON (simulates crash during write)
    std::fs::write(&services_json, r#"[{"dcc_type": "maya", "inst"#).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();
    assert!(
        registry.is_empty(),
        "registry must start empty on malformed JSON"
    );

    let corrupt_files = corrupted_registry_files(dir.path());
    assert_eq!(corrupt_files.len(), 1);
    assert!(!services_json.exists());
}

#[test]
fn test_future_registry_schema_is_rejected_without_quarantine_or_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let services_json = dir.path().join(REGISTRY_FILE);
    let future_version = u64::from(SERVICE_ENTRY_SCHEMA_VERSION) + 1;
    let content = serde_json::json!([{
        "schema_version": future_version,
        "dcc_type": "photoshop",
        "instance_id": "ab7e8a1b-2c3d-4e5f-6789-abcdef012345",
        "host": "127.0.0.1",
        "port": 18813,
        "registered_at": 1_714_567_678,
        "last_heartbeat": 1_714_567_678,
    }]);
    let original = serde_json::to_string_pretty(&content).unwrap();
    std::fs::write(&services_json, &original).unwrap();

    let error = FileRegistry::new(dir.path())
        .err()
        .expect("future schema must be rejected");

    assert!(matches!(
        error,
        TransportError::UnsupportedServiceEntrySchemaVersion {
            received,
            supported: SERVICE_ENTRY_SCHEMA_VERSION,
        } if received == future_version
    ));
    assert_eq!(std::fs::read_to_string(&services_json).unwrap(), original);
    assert!(corrupted_registry_files(dir.path()).is_empty());
}

#[test]
fn test_existing_registry_cannot_overwrite_future_schema_during_heartbeat() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let entry = ServiceEntry::new("maya", "127.0.0.1", 18812);
    let key = entry.key();
    registry.register(entry).unwrap();

    let services_json = registry.registry_file_path();
    let future_version = u64::from(SERVICE_ENTRY_SCHEMA_VERSION) + 1;
    let content = serde_json::json!([{
        "schema_version": future_version,
        "dcc_type": "photoshop",
        "instance_id": "ab7e8a1b-2c3d-4e5f-6789-abcdef012345",
        "host": "127.0.0.1",
        "port": 18813,
        "registered_at": 1_714_567_678,
        "last_heartbeat": 1_714_567_678,
    }]);
    let original = serde_json::to_string_pretty(&content).unwrap();
    std::fs::write(&services_json, &original).unwrap();

    let error = registry
        .heartbeat(&key)
        .expect_err("heartbeat must not overwrite a future registry schema");

    assert!(matches!(
        error,
        TransportError::UnsupportedServiceEntrySchemaVersion {
            received,
            supported: SERVICE_ENTRY_SCHEMA_VERSION,
        } if received == future_version
    ));
    assert_eq!(std::fs::read_to_string(&services_json).unwrap(), original);
    assert!(corrupted_registry_files(dir.path()).is_empty());
}

#[test]
fn test_register_rejects_future_service_entry_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::new(dir.path()).unwrap();
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 18814);
    entry.schema_version = SERVICE_ENTRY_SCHEMA_VERSION + 1;

    let error = registry
        .register(entry)
        .expect_err("future schema must not be registered");

    assert!(matches!(
        error,
        TransportError::UnsupportedServiceEntrySchemaVersion {
            received: 2,
            supported: SERVICE_ENTRY_SCHEMA_VERSION,
        }
    ));
    assert!(registry.is_empty());
    assert!(!registry.registry_file_path().exists());
}

/// A registry file with float Unix timestamps (Python-written format)
/// must parse successfully.
#[test]
fn test_float_timestamp_registry_file_parses() {
    let dir = tempfile::tempdir().unwrap();
    let services_json = dir.path().join("services.json");

    let content = serde_json::json!([{
        "dcc_type": "maya",
        "instance_id": "ab7e8a1b-2c3d-4e5f-6789-abcdef012345",
        "host": "127.0.0.1",
        "port": 18812,
        "registered_at": 1712345678.123456,
        "last_heartbeat": 1712345678.654321,
    }]);
    std::fs::write(&services_json, serde_json::to_string(&content).unwrap()).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();
    assert_eq!(
        registry.len(),
        1,
        "registry must load float-timestamp entries"
    );

    let key = ServiceKey {
        dcc_type: "maya".to_string(),
        instance_id: Uuid::parse_str("ab7e8a1b-2c3d-4e5f-6789-abcdef012345").unwrap(),
    };
    let entry = registry.get(&key).expect("entry must be present");
    let got_secs = entry
        .registered_at
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(got_secs, 1712345678);
}

/// Python gateway guardians before the typed sentinel migration wrote a
/// reduced ``__gateway__`` row alongside valid Rust entries. One legacy row
/// must not make every live DCC disappear from the registry.
#[test]
fn test_legacy_python_gateway_sentinel_preserves_live_entries() {
    let dir = tempfile::tempdir().unwrap();
    let services_json = dir.path().join(REGISTRY_FILE);

    let live = ServiceEntry::new("houdini", "127.0.0.1", 9887);
    let live_key = live.key();
    let content = serde_json::json!([
        live,
        {
            "dcc_type": GATEWAY_SENTINEL_DCC_TYPE,
            "host": "127.0.0.1",
            "port": 9765,
            "version": "0.19.13",
            "last_heartbeat": 1_714_567_678.25,
            "adapter_dcc": "blender"
        }
    ]);
    std::fs::write(&services_json, serde_json::to_string(&content).unwrap()).unwrap();

    let registry = FileRegistry::new(dir.path()).unwrap();

    assert!(
        registry.get(&live_key).is_some(),
        "one legacy gateway row must not erase a valid live DCC row"
    );
    let sentinels = registry.list_instances(GATEWAY_SENTINEL_DCC_TYPE);
    assert_eq!(sentinels.len(), 1);
    assert_eq!(
        sentinels[0].schema_version,
        SERVICE_ENTRY_LEGACY_SCHEMA_VERSION
    );
    assert_eq!(
        sentinels[0]
            .last_heartbeat
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        1_714_567_678,
        "compatibility parsing must not refresh an expired sentinel"
    );
    assert!(corrupted_registry_files(dir.path()).is_empty());
}

#[test]
fn read_only_handle_can_probe_shared_registry_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("services.lock");
    let owner = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    FileExt::lock(&owner).unwrap();
    let reader = OpenOptions::new().read(true).open(&path).unwrap();
    assert!(matches!(
        FileExt::try_lock_shared(&reader),
        Err(TryLockError::WouldBlock)
    ));
    drop(owner);
    FileExt::try_lock_shared(&reader).unwrap();
    FileExt::unlock(&reader).unwrap();
}
