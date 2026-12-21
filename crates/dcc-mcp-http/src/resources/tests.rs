//! Unit tests for [`crate::resources`].

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;
use std::sync::Arc;

#[test]
fn scene_read_returns_placeholder_when_no_snapshot() {
    let reg = ResourceRegistry::new(true, false);
    let result = reg.read("scene://current").expect("scene read");
    let first = &result.contents[0];
    assert_eq!(first.uri, "scene://current");
    assert_eq!(first.mime_type.as_deref(), Some("application/json"));
    let text = first.text.as_deref().unwrap();
    assert!(text.contains("no_scene_published"));
}

#[test]
fn scene_read_uses_published_snapshot() {
    let reg = ResourceRegistry::new(true, false);
    reg.set_scene(json!({"name": "my-scene", "nodes": 42}));
    let result = reg.read("scene://current").unwrap();
    let text = result.contents[0].text.as_deref().unwrap();
    assert!(text.contains("my-scene"));
    assert!(text.contains("42"));
}

#[tokio::test]
async fn scene_delta_reports_only_changed_state_and_notifies_subscribers() {
    let reg = ResourceRegistry::new(true, false);
    let mut updates = reg.watch_updates();
    reg.set_scene(json!({"scene": "arena", "playing": false}));
    assert_eq!(updates.recv().await.unwrap(), "scene://current");
    assert_eq!(updates.recv().await.unwrap(), "scene://delta");

    reg.set_scene(json!({"scene": "arena", "playing": true}));
    assert_eq!(updates.recv().await.unwrap(), "scene://current");
    assert_eq!(updates.recv().await.unwrap(), "scene://delta");
    let result = reg.read("scene://delta").unwrap();
    let delta: serde_json::Value =
        serde_json::from_str(result.contents[0].text.as_deref().unwrap()).unwrap();
    assert_eq!(delta["source"], "dcc_scene");
    assert_eq!(delta["revision"], 2);
    assert_eq!(delta["delta"]["changes"][0]["path"], "/playing");

    reg.set_scene(json!({"scene": "arena", "playing": true}));
    assert!(updates.try_recv().is_err());
}

#[test]
fn scene_delta_aligns_nodes_by_instance_id() {
    let reg = ResourceRegistry::new(true, false);
    reg.set_scene(json!({"roots": [
        {"instance_id": 10, "name": "Camera"},
        {"instance_id": 20, "name": "Player"}
    ]}));
    reg.set_scene(json!({"roots": [
        {"instance_id": 30, "name": "Probe"},
        {"instance_id": 10, "name": "Camera"},
        {"instance_id": 20, "name": "Player"}
    ]}));

    let result = reg.read("scene://delta").unwrap();
    let delta: serde_json::Value =
        serde_json::from_str(result.contents[0].text.as_deref().unwrap()).unwrap();
    let changes = delta["delta"]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert!(!delta["delta"]["truncated"].as_bool().unwrap());
    assert_eq!(changes[0]["path"], "/roots/0/instance_id");
    assert_eq!(changes[1]["path"], "/roots/0/name");
}

#[test]
fn list_includes_scene_and_audit_by_default() {
    let reg = ResourceRegistry::new(true, false);
    let uris: Vec<String> = reg.list().into_iter().map(|r| r.uri).collect();
    assert!(uris.iter().any(|u| u == "scene://current"));
    assert!(uris.iter().any(|u| u == "scene://delta"));
    assert!(uris.iter().any(|u| u == "audit://recent"));
    // artefact hidden when disabled.
    assert!(!uris.iter().any(|u| u.starts_with("artefact://")));
}

#[test]
fn artefact_read_returns_not_enabled_when_disabled() {
    let reg = ResourceRegistry::new(true, false);
    let err = reg.read("artefact://abc123").unwrap_err();
    assert!(matches!(err, ResourceError::NotEnabled(_)));
}

#[test]
fn unknown_scheme_returns_not_found() {
    let reg = ResourceRegistry::new(true, false);
    let err = reg.read("bogus://x").unwrap_err();
    assert!(matches!(err, ResourceError::NotFound(_)));
}

#[test]
fn subscribe_and_unsubscribe_tracks_session() {
    let reg = ResourceRegistry::new(true, false);
    assert!(reg.subscribe("sess1", "scene://current"));
    // Duplicate returns false.
    assert!(!reg.subscribe("sess1", "scene://current"));
    let subs = reg.sessions_subscribed_to("scene://current");
    assert_eq!(subs, vec!["sess1".to_string()]);
    assert!(reg.unsubscribe("sess1", "scene://current"));
    assert!(reg.sessions_subscribed_to("scene://current").is_empty());
}

#[test]
fn audit_read_returns_empty_tail_by_default() {
    let reg = ResourceRegistry::new(true, false);
    let result = reg.read("audit://recent?limit=5").unwrap();
    let text = result.contents[0].text.as_deref().unwrap();
    assert!(text.contains("\"count\":0"));
    assert!(text.contains("\"limit\":5"));
}

#[tokio::test]
async fn wire_audit_log_fires_update_on_record() {
    use dcc_mcp_sandbox::{AuditEntry, AuditLog, AuditOutcome};
    use std::time::Duration;

    let reg = ResourceRegistry::new(true, false);
    let log = Arc::new(AuditLog::new());
    reg.wire_audit_log(log.clone());

    let mut rx = reg.watch_updates();
    log.record(AuditEntry::new(
        None,
        "test",
        "{}",
        Duration::from_millis(1),
        AuditOutcome::Success,
    ));
    // Allow the forwarding task to run.
    let uri = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("update fired")
        .expect("recv ok");
    assert_eq!(uri, "audit://recent");

    // And the tail now includes the entry.
    let result = reg.read("audit://recent?limit=10").unwrap();
    let text = result.contents[0].text.as_deref().unwrap();
    assert!(text.contains("\"count\":1"));
}

#[test]
fn disabled_artefact_hidden_from_list() {
    let reg = ResourceRegistry::new(true, false);
    assert!(!reg.list().iter().any(|r| r.uri.starts_with("artefact://")));
}

#[test]
fn enabled_artefact_store_surfaces_put_in_list_and_read() {
    use dcc_mcp_artefact::ArtefactBody;

    let reg = ResourceRegistry::new(true, true);
    let store = reg.artefact_store().expect("store wired");
    let fr = store
        .put(ArtefactBody::Inline(b"hello-artefact".to_vec()))
        .unwrap();

    // list should include the new URI.
    let uris: Vec<String> = reg.list().into_iter().map(|r| r.uri).collect();
    assert!(uris.contains(&fr.uri), "list missing {}: {uris:?}", fr.uri);

    // read should return the bytes as a blob (base64).
    let result = reg.read(&fr.uri).expect("read ok");
    let item = &result.contents[0];
    assert_eq!(item.uri, fr.uri);
    assert!(item.blob.is_some(), "expected base64 blob");
    let decoded = BASE64_STANDARD
        .decode(item.blob.as_deref().unwrap())
        .unwrap();
    assert_eq!(decoded, b"hello-artefact");
}

#[test]
fn enabled_artefact_read_unknown_uri_returns_not_found() {
    let reg = ResourceRegistry::new(true, true);
    let err = reg.read("artefact://sha256/deadbeef").unwrap_err();
    assert!(matches!(err, ResourceError::NotFound(_)));
}

#[test]
fn skill_resources_list_and_read_text_and_binary_files() {
    let tmp = tempfile::tempdir().unwrap();
    let resources_dir = tmp.path().join("resources");
    let data_dir = resources_dir.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("help.txt"), "polySphere help").unwrap();
    std::fs::write(data_dir.join("preset.bin"), [0_u8, 1, 2, 3]).unwrap();
    std::fs::write(
        resources_dir.join("static.resource.yaml"),
        r#"
resources:
  - uri: maya-cmds://help/polySphere
    name: cmds.polySphere help
    mimeType: text/plain
    source:
      type: file
      path: data/help.txt
  - uri: preset://binary/cube
    name: cube preset
    mimeType: application/octet-stream
    source:
      type: file
      path: data/preset.bin
"#,
    )
    .unwrap();

    let reg = ResourceRegistry::new(true, false);
    let metadata = dcc_mcp_models::SkillMetadata {
        name: "maya-docs".to_string(),
        skill_path: tmp.path().to_string_lossy().into_owned(),
        resources_file: Some("resources/".to_string()),
        ..Default::default()
    };
    reg.sync_skill_resources(|visit| visit(&metadata));

    let uris: Vec<_> = reg
        .list()
        .into_iter()
        .map(|resource| resource.uri)
        .collect();
    assert!(uris.iter().any(|uri| uri == "maya-cmds://help/polySphere"));
    assert!(uris.iter().any(|uri| uri == "preset://binary/cube"));

    let text = reg.read("maya-cmds://help/polySphere").unwrap();
    assert_eq!(text.contents[0].text.as_deref(), Some("polySphere help"));

    let blob = reg.read("preset://binary/cube").unwrap();
    let decoded = BASE64_STANDARD
        .decode(blob.contents[0].blob.as_deref().unwrap())
        .unwrap();
    assert_eq!(decoded, [0_u8, 1, 2, 3]);
}

#[test]
fn malformed_skill_resource_yaml_is_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let resources_dir = tmp.path().join("resources");
    std::fs::create_dir_all(&resources_dir).unwrap();
    std::fs::write(resources_dir.join("bad.resource.yaml"), "resources: [").unwrap();

    let reg = ResourceRegistry::new(true, false);
    let metadata = dcc_mcp_models::SkillMetadata {
        name: "bad-docs".to_string(),
        skill_path: tmp.path().to_string_lossy().into_owned(),
        metadata: json!({"dcc-mcp": {"resources": "resources/"}}),
        ..Default::default()
    };
    reg.sync_skill_resources(|visit| visit(&metadata));

    assert!(
        !reg.list()
            .iter()
            .any(|resource| resource.uri.starts_with("bad://"))
    );
}

#[tokio::test]
async fn wire_audit_log_survives_broadcast_lag() {
    use dcc_mcp_sandbox::{AuditEntry, AuditLog, AuditOutcome};
    use std::time::Duration;

    let reg = ResourceRegistry::new(true, false);
    let log = Arc::new(AuditLog::new());
    reg.wire_audit_log(log.clone());

    let mut rx = reg.watch_updates();
    // AuditLog's broadcast channel has capacity 16; recording 48 entries before
    // yielding forces RecvError::Lagged in the watcher task.
    for i in 0..48 {
        log.record(AuditEntry::new(
            None,
            format!("burst_{i}"),
            "{}",
            Duration::from_millis(1),
            AuditOutcome::Success,
        ));
    }
    tokio::task::yield_now().await;
    while !matches!(
        rx.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ) {}

    // A subsequent entry must still trigger a notification on `audit://recent`.
    log.record(AuditEntry::new(
        None,
        "after_lag",
        "{}",
        Duration::from_millis(1),
        AuditOutcome::Success,
    ));
    let uri = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("watcher remained alive after lag")
        .expect("recv ok");
    assert_eq!(uri, "audit://recent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_wire_audit_log_keeps_producer_and_watcher_in_sync() {
    use dcc_mcp_sandbox::{AuditEntry, AuditLog, AuditOutcome};
    use std::time::Duration;

    // Two concurrent re-wires must leave the producer and the watcher bound to
    // the same log. A split critical section could interleave as
    // P(A),P(B),W(B),W(A), leaving audit://recent reading B while only A is
    // watched — then B's appends would never fire a notification.
    let reg = ResourceRegistry::new(true, false);
    let log_a = Arc::new(AuditLog::new());
    let log_b = Arc::new(AuditLog::new());

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let r1 = reg.clone();
    let l1 = log_a.clone();
    let b1 = barrier.clone();
    let t1 = tokio::spawn(async move {
        b1.wait().await;
        r1.wire_audit_log(l1);
    });
    let r2 = reg.clone();
    let l2 = log_b.clone();
    let b2 = barrier.clone();
    let t2 = tokio::spawn(async move {
        b2.wait().await;
        r2.wire_audit_log(l2);
    });
    t1.await.unwrap();
    t2.await.unwrap();

    // Determine the winning log from the producer, then assert that only the
    // winner's append fires an update on the shared watcher.
    let entry = |action: &str| {
        AuditEntry::new(
            None,
            action,
            "{}",
            Duration::from_millis(1),
            AuditOutcome::Success,
        )
    };
    log_a.record(entry("a"));
    log_b.record(entry("b"));
    let text = reg.read("audit://recent?limit=10").unwrap().contents[0]
        .text
        .clone()
        .unwrap();
    let winner_is_a = text.contains("\"a\"");
    assert_ne!(
        text.contains("\"a\""),
        text.contains("\"b\""),
        "exactly one log must be wired as producer: {text}"
    );

    let mut rx = reg.watch_updates();
    // The two probe appends above may still be queued in the watcher task;
    // drain any notification they produce before asserting on winner/loser.
    tokio::time::sleep(Duration::from_millis(50)).await;
    while rx.try_recv().is_ok() {}

    let winner = if winner_is_a { &log_a } else { &log_b };
    winner.record(entry("winner"));
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("winner's append must notify")
        .expect("recv ok");

    // Drain again so the winner notification cannot satisfy the loser check.
    while rx.try_recv().is_ok() {}
    let loser = if winner_is_a { &log_b } else { &log_a };
    loser.record(entry("loser"));
    assert!(
        tokio::time::timeout(Duration::from_millis(150), rx.recv())
            .await
            .is_err(),
        "loser's append must NOT notify a stale watcher"
    );
}

#[tokio::test]
async fn wire_audit_log_stops_when_registry_dropped() {
    use dcc_mcp_sandbox::{AuditEntry, AuditLog, AuditOutcome};
    use std::time::Duration;

    let log = Arc::new(AuditLog::new());
    let reg = ResourceRegistry::new(true, false);
    reg.wire_audit_log(log.clone());
    let weak = Arc::downgrade(&reg.inner);

    drop(reg);
    tokio::task::yield_now().await;
    assert!(
        weak.upgrade().is_none(),
        "audit watcher must not retain a strong Arc<ResourceRegistryInner>"
    );

    log.record(AuditEntry::new(
        None,
        "after_drop",
        "{}",
        Duration::from_millis(1),
        AuditOutcome::Success,
    ));
}

#[test]
fn list_allows_reentrant_add_producer_without_deadlock() {
    struct ReentrantPhotoshopProducer {
        registry: ResourceRegistry,
        added: std::sync::atomic::AtomicBool,
    }

    impl ResourceProducer for ReentrantPhotoshopProducer {
        fn scheme(&self) -> &str {
            "photoshop"
        }

        fn list(&self) -> Vec<McpResource> {
            if !self.added.swap(true, std::sync::atomic::Ordering::SeqCst) {
                struct BlenderMaterialProducer;
                impl ResourceProducer for BlenderMaterialProducer {
                    fn scheme(&self) -> &str {
                        "blender"
                    }
                    fn list(&self) -> Vec<McpResource> {
                        vec![McpResource {
                            uri: "blender://materials/principled".to_string(),
                            name: "Principled BSDF".to_string(),
                            description: None,
                            mime_type: Some("application/json".to_string()),
                        }]
                    }
                    fn read(&self, uri: &str) -> ResourceResult<ProducerContent> {
                        Ok(ProducerContent::Text {
                            uri: uri.to_string(),
                            mime_type: "application/json".to_string(),
                            text: "{}".to_string(),
                        })
                    }
                }
                self.registry
                    .add_producer(Arc::new(BlenderMaterialProducer));
            }
            vec![McpResource {
                uri: "photoshop://document/layers".to_string(),
                name: "Photoshop Layers".to_string(),
                description: None,
                mime_type: Some("application/json".to_string()),
            }]
        }

        fn read(&self, uri: &str) -> ResourceResult<ProducerContent> {
            Ok(ProducerContent::Text {
                uri: uri.to_string(),
                mime_type: "application/json".to_string(),
                text: "{\"layers\":[]}".to_string(),
            })
        }
    }

    let reg = ResourceRegistry::new(true, false);
    reg.add_producer(Arc::new(ReentrantPhotoshopProducer {
        registry: reg.clone(),
        added: std::sync::atomic::AtomicBool::new(false),
    }));

    let first: Vec<String> = reg.list().into_iter().map(|r| r.uri).collect();
    assert!(first.iter().any(|u| u == "photoshop://document/layers"));

    let second: Vec<String> = reg.list().into_iter().map(|r| r.uri).collect();
    assert!(second.iter().any(|u| u == "blender://materials/principled"));
}

#[test]
fn concurrent_list_and_add_producer_stress() {
    struct DccProducer {
        scheme: String,
        uri: String,
    }

    impl ResourceProducer for DccProducer {
        fn scheme(&self) -> &str {
            &self.scheme
        }

        fn list(&self) -> Vec<McpResource> {
            std::thread::yield_now();
            vec![McpResource {
                uri: self.uri.clone(),
                name: self.scheme.clone(),
                description: None,
                mime_type: Some("application/json".to_string()),
            }]
        }

        fn read(&self, uri: &str) -> ResourceResult<ProducerContent> {
            Ok(ProducerContent::Text {
                uri: uri.to_string(),
                mime_type: "application/json".to_string(),
                text: "{}".to_string(),
            })
        }
    }

    let reg = ResourceRegistry::new(true, false);
    for (scheme, uri) in [
        ("maya", "maya://scene/rig"),
        ("photoshop", "photoshop://doc/comp"),
        ("blender", "blender://scene/camera"),
    ] {
        reg.add_producer(Arc::new(DccProducer {
            scheme: scheme.to_string(),
            uri: uri.to_string(),
        }));
    }

    let mut handles = Vec::new();
    for writer_id in 0..4 {
        let reg = reg.clone();
        handles.push(std::thread::spawn(move || {
            let schemes = ["maya", "photoshop", "blender"];
            for iter in 0..200 {
                let base = schemes[(writer_id + iter) % schemes.len()];
                reg.add_producer(Arc::new(DccProducer {
                    scheme: format!("{base}-{writer_id}-{iter}"),
                    uri: format!("{base}://stress/{writer_id}/{iter}"),
                }));
            }
        }));
    }
    for _ in 0..8 {
        let reg = reg.clone();
        handles.push(std::thread::spawn(move || {
            for _ in 0..200 {
                let listed = reg.list();
                assert!(listed.iter().any(|r| r.uri == "maya://scene/rig"));
            }
        }));
    }
    for h in handles {
        h.join().expect("resource stress thread panicked");
    }
}

#[test]
fn list_templates_reflects_enabled_and_registered_producers_sorted() {
    let disabled = ResourceRegistry::new(false, false);
    assert!(disabled.list_templates().is_empty());

    let reg = ResourceRegistry::new(true, false);
    let uris = |r: &ResourceRegistry| -> Vec<String> {
        r.list_templates()
            .into_iter()
            .map(|t| t.uri_template)
            .collect()
    };
    assert_eq!(uris(&reg), vec!["audit://recent{?limit}".to_string()]);

    let reg_artefact = ResourceRegistry::new(true, true);
    assert_eq!(
        uris(&reg_artefact),
        vec![
            "artefact://sha256/{sha256}".to_string(),
            "audit://recent{?limit}".to_string(),
        ]
    );

    reg_artefact.register_output_buffer(crate::output::OutputBuffer::new("maya-001"));
    reg_artefact.register_output_buffer(crate::output::OutputBuffer::new("blender-002"));
    reg_artefact
        .register_session_event_buffer(crate::session_events::SessionEventBuffer::new("maya-001"));
    assert_eq!(
        uris(&reg_artefact),
        vec![
            "artefact://sha256/{sha256}".to_string(),
            "audit://recent{?limit}".to_string(),
            "events://session/{instance_id}{?cursor,limit,drain}".to_string(),
            "output://instance/{instance_id}".to_string(),
        ]
    );
}

#[test]
fn complete_argument_returns_output_events_and_artefact_candidates() {
    use dcc_mcp_artefact::{ArtefactBody, ArtefactStore};

    let store = Arc::new(dcc_mcp_artefact::InMemoryArtefactStore::new());
    let fr = store
        .put(ArtefactBody::Inline(b"hello completion".to_vec()))
        .unwrap();
    let expected_sha = fr
        .uri
        .strip_prefix("artefact://sha256/")
        .unwrap()
        .to_string();

    let reg = ResourceRegistry::new_with_artefact_store(true, true, store);
    reg.register_output_buffer(crate::output::OutputBuffer::new("maya-001"));
    reg.register_output_buffer(crate::output::OutputBuffer::new("blender-002"));
    reg.register_session_event_buffer(crate::session_events::SessionEventBuffer::new("maya-001"));
    reg.register_session_event_buffer(crate::session_events::SessionEventBuffer::new(
        "houdini-003",
    ));

    let output = reg
        .complete_argument("output://instance/{instance_id}", "instance_id", "ma")
        .unwrap();
    assert_eq!(output.values, vec!["maya-001"]);
    assert_eq!(output.total, Some(1));
    assert_eq!(output.has_more, Some(false));

    let events = reg
        .complete_argument("events://session/{instance_id}", "instance_id", "")
        .unwrap();
    assert_eq!(events.values, vec!["houdini-003", "maya-001"]);

    let artefact = reg
        .complete_argument("artefact://sha256/{sha256}", "sha256", &expected_sha[..6])
        .unwrap();
    assert_eq!(artefact.values, vec![expected_sha.clone()]);

    // Unknown scheme -> NotFound.
    assert!(matches!(
        reg.complete_argument("missing://x", "id", ""),
        Err(ResourceError::NotFound(_))
    ));

    // Unknown URI under a registered scheme -> NotFound.
    assert!(matches!(
        reg.complete_argument("scene://missing", "node", ""),
        Err(ResourceError::NotFound(_))
    ));

    // Known static resource without completion hook -> empty success.
    let static_scene = reg
        .complete_argument("scene://current", "node", "")
        .unwrap();
    assert!(static_scene.values.is_empty());
    assert_eq!(static_scene.total, Some(0));
    assert_eq!(static_scene.has_more, Some(false));

    // Known static output resource with non-matching arg -> empty success.
    let static_output = reg
        .complete_argument("output://instance/maya-001", "since", "")
        .unwrap();
    assert!(static_output.values.is_empty());

    // Invalid built-in template paths, unknown resource IDs, and bogus placeholders -> NotFound.
    for bad_uri in [
        "output://bogus/{instance_id}",
        "output://instance/",
        "output://instance/other",
        "output://instance/{x}",
        "output://instance/a/b",
        "events://bogus/{instance_id}",
        "events://session/",
        "events://session/other",
        "events://session/{x}",
        "events://session/a/b",
        "artefact://unknown/{sha256}",
        "artefact://sha256/",
        "artefact://sha256/missing",
        "artefact://sha256/{x}",
        "artefact://sha256/a/b",
    ] {
        let arg = if bad_uri.starts_with("artefact://") {
            "sha256"
        } else {
            "instance_id"
        };
        assert!(
            matches!(
                reg.complete_argument(bad_uri, arg, ""),
                Err(ResourceError::NotFound(_))
            ),
            "expected NotFound for {bad_uri}"
        );
    }

    // Valid concrete owned URIs still accept completion for their declared identifier.
    let owned_output = reg
        .complete_argument("output://instance/maya-001", "instance_id", "")
        .unwrap();
    assert_eq!(owned_output.values, vec!["maya-001"]);
    let owned_events = reg
        .complete_argument("events://session/maya-001", "instance_id", "")
        .unwrap();
    assert_eq!(owned_events.values, vec!["maya-001"]);
    let owned_artefact = reg
        .complete_argument(&format!("artefact://sha256/{expected_sha}"), "sha256", "")
        .unwrap();
    assert_eq!(owned_artefact.values, vec![expected_sha.clone()]);
    assert!(matches!(
        reg.complete_argument("artefact://sha256/{sha256}", "digest", ""),
        Err(ResourceError::NotFound(_))
    ));

    // Valid template with unsupported argument -> NotFound.
    assert!(matches!(
        reg.complete_argument("output://instance/{instance_id}", "bogus", ""),
        Err(ResourceError::NotFound(_))
    ));

    // Every advertised template argument is accepted by complete_argument.
    for tpl in reg.list_templates() {
        let uri = tpl.uri_template.as_str();
        let mut rest = uri;
        let mut saw_var = false;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                break;
            };
            let expr = after[..close].trim_start_matches(['?', '&', '/', '+', '#', '.', ';']);
            for part in expr.split(',') {
                let var = part.trim_end_matches('*').split(':').next().unwrap_or("");
                if !var.is_empty() {
                    saw_var = true;
                    assert!(
                        reg.complete_argument(uri, var, "").is_ok(),
                        "expected template {uri} arg {var} to be accepted"
                    );
                }
            }
            rest = &after[close + 1..];
        }
        assert!(saw_var, "expected vars in template {uri}");
    }
    assert!(
        reg.complete_argument("audit://recent?limit=10", "limit", "")
            .is_ok()
    );
    assert!(matches!(
        reg.complete_argument("audit://recent{?limit}", "bogus", ""),
        Err(ResourceError::NotFound(_))
    ));
    assert!(matches!(
        reg.complete_argument(
            "events://session/{instance_id}{?cursor,limit,drain}",
            "bogus",
            ""
        ),
        Err(ResourceError::NotFound(_))
    ));

    // Artefact disabled -> NotEnabled.
    let disabled = ResourceRegistry::new(true, false);
    assert!(matches!(
        disabled.complete_argument("artefact://sha256/{sha256}", "sha256", ""),
        Err(ResourceError::NotEnabled(_))
    ));
}

#[test]
fn complete_argument_propagates_artefact_store_head_errors() {
    use dcc_mcp_artefact::{
        ArtefactBody, ArtefactError, ArtefactFilter, ArtefactResult, ArtefactStore, FileRef,
    };

    struct HeadFailingStore;
    impl ArtefactStore for HeadFailingStore {
        fn put(&self, _body: ArtefactBody) -> ArtefactResult<FileRef> {
            unreachable!("not used by completion")
        }
        fn get(&self, _uri: &str) -> ArtefactResult<Option<ArtefactBody>> {
            unreachable!("not used by completion")
        }
        fn head(&self, _uri: &str) -> ArtefactResult<Option<FileRef>> {
            Err(ArtefactError::Io(std::io::Error::other("disk offline")))
        }
        fn delete(&self, _uri: &str) -> ArtefactResult<()> {
            unreachable!("not used by completion")
        }
        fn list(&self, _filter: ArtefactFilter) -> ArtefactResult<Vec<FileRef>> {
            unreachable!("list runs only after a successful head")
        }
    }

    let reg = ResourceRegistry::new_with_artefact_store(true, true, Arc::new(HeadFailingStore));
    let err = reg
        .complete_argument("artefact://sha256/deadbeef", "sha256", "")
        .expect_err("a store I/O failure must not be reported as NotFound");
    assert!(matches!(err, ResourceError::Read(_)), "got: {err}");
}

#[test]
fn complete_argument_recognizes_skill_declared_custom_scheme_resources() {
    let tmp = tempfile::tempdir().unwrap();
    let resources_dir = tmp.path().join("resources");
    std::fs::create_dir_all(&resources_dir).unwrap();
    std::fs::write(resources_dir.join("polySphere.txt"), "polySphere help").unwrap();
    std::fs::write(
        resources_dir.join("resources.yaml"),
        r#"
resources:
  - uri: maya-cmds://help/polySphere
    name: polySphere Help
    mimeType: text/plain
    source:
      type: file
      path: polySphere.txt
"#,
    )
    .unwrap();

    let reg = ResourceRegistry::new(true, false);
    let metadata = dcc_mcp_models::SkillMetadata {
        name: "maya-help".to_string(),
        skill_path: tmp.path().to_string_lossy().into_owned(),
        resources_file: Some("resources/resources.yaml".to_string()),
        ..Default::default()
    };
    reg.sync_skill_resources(|visit| visit(&metadata));

    let known = reg
        .complete_argument("maya-cmds://help/polySphere", "arg", "")
        .unwrap();
    assert!(known.values.is_empty());
    assert_eq!(known.total, Some(0));
    assert_eq!(known.has_more, Some(false));

    let known_with_query = reg
        .complete_argument("maya-cmds://help/polySphere?lang=en", "arg", "")
        .unwrap();
    assert!(known_with_query.values.is_empty());

    assert!(matches!(
        reg.complete_argument("maya-cmds://help/missing", "arg", ""),
        Err(ResourceError::NotFound(_))
    ));
}
