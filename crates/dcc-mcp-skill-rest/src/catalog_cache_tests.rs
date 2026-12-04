use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use dcc_mcp_actions::dispatcher::{ToolDispatcher, current_thread_affinity};
use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_models::ThreadAffinity;
use dcc_mcp_skills::SkillCatalog;
use serde_json::json;

use super::*;
use crate::testing::{InMemorySkillCatalog, RecordingToolInvoker, catalog_action};

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_skill(
    root: &std::path::Path,
    name: &str,
    dcc: &str,
    tool_name: &str,
    group: Option<&str>,
) {
    let skill_dir = root.join(name);
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        format!(
            r#"---
name: {name}
description: {dcc} {name} skill
allowed-tools: python
metadata:
  dcc-mcp:
    dcc: {dcc}
    version: "1.0.0"
    tags: ["{dcc}", "Pipeline"]
    search-aliases: ["{name} alias"]
    tools: tools.yaml
---
# {name}
"#
        ),
    )
    .unwrap();
    let tool_group_line = group
        .map(|g| format!("    group: {g}\n"))
        .unwrap_or_default();
    let groups_section = group
        .map(|g| {
            format!(
                "groups:\n  - name: {g}\n    description: Optional tools\n    default-active: false\n    tools: [{tool_name}]\n"
            )
        })
        .unwrap_or_default();
    std::fs::write(
        skill_dir.join("tools.yaml"),
        format!(
            r#"tools:
  - name: {tool_name}
    description: Run {tool_name} in {dcc}
    source_file: scripts/{tool_name}.py
{tool_group_line}    input_schema:
      type: object
      required: [target]
      properties:
        target:
          type: string
{groups_section}"#
        ),
    )
    .unwrap();
    std::fs::write(
        skill_dir.join("scripts").join(format!("{tool_name}.py")),
        "def main(target):\n    return {'target': target}\n",
    )
    .unwrap();
}

#[tokio::test]
async fn zero_skill_md_disk_reads_on_hot_paths_after_discovery() {
    let tmp = TempDirGuard::new("dcc-mcp-skill-rest-zero-io");
    write_skill(&tmp.root, "maya-geo", "maya", "create_sphere", None);
    write_skill(&tmp.root, "blender-cycles", "blender", "render_frame", None);
    write_skill(&tmp.root, "ps-layers", "photoshop", "flatten_layers", None);

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    let paths: Vec<String> = ["maya-geo", "blender-cycles", "ps-layers"]
        .iter()
        .map(|s| tmp.root.join(s).to_string_lossy().into_owned())
        .collect();
    assert!(catalog.discover(Some(&paths), None) >= 3);
    assert!(catalog.get_skill("maya-geo").is_some());
    assert!(catalog.get_skill("blender-cycles").is_some());
    assert!(catalog.get_skill("ps-layers").is_some());

    // Corrupt/delete SKILL.md on disk BEFORE creating CatalogSource to prove
    // build_snapshot never calls get_skill_info() or reads SKILL.md from disk.
    for skill in ["maya-geo", "blender-cycles", "ps-layers"] {
        let md = tmp.root.join(skill).join("SKILL.md");
        std::fs::remove_file(&md).unwrap();
    }

    let source = Arc::new(CatalogSource::new(Arc::clone(&catalog)));
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    dispatcher.register_handler("maya_geo__create_sphere", |p| {
        Ok(json!({"ok": true, "p": p}))
    });
    let svc = SkillRestService::new(source.clone(), Arc::new(DispatcherInvoker::new(dispatcher)));

    let snap1 = source.snapshot();
    let snap2 = source.snapshot();
    assert!(
        Arc::ptr_eq(&snap1, &snap2),
        "consecutive snapshot() reads must hit ArcSwap cache"
    );

    let search = svc.search(&SearchRequest {
        tags: vec!["Pipeline".into()],
        loaded_only: false,
        ..Default::default()
    });
    assert!(search.hits.iter().any(|h| h.skill == "maya-geo"));
    assert!(search.hits.iter().any(|h| h.skill == "blender-cycles"));
    assert!(search.hits.iter().any(|h| h.skill == "ps-layers"));

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build("photoshop", "ps-layers", "ps_layers__flatten_layers"),
            include_schema: true,
        })
        .unwrap();
    assert!(desc.input_schema.is_some());

    let listed = svc.list_skills(false);
    assert!(listed.iter().any(|e| e.skill == "maya-geo"));
    let ctx = svc.context_snapshot();
    assert!(ctx.action_count >= 3);
    assert_eq!(ctx.loaded_skill_count, 0);

    // Load and call without SKILL.md on disk
    svc.load_skill(&LoadSkillRequest {
        skill_name: "maya-geo".into(),
    })
    .unwrap();
    let outcome = svc
        .call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "maya-geo", "maya_geo__create_sphere"),
            params: json!({"target": "pSphere1"}),
            meta: None,
        })
        .await
        .unwrap();
    assert_eq!(outcome.output["ok"], true);
}

#[test]
fn cache_invalidates_across_all_catalog_and_registry_mutations() {
    let tmp = TempDirGuard::new("dcc-mcp-skill-rest-inval");
    write_skill(&tmp.root, "maya-rig", "maya", "build_ik", Some("advanced"));

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    let p1 = tmp.root.join("maya-rig").to_string_lossy().into_owned();
    assert!(catalog.discover(Some(&[p1]), Some("maya")) >= 1);

    let source = Arc::new(CatalogSource::new(Arc::clone(&catalog)));
    let svc = SkillRestService::new(source.clone(), Arc::new(RecordingToolInvoker::default()));

    let s0 = source.snapshot();
    let base_actions = s0.action_count;
    assert!(base_actions >= 1);
    assert_eq!(s0.loaded_skill_count, 0);

    // 1. Service load_skill
    svc.load_skill(&LoadSkillRequest {
        skill_name: "maya-rig".into(),
    })
    .unwrap();
    let s1 = source.snapshot();
    assert!(!Arc::ptr_eq(&s0, &s1));
    assert_eq!(s1.loaded_skill_count, 1);

    // 2. deactivate_skill_group / activate_skill_group (mutates ToolRegistry generation)
    catalog.deactivate_skill_group("maya-rig", "advanced");
    let s2 = source.snapshot();
    assert!(!Arc::ptr_eq(&s1, &s2));

    catalog.activate_skill_group("maya-rig", "advanced");
    let s3 = source.snapshot();
    assert!(!Arc::ptr_eq(&s2, &s3));

    // 3. Direct catalog.unload_skill
    catalog.unload_skill("maya-rig").unwrap();
    let s4 = source.snapshot();
    assert!(!Arc::ptr_eq(&s3, &s4));
    assert_eq!(s4.loaded_skill_count, 0);

    // 4. Direct catalog.discover adding another skill
    write_skill(&tmp.root, "ps-color", "photoshop", "apply_lut", None);
    let p2 = tmp.root.join("ps-color").to_string_lossy().into_owned();
    assert!(catalog.discover(Some(&[p2]), Some("photoshop")) >= 1);
    let s5 = source.snapshot();
    assert!(!Arc::ptr_eq(&s4, &s5));
    assert!(s5.action_count > s4.action_count);
    assert!(
        s5.actions
            .iter()
            .any(|a| a.skill_name == "ps-color" && a.action_name == "ps_color__apply_lut")
    );

    // 5. Direct ToolRegistry mutation
    let count_before_reg = s5.action_count;
    registry.register_action(ToolMeta {
        name: "core_ping".into(),
        dcc: "blender".into(),
        ..Default::default()
    });
    let s6 = source.snapshot();
    assert!(!Arc::ptr_eq(&s5, &s6));
    assert_eq!(s6.action_count, count_before_reg + 1);

    assert!(registry.unregister("core_ping", None));
    let s7 = source.snapshot();
    assert!(!Arc::ptr_eq(&s6, &s7));
    assert_eq!(s7.action_count, count_before_reg);

    // 6. Explicit CatalogSource::invalidate()
    source.invalidate();
    let s8 = source.snapshot();
    assert!(!Arc::ptr_eq(&s7, &s8));
}

#[test]
fn snapshot_resolves_slugs_case_insensitively_and_reports_ambiguity() {
    let a1 = catalog_action("export_asset", "maya-io", "maya", true);
    let a2 = catalog_action("export_asset", "zbrush-io", "zbrush", true);
    let a3 = catalog_action("unique_ps_tool", "ps-io", "photoshop", true);
    let catalog = Arc::new(InMemorySkillCatalog::new([a1, a2, a3]));
    let svc = SkillRestService::new(catalog, Arc::new(RecordingToolInvoker::default()));

    // Case-insensitive full slug
    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug("MAYA.MAYA-IO.EXPORT_ASSET".into()),
            include_schema: false,
        })
        .unwrap();
    assert_eq!(desc.entry.dcc, "maya");

    // Unique bare name
    let unique = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug("UNIQUE_PS_TOOL".into()),
            include_schema: false,
        })
        .unwrap();
    assert_eq!(unique.entry.dcc, "photoshop");

    // Ambiguous bare name across Maya and ZBrush
    let ambig = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug("export_asset".into()),
            include_schema: false,
        })
        .unwrap_err();
    assert_eq!(ambig.kind, ServiceErrorKind::Ambiguous);
    assert_eq!(ambig.candidates.len(), 2);

    // Unknown full slug
    let unknown = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug("maya.maya-io.missing".into()),
            include_schema: false,
        })
        .unwrap_err();
    assert_eq!(unknown.kind, ServiceErrorKind::UnknownSlug);
}

#[test]
fn precomputed_search_handles_mixed_case_tags_dcc_and_fuzzy_typos() {
    let mut maya = catalog_action("create_sphere", "geo", "Maya", true);
    maya.tags = vec!["Geometry".into(), "PolyMesh".into()];
    maya.search_aliases = vec!["NURBS Ball".into()];

    let mut ps = catalog_action("resize_canvas", "canvas", "PhotoShop", true);
    ps.tags = vec!["Image".into(), "Canvas".into()];

    let catalog = Arc::new(InMemorySkillCatalog::new([maya, ps]));
    let svc = SkillRestService::new(catalog, Arc::new(RecordingToolInvoker::default()));

    // Mixed-case dcc_type & tags & tags_any with empty query fast path
    let res = svc.search(&SearchRequest {
        dcc_types: vec!["MAYA".into()],
        tags: vec!["geometry".into()],
        tags_any: vec!["polymesh".into(), "unused".into()],
        ..Default::default()
    });
    assert_eq!(res.total, 1);
    assert_eq!(res.hits[0].action, "create_sphere");

    // Fuzzy typo query still matches!
    let fuzzy = svc.search(&SearchRequest {
        query: Some("sphre".into()),
        ..Default::default()
    });
    assert_eq!(fuzzy.total, 1);
    assert_eq!(fuzzy.hits[0].action, "create_sphere");
}

#[test]
fn high_concurrency_reads_with_live_catalog_and_registry_mutations() {
    let tmp = TempDirGuard::new("dcc-mcp-skill-rest-stress");
    write_skill(&tmp.root, "maya-geo", "maya", "create_sphere", None);
    write_skill(&tmp.root, "ps-layer", "photoshop", "merge_layers", None);

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    let paths = vec![
        tmp.root.join("maya-geo").to_string_lossy().into_owned(),
        tmp.root.join("ps-layer").to_string_lossy().into_owned(),
    ];
    assert!(catalog.discover(Some(&paths), None) >= 2);
    assert!(catalog.get_skill("maya-geo").is_some());
    assert!(catalog.get_skill("ps-layer").is_some());

    let source = Arc::new(CatalogSource::new(Arc::clone(&catalog)));
    let svc = Arc::new(SkillRestService::new(
        source,
        Arc::new(RecordingToolInvoker::default()),
    ));

    let mut handles = Vec::new();
    for _ in 0..8 {
        let s = Arc::clone(&svc);
        handles.push(thread::spawn(move || {
            for i in 0..40 {
                let _ = s.search(&SearchRequest {
                    query: (i % 2 == 0).then(|| "sphere".to_string()),
                    loaded_only: false,
                    ..Default::default()
                });
                let _ = s.list_skills(false);
                let _ = s.context_snapshot();
                let _ = s.describe(&DescribeRequest {
                    tool_slug: ToolSlug::build("maya", "maya-geo", "maya_geo__create_sphere"),
                    include_schema: true,
                });
            }
        }));
    }

    for writer in 0..2 {
        let cat = Arc::clone(&catalog);
        let reg = Arc::clone(&registry);
        let s = Arc::clone(&svc);
        handles.push(thread::spawn(move || {
            for i in 0..15 {
                if writer == 0 {
                    let _ = s.load_skill(&LoadSkillRequest {
                        skill_name: "maya-geo".into(),
                    });
                    let _ = s.unload_skill(&UnloadSkillRequest {
                        skill_name: "maya-geo".into(),
                    });
                } else {
                    let name = format!("dyn_tool_{i}");
                    reg.register_action(ToolMeta {
                        name: name.clone(),
                        dcc: "blender".into(),
                        ..Default::default()
                    });
                    let _ = cat.load_skill("ps-layer");
                    let _ = reg.unregister(&name, None);
                }
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }
    assert!(svc.list_skills(false).len() >= 2);
}

#[tokio::test]
async fn dispatcher_invoker_uses_get_action_arc_for_standalone_main_thread() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "maya_main_op".into(),
        dcc: "maya".into(),
        thread_affinity: ThreadAffinity::Main,
        enforce_thread_affinity: true,
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "ps_any_op".into(),
        dcc: "photoshop".into(),
        thread_affinity: ThreadAffinity::Any,
        enforce_thread_affinity: true,
        ..Default::default()
    });

    let saw_main = Arc::new(AtomicBool::new(false));
    let saw_main_clone = Arc::clone(&saw_main);
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    dispatcher.register_handler("maya_main_op", move |_| {
        saw_main_clone.store(
            current_thread_affinity() == ThreadAffinity::Main,
            Ordering::Release,
        );
        Ok(json!({"lane": "main"}))
    });
    dispatcher.register_handler("ps_any_op", |_| Ok(json!({"lane": "any"})));

    let invoker = DispatcherInvoker::new_standalone_main_thread(dispatcher);
    let res_main = invoker
        .invoke("maya_main_op", json!({}), None)
        .await
        .expect("main op succeeds");
    assert_eq!(res_main.output["lane"], "main");
    assert!(saw_main.load(Ordering::Acquire));

    let res_any = invoker
        .invoke("ps_any_op", json!({}), None)
        .await
        .expect("any op succeeds");
    assert_eq!(res_any.output["lane"], "any");
}

#[test]
fn unloaded_and_duplicate_group_toggles_invalidate_snapshot() {
    let tmp = TempDirGuard::new("dcc-mcp-skill-rest-dup-groups");
    write_skill(
        &tmp.root,
        "maya-rig-a",
        "maya",
        "build_arm",
        Some("rigging"),
    );
    write_skill(
        &tmp.root,
        "maya-rig-b",
        "blender",
        "build_leg",
        Some("rigging"),
    );

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    let paths = vec![
        tmp.root.join("maya-rig-a").to_string_lossy().into_owned(),
        tmp.root.join("maya-rig-b").to_string_lossy().into_owned(),
    ];
    assert!(catalog.discover(Some(&paths), None) >= 2);
    assert!(catalog.get_skill("maya-rig-a").is_some());
    assert!(catalog.get_skill("maya-rig-b").is_some());

    let source = Arc::new(CatalogSource::new(Arc::clone(&catalog)));
    let s0 = source.snapshot();
    let group_active = |snap: &CatalogSnapshot, skill: &str| {
        snap.actions
            .iter()
            .find(|a| a.skill_name == skill)
            .and_then(|a| a.available_groups.iter().find(|g| g.name == "rigging"))
            .and_then(|g| g.active)
    };
    assert_eq!(group_active(&s0, "maya-rig-a"), Some(false));
    assert_eq!(group_active(&s0, "maya-rig-b"), Some(false));

    // Toggle unloaded maya-rig-a:rigging -> ToolRegistry::generation() stays 0,
    // yet groups_hash must invalidate the snapshot.
    let reg_gen_before = registry.generation();
    assert_eq!(catalog.activate_skill_group("maya-rig-a", "rigging"), 0);
    assert_eq!(registry.generation(), reg_gen_before);

    let s1 = source.snapshot();
    assert!(!Arc::ptr_eq(&s0, &s1));
    assert_eq!(group_active(&s1, "maya-rig-a"), Some(true));
    assert_eq!(group_active(&s1, "maya-rig-b"), Some(false));

    // Toggle duplicate-named group on unloaded sibling skill maya-rig-b.
    assert_eq!(catalog.activate_skill_group("maya-rig-b", "rigging"), 0);
    let s2 = source.snapshot();
    assert!(!Arc::ptr_eq(&s1, &s2));
    assert_eq!(group_active(&s2, "maya-rig-a"), Some(true));
    assert_eq!(group_active(&s2, "maya-rig-b"), Some(true));

    // Deactivate maya-rig-a:rigging -> invalidates back to false.
    assert_eq!(catalog.deactivate_skill_group("maya-rig-a", "rigging"), 0);
    let s3 = source.snapshot();
    assert!(!Arc::ptr_eq(&s2, &s3));
    assert_eq!(group_active(&s3, "maya-rig-a"), Some(false));
    assert_eq!(group_active(&s3, "maya-rig-b"), Some(true));
}

#[tokio::test]
async fn snapshot_fast_shares_cache_and_invalidates_with_shared_generation() {
    let tmp = TempDirGuard::new("dcc-mcp-skill-rest-fast-gen");
    write_skill(&tmp.root, "maya-geo", "maya", "create_sphere", None);
    let skill_path = tmp.root.join("maya-geo").to_string_lossy().into_owned();

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    assert!(catalog.discover(Some(std::slice::from_ref(&skill_path)), None) >= 1);
    assert!(catalog.get_skill("maya-geo").is_some());

    let shared_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let source = Arc::new(CatalogSource::with_generation(
        Arc::clone(&catalog),
        Arc::clone(&shared_gen),
    ));
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    dispatcher.register_handler("maya_geo__create_sphere", |_| Ok(json!({"ok": true})));
    let svc = SkillRestService::new(source.clone(), Arc::new(DispatcherInvoker::new(dispatcher)));

    let s0 = source.snapshot();
    let f0 = source.snapshot_fast();
    assert!(Arc::ptr_eq(&s0, &f0));
    assert_eq!(svc.context_snapshot().loaded_skill_count, 0);

    // Load -> snapshot_fast observes loaded_count change and rebuilds.
    svc.load_skill(&LoadSkillRequest {
        skill_name: "maya-geo".into(),
    })
    .unwrap();
    let f1 = source.snapshot_fast();
    assert!(!Arc::ptr_eq(&f0, &f1));
    assert_eq!(svc.context_snapshot().loaded_skill_count, 1);

    let call_res = svc
        .call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "maya-geo", "maya_geo__create_sphere"),
            params: json!({"target": "pCube1"}),
            meta: None,
        })
        .await
        .unwrap();
    assert_eq!(call_res.output["ok"], true);

    // Unload -> snapshot_fast rebuilds again.
    svc.unload_skill(&UnloadSkillRequest {
        skill_name: "maya-geo".into(),
    })
    .unwrap();
    let f2 = source.snapshot_fast();
    assert!(!Arc::ptr_eq(&f1, &f2));
    assert_eq!(svc.context_snapshot().loaded_skill_count, 0);

    // Edit unloaded tools.yaml on disk, rediscover, and bump shared generation counter.
    let tools_yaml = tmp.root.join("maya-geo").join("tools.yaml");
    let updated_yaml = std::fs::read_to_string(&tools_yaml)
        .unwrap()
        .replace("Run create_sphere in maya", "UPDATED_VIA_SHARED_GEN");
    std::fs::write(&tools_yaml, updated_yaml).unwrap();
    assert!(catalog.rediscover(Some(&[skill_path]), None).unwrap() >= 1);
    shared_gen.fetch_add(1, Ordering::AcqRel);

    let search = svc.search(&SearchRequest {
        query: Some("create_sphere".into()),
        loaded_only: false,
        ..Default::default()
    });
    assert_eq!(search.hits.len(), 1);
    assert_eq!(search.hits[0].summary, "UPDATED_VIA_SHARED_GEN");
}
