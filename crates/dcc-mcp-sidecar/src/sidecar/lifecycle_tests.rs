use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use tempfile::TempDir;

use super::{SidecarHeartbeatState, spawn_sidecar_heartbeat};
use crate::sidecar::registry::{
    DISPATCH_STATUS_METADATA_KEY, DISPATCH_STATUS_READY, DISPATCH_STATUS_UNAVAILABLE,
    mark_sidecar_dispatch_ready_async, republish_mcp_listener_values,
};

#[tokio::test(flavor = "current_thread")]
async fn sidecar_heartbeat_keeps_runtime_responsive() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(
        FileRegistry::open_async(registry_dir.path())
            .await
            .expect("registry"),
    );
    let entry = ServiceEntry::new("maya", "127.0.0.1", 55202)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    let key = entry.key();
    registry
        .register_async(entry.clone())
        .await
        .expect("register");

    let hb_handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        SidecarHeartbeatState::new(entry),
        Duration::from_millis(10),
    );
    let before = registry
        .get_async(key.clone())
        .await
        .unwrap()
        .unwrap()
        .last_heartbeat;

    // Sibling async timer must progress smoothly on a single-thread runtime.
    let mut ticks = 0u32;
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(15)).await;
        ticks += 1;
    }
    assert_eq!(ticks, 4);
    hb_handle.abort();

    let after = registry
        .get_async(key)
        .await
        .unwrap()
        .unwrap()
        .last_heartbeat;
    assert!(after > before);
}

#[tokio::test]
async fn sidecar_heartbeat_keeps_registry_row_fresh() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let entry = ServiceEntry::new("3dsmax", "127.0.0.1", 55201).with_pid(std::process::id());
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar row");
    let before = registry.get(&key).expect("registered row").last_heartbeat;

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        SidecarHeartbeatState::new(entry.clone()),
        Duration::from_millis(10),
    );
    tokio::time::sleep(Duration::from_millis(40)).await;
    handle.abort();

    let after = registry.get(&key).expect("heartbeat row").last_heartbeat;
    assert!(
        after > before,
        "sidecar heartbeat must advance while the sidecar process is alive"
    );
}

#[tokio::test]
async fn sidecar_heartbeat_restores_a_row_removed_by_gateway_restart() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar boot row");

    let hb_state = SidecarHeartbeatState::new(entry);
    let addr: std::net::SocketAddr = "127.0.0.1:55202".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    let published = republish_mcp_listener_values(&registry, &key, addr, url.clone(), true)
        .expect("publish live listener");
    hb_state.update_entry(published);

    // Simulate a gateway restart rewriting services.json and dropping the row
    // before the heartbeat task performs its first get_async read.
    registry.deregister(&key).expect("simulate gateway rewrite");

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if registry.get(&key).is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore the missing registry row"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let restored = registry.get(&key).expect("restored sidecar row");
    assert_eq!(restored.dcc_type, "maya");
    assert_eq!(restored.port, 55202);
    assert_eq!(restored.status, ServiceStatus::Available);
    assert_eq!(
        restored.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
    assert_eq!(restored.host_pid, Some(std::process::id()));
}

#[tokio::test]
async fn sidecar_heartbeat_stop_restores_prevents_restore_after_deregister() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let entry = ServiceEntry::new("houdini", "127.0.0.1", 55203)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar row");

    let hb_state = SidecarHeartbeatState::new(entry);
    hb_state.stop_restores();
    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    registry.deregister(&key).expect("deregister on shutdown");

    let _ = tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("heartbeat task should exit after stop_restores");

    assert!(
        registry.get(&key).is_none(),
        "stopped heartbeat must not restore a deregistered sidecar row"
    );
}

#[tokio::test]
async fn sidecar_heartbeat_does_not_revert_ready_entry_from_stale_read() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 55204)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_UNAVAILABLE.to_string(),
    );
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register booting sidecar row");

    let hb_state = SidecarHeartbeatState::new(entry);
    // Simulate the heartbeat capturing generation and reading the non-zero-port
    // Booting/unavailable row right before host-rpc reconnect marks it ready.
    let observed_gen = hb_state.entry_generation();
    let stale_read = registry.get(&key).expect("stale booting row");

    let ready = mark_sidecar_dispatch_ready_async(&registry, &key)
        .await
        .expect("mark sidecar dispatch ready");
    hb_state.update_entry(ready);

    // The stale read finishes after update_entry(Available/ready) and must not
    // revert the cached entry back to Booting/unavailable.
    hb_state.update_entry_from_read(observed_gen, stale_read);
    let cached = hb_state.snapshot_entry();
    assert_eq!(cached.status, ServiceStatus::Available);
    assert_eq!(
        cached
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );

    // Simulate a gateway restart removing the row and verify the heartbeat
    // restores the Available/ready entry rather than the stale Booting row.
    registry.deregister(&key).expect("simulate gateway rewrite");
    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if registry.get(&key).is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore the missing registry row"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let restored = registry.get(&key).expect("restored sidecar row");
    assert_eq!(restored.dcc_type, "blender");
    assert_eq!(restored.port, 55204);
    assert_eq!(restored.status, ServiceStatus::Available);
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
}

#[tokio::test]
async fn sidecar_heartbeat_restores_pending_listener_and_readiness_after_missed_publish() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("unreal", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_UNAVAILABLE.to_string(),
    );
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register booting sidecar row");

    let hb_state = SidecarHeartbeatState::new(entry);
    // Simulate gateway removal before listener publication succeeds.
    registry.deregister(&key).expect("simulate gateway rewrite");

    let addr: std::net::SocketAddr = "127.0.0.1:55205".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    hb_state.record_listener_published(addr, url.clone(), false);
    assert!(
        republish_mcp_listener_values(&registry, &key, addr, url.clone(), false).is_err(),
        "initial listener publish should fail when row is missing"
    );

    // Simulate HostRpc reconnect succeeding while the row is still missing.
    hb_state.record_dispatch_ready();
    assert!(
        mark_sidecar_dispatch_ready_async(&registry, &key)
            .await
            .is_err(),
        "initial dispatch-ready publish should fail when row is missing"
    );

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if registry.get(&key).is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore missing row with pending endpoint and readiness"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let restored = registry.get(&key).expect("restored sidecar row");
    assert_eq!(restored.dcc_type, "unreal");
    assert_eq!(restored.port, 55205);
    assert_eq!(
        restored.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(restored.status, ServiceStatus::Available);
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
}

#[tokio::test]
async fn sidecar_heartbeat_retries_pending_readiness_after_stale_restore() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("godot", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_UNAVAILABLE.to_string(),
    );
    let key = entry.key();
    // Leave the older port-0 Booting/unavailable snapshot in the registry to
    // simulate an in-flight restore committing after publication succeeded.
    registry
        .register(entry.clone())
        .expect("register stale restored row");

    let hb_state = SidecarHeartbeatState::new(entry);
    let addr: std::net::SocketAddr = "127.0.0.1:55206".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    hb_state.record_listener_published(addr, url.clone(), false);
    hb_state.record_dispatch_ready();

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(current) = registry.get(&key)
            && current.port == 55206
            && current.status == ServiceStatus::Available
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not re-publish pending endpoint and readiness over stale row"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let healed = registry.get(&key).expect("healed sidecar row");
    assert_eq!(healed.dcc_type, "godot");
    assert_eq!(healed.port, 55206);
    assert_eq!(
        healed.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(healed.status, ServiceStatus::Available);
    assert_eq!(
        healed
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
}

#[tokio::test]
async fn sidecar_heartbeat_preserves_gateway_and_lease_statuses_after_ready() {
    for (dcc, status) in [
        ("maya", ServiceStatus::Booting),
        ("houdini", ServiceStatus::Unreachable),
        ("photoshop", ServiceStatus::Busy),
    ] {
        let registry_dir = TempDir::new().expect("tempdir");
        let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
        let mut entry = ServiceEntry::new(dcc, "127.0.0.1", 0)
            .with_pid(std::process::id())
            .with_host_pid(std::process::id());
        entry.status = ServiceStatus::Booting;
        let key = entry.key();
        registry.register(entry.clone()).expect("register row");

        let hb_state = SidecarHeartbeatState::new(entry);
        let addr: std::net::SocketAddr = "127.0.0.1:55207".parse().expect("socket addr");
        let url = format!("http://{addr}/mcp");
        hb_state.record_listener_published(addr, url.clone(), true);
        hb_state.record_dispatch_ready();
        let published = republish_mcp_listener_values(&registry, &key, addr, url.clone(), true)
            .expect("publish live listener");
        hb_state.update_entry(published);

        // Simulate gateway health probe or pool lease changing status while
        // keeping `dispatch_status=ready`.
        let patched = registry
            .patch_entry(&key, |row| {
                row.status = status;
                true
            })
            .expect("patch status");
        assert!(patched, "row should exist for status update");

        let handle = spawn_sidecar_heartbeat(
            registry.clone(),
            key.clone(),
            hb_state.clone(),
            Duration::from_millis(10),
        );
        let refresh_deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            if hb_state.snapshot_entry().status == status {
                break;
            }
            assert!(
                tokio::time::Instant::now() < refresh_deadline,
                "cached snapshot should preserve {status:?} for {dcc}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Allow additional ticks to verify the heartbeat does not overwrite it.
        tokio::time::sleep(Duration::from_millis(30)).await;
        handle.abort();

        let current = registry.get(&key).expect("row after heartbeat");
        assert_eq!(
            current.status, status,
            "heartbeat must not overwrite {status:?} written by gateway/lease for {dcc}"
        );
        assert_eq!(
            current
                .metadata
                .get(DISPATCH_STATUS_METADATA_KEY)
                .map(String::as_str),
            Some(DISPATCH_STATUS_READY)
        );
        assert_eq!(
            hb_state.snapshot_entry().status,
            status,
            "cached snapshot should preserve {status:?} for {dcc}"
        );

        // Verify a missing-row restore after status update keeps the same status.
        registry.deregister(&key).expect("simulate row removal");
        let handle = spawn_sidecar_heartbeat(
            registry.clone(),
            key.clone(),
            hb_state,
            Duration::from_millis(10),
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            if registry.get(&key).is_some() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "sidecar heartbeat did not restore missing row for {dcc}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        handle.abort();

        let restored = registry.get(&key).expect("restored row");
        assert_eq!(restored.status, status);
        assert_eq!(
            restored
                .metadata
                .get(DISPATCH_STATUS_METADATA_KEY)
                .map(String::as_str),
            Some(DISPATCH_STATUS_READY)
        );
    }
}

#[tokio::test]
async fn sidecar_listener_retry_does_not_revert_concurrent_dispatch_ready() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_UNAVAILABLE.to_string(),
    );
    let key = entry.key();
    registry.register(entry.clone()).expect("register row");

    let hb_state = SidecarHeartbeatState::new(entry);
    let addr: std::net::SocketAddr = "127.0.0.1:55208".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    hb_state.record_listener_published(addr, url.clone(), false);

    // Heartbeat captures generation before host-rpc reconnect completes.
    let observed_gen = hb_state.entry_generation();
    let stale_listener_write =
        republish_mcp_listener_values(&registry, &key, addr, url.clone(), false)
            .expect("stale listener write");
    assert_eq!(stale_listener_write.status, ServiceStatus::Booting);

    // HostRpc reconnect marks the sidecar ready in the meantime.
    hb_state.record_dispatch_ready();
    let ready = mark_sidecar_dispatch_ready_async(&registry, &key)
        .await
        .expect("mark dispatch ready");
    hb_state.update_entry(ready);

    // The earlier listener retry result must be rejected by generation check.
    assert!(
        !hb_state.update_entry_if_generation(observed_gen, stale_listener_write),
        "stale listener retry must not overwrite newer generation"
    );
    let cached = hb_state.snapshot_entry();
    assert_eq!(cached.status, ServiceStatus::Available);
    assert_eq!(
        cached
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );

    // Even if a stale `dispatch_ready=false` listener republish hits the
    // registry after readiness is published, it must not downgrade the row.
    let after = republish_mcp_listener_values(&registry, &key, addr, url.clone(), false)
        .expect("listener republish after ready");
    assert_eq!(after.status, ServiceStatus::Available);
    assert_eq!(
        after
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
    assert_eq!(after.port, 55208);
    assert_eq!(
        after.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
}

#[tokio::test]
async fn sidecar_heartbeat_restores_row_after_services_json_rewrite() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = ServiceStatus::Booting;
    let instance_id = entry.instance_id;
    let key = entry.key();
    registry.register(entry.clone()).expect("register row");

    let hb_state = SidecarHeartbeatState::new(entry);
    let addr: std::net::SocketAddr = "127.0.0.1:55209".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    hb_state.record_listener_published(addr, url.clone(), true);
    hb_state.record_dispatch_ready();
    let published = republish_mcp_listener_values(&registry, &key, addr, url.clone(), true)
        .expect("publish live listener");
    hb_state.update_entry(published);

    // Simulate a gateway restart rewriting services.json with an empty map.
    // Use a fresh FileRegistry handle to observe the disk state without
    // pre-reloading the sidecar's in-memory cache.
    let services_json = registry_dir.path().join("services.json");
    std::fs::write(&services_json, "{}").expect("rewrite services.json");
    assert!(
        FileRegistry::new(registry_dir.path())
            .expect("fresh reader")
            .get(&key)
            .is_none(),
        "row should be absent on disk immediately after services.json rewrite"
    );

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state.clone(),
        Duration::from_millis(10),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if FileRegistry::new(registry_dir.path())
            .expect("fresh reader")
            .get(&key)
            .is_some()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore row after services.json rewrite"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let restored = FileRegistry::new(registry_dir.path())
        .expect("fresh reader")
        .get(&key)
        .expect("restored row");
    assert_eq!(restored.instance_id, instance_id);
    assert_eq!(restored.port, 55209);
    assert_eq!(
        restored.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(restored.status, ServiceStatus::Available);
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );

    // Stop restores and confirm a subsequent rewrite does not resurrect the row.
    hb_state.stop_restores();
    std::fs::write(&services_json, "{}").expect("rewrite services.json on shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("heartbeat task should exit after stop_restores");
    assert!(
        FileRegistry::new(registry_dir.path())
            .expect("fresh reader")
            .get(&key)
            .is_none(),
        "stopped heartbeat must not resurrect row after shutdown rewrite"
    );
}
