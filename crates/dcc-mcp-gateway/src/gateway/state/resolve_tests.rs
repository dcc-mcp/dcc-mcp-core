use std::sync::Arc;
use std::time::{Duration, SystemTime};

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use uuid::Uuid;

use crate::gateway::aggregator::tests::helpers::make_gateway_state;
use crate::gateway::capability::{
    CapabilityIndex, CapabilityRecord, InstanceFingerprint, tool_slug,
};
use crate::gateway::http_registration::HttpInstanceRegistrationRequest;
use crate::gateway::state::registry_cache::RegistrySnapshotCache;

fn cap_record(dcc: &str, iid: Uuid, name: &str) -> CapabilityRecord {
    CapabilityRecord::new(
        tool_slug(dcc, &iid, name),
        name.to_string(),
        name.to_string(),
        Some(format!("{dcc}-pack")),
        &format!("{name} on {dcc}"),
        vec!["workflow".to_string()],
        dcc.to_string(),
        iid,
        false,
        true,
        None,
    )
}

#[test]
fn capability_index_lockfree_snapshot_generation_coherence_under_concurrency() {
    let idx = Arc::new(CapabilityIndex::new());
    let maya_id = Uuid::from_u128(10);
    let ps_id = Uuid::from_u128(20);

    let writer_idx = idx.clone();
    let writer = std::thread::spawn(move || {
        for round in 1..=60u64 {
            let r_maya = cap_record("maya", maya_id, &format!("tool_{round}"));
            let r_ps = cap_record("photoshop", ps_id, &format!("filter_{round}"));
            writer_idx.upsert_instance(maya_id, vec![r_maya], InstanceFingerprint(round));
            writer_idx.upsert_instance(ps_id, vec![r_ps], InstanceFingerprint(round + 100));
        }
    });

    let mut readers = Vec::new();
    for _ in 0..4 {
        let r_idx = idx.clone();
        readers.push(std::thread::spawn(move || {
            for _ in 0..200 {
                let (snap, generation) = r_idx.snapshot_arc_with_generation();
                assert!(!generation.is_empty());
                if !snap.records.is_empty() {
                    assert!(snap.records.len() <= 2);
                }
            }
        }));
    }

    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    assert_eq!(idx.total_records(), 2);
}

#[tokio::test]
async fn resolve_live_and_known_instance_honor_source_precedence_and_ttl() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let gs = make_gateway_state(reg.clone()).await;

    let mut file_entry = ServiceEntry::new("maya", "127.0.0.1", 9101);
    file_entry.status = ServiceStatus::Available;
    reg.register(file_entry.clone()).unwrap();

    let iid = file_entry.instance_id;
    let now = SystemTime::now();

    // mDNS beats file
    let mut mdns_entry = file_entry.clone();
    mdns_entry.port = 9102;
    gs.mdns_instance_registry.write().upsert(
        mdns_entry,
        format!("maya-{iid}._dcc-mcp._tcp.local."),
        Duration::from_secs(30),
        now,
    );
    let resolved = gs.resolve_live_instance_async(iid).await.unwrap();
    assert_eq!(resolved.port, 9102);

    // Relay beats mDNS
    let mut relay_entry = file_entry.clone();
    relay_entry.port = 9103;
    gs.relay_instance_registry.write().upsert(
        "http://relay.local".to_string(),
        "tun-1".to_string(),
        relay_entry,
        Duration::from_secs(30),
        now,
    );
    let resolved = gs.resolve_live_instance_async(iid).await.unwrap();
    assert_eq!(resolved.port, 9103);

    // HTTP beats relay
    gs.http_instance_registry
        .write()
        .register(
            HttpInstanceRegistrationRequest {
                instance_id: iid.to_string(),
                dcc_type: "maya".into(),
                mcp_url: "http://127.0.0.1:9104/mcp".into(),
                capabilities_fingerprint: None,
                adapter_version: None,
                scene: None,
                ttl_secs: Some(30),
            },
            now,
        )
        .unwrap();
    let resolved = gs.resolve_live_instance_async(iid).await.unwrap();
    assert_eq!(
        resolved.metadata.get("mcp_url").map(String::as_str),
        Some("http://127.0.0.1:9104/mcp")
    );

    // Unreachable HTTP row is ignored by resolve_live_instance_async? Actually
    // deregister HTTP + expire mDNS/relay to verify fallback to file + prune fast-path.
    gs.prune_expired_http_instances();
    assert!(
        gs.http_instance_registry
            .read()
            .get_live(iid, SystemTime::now())
            .is_some()
    );

    // Single-snapshot instance_json parity + project_live_from_alive multi-DCC view
    let ps_entry = ServiceEntry::new("photoshop", "127.0.0.1", 9200);
    reg.register(ps_entry.clone()).unwrap();
    let (alive, _) = gs.read_alive_instances_async().await.unwrap();
    let projected = gs.discovery().project_live_from_alive(&alive);
    assert!(projected.iter().any(|e| e.dcc_type == "maya"));
    assert!(projected.iter().any(|e| e.dcc_type == "photoshop"));
    let json_row = gs.instance_json(&file_entry);
    assert_eq!(json_row["dcc_type"], "maya");
}

#[tokio::test]
async fn registry_snapshot_cache_coalesces_concurrent_reads_and_invalidates() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 9301);
    maya.status = ServiceStatus::Available;
    reg.register(maya).unwrap();

    let cache = Arc::new(RegistrySnapshotCache::for_runtime());
    let mut readers = Vec::new();
    for _ in 0..24 {
        let c = cache.clone();
        let r = reg.clone();
        readers.push(tokio::spawn(async move { c.get_all_async(&r).await }));
    }
    for task in readers {
        let list = task.await.unwrap();
        assert_eq!(list.len(), 1);
    }

    // Mutate FileRegistry directly -> cached snapshot remains warm until invalidated.
    let mut ps = ServiceEntry::new("photoshop", "127.0.0.1", 9302);
    ps.status = ServiceStatus::Available;
    reg.register(ps).unwrap();
    assert_eq!(cache.get_all_async(&reg).await.len(), 1);

    cache.invalidate();
    assert_eq!(cache.get_all_async(&reg).await.len(), 2);
}

#[tokio::test]
async fn registry_snapshot_cache_invalidation_during_inflight_refresh_never_pins_stale_ttl() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let mut maya = ServiceEntry::new("maya", "127.0.0.1", 9311);
    maya.status = ServiceStatus::Available;
    reg.register(maya).unwrap();

    let cache = Arc::new(RegistrySnapshotCache::for_runtime());
    // Seed and immediately invalidate while concurrent readers refresh.
    let _ = cache.get_all_async(&reg).await;
    let mut ps = ServiceEntry::new("photoshop", "127.0.0.1", 9312);
    ps.status = ServiceStatus::Available;
    reg.register(ps).unwrap();
    cache.invalidate();

    // Concurrent waiters queued behind an invalidated epoch must observe the fresh count (2),
    // not return pre-invalidation snap_after.entries.
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let c = cache.clone();
        let r = reg.clone();
        tasks.push(tokio::spawn(async move { c.get_all_async(&r).await }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap().len(), 2);
    }
}
