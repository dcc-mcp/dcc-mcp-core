//! Concurrency, deadlock-freedom, shard-race, and runtime-cache regression tests
//! for `SkillCatalog` (PR 03: R2-P0-3, R2-P1-12, R1-P0-3, R1-P2-9).

use super::fixtures::{add_skill_with_scope, make_test_catalog, make_test_skill};
use super::*;
use dcc_mcp_models::{SkillRuntimeDescriptor, SkillRuntimeKind, SkillRuntimeState};
use dcc_mcp_test_utils::EnvVarsGuard;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

fn write_skill_with_runtime(root: &std::path::Path, name: &str, dcc: &str, env_var: Option<&str>) {
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    let runtime_block = match env_var {
        Some(var) => format!(
            "    runtimes:\n      - name: {var}\n        type: env_var\n        env: {var}\n"
        ),
        None => String::new(),
    };
    let md = format!(
        "---\nname: {name}\ndescription: {dcc} test skill for {name}\nmetadata:\n  dcc-mcp:\n    dcc: {dcc}\n    tags: [modeling, {dcc}]\n{runtime_block}---\n# {name}\n\nDetailed markdown for {name}.\n"
    );
    std::fs::write(dir.join(crate::constants::SKILL_METADATA_FILE), md).unwrap();
}

#[test]
fn test_no_abba_deadlock_search_vs_rediscover_and_add_skill() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", Some("1"))]);
    let tmp = tempfile::tempdir().unwrap();
    write_skill_with_runtime(
        tmp.path(),
        "maya-bevel",
        "maya",
        Some("DCC_MCP_PR03_MAYA_ENV"),
    );
    write_skill_with_runtime(tmp.path(), "blender-sculpt", "blender", None);
    write_skill_with_runtime(tmp.path(), "photoshop-layer", "photoshop", None);

    let catalog = Arc::new(make_test_catalog());
    let paths = vec![tmp.path().to_string_lossy().to_string()];
    catalog.discover(Some(&paths), None);

    let stop = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::new();

    // 8 reader threads running shard-filtered and unfiltered searches, list_skills,
    // get_skill_info_with_options, list_groups, and for_each_loaded_metadata.
    for t in 0..8 {
        let cat = Arc::clone(&catalog);
        let stop_flag = Arc::clone(&stop);
        handles.push(std::thread::spawn(move || {
            let dccs = [Some("maya"), Some("blender"), Some("photoshop"), None];
            let queries = [Some("bevel"), Some("sculpt"), Some("layer"), None];
            let mut i = 0usize;
            while !stop_flag.load(Ordering::Relaxed) {
                let dcc = dccs[(t + i) % dccs.len()];
                let q = queries[i % queries.len()];
                let _ = cat.search_skills(q, &[], dcc, None, Some(10));
                let _ = cat.list_skills(None);
                let _ = cat.get_skill_info_with_options("maya-bevel", false);
                let _ = cat.list_groups();
                cat.for_each_loaded_metadata(|meta| {
                    let _ = cat.get_skill_info_with_options(&meta.name, false);
                });
                i += 1;
                std::thread::yield_now();
            }
        }));
    }

    // 4 writer threads running rediscover, cross-DCC add_skill, load/unload,
    // remove_skill, and refresh_runtime_states concurrently.
    for w in 0..4 {
        let cat = Arc::clone(&catalog);
        let stop_flag = Arc::clone(&stop);
        let paths_cloned = paths.clone();
        handles.push(std::thread::spawn(move || {
            let dccs = ["maya", "blender", "photoshop"];
            let mut i = 0usize;
            while !stop_flag.load(Ordering::Relaxed) {
                let dynamic_name = format!("dynamic-skill-{w}");
                let target_dcc = dccs[(w + i) % dccs.len()];
                cat.add_skill(make_test_skill(&dynamic_name, target_dcc, &["exec"]));
                let _ = cat.load_skill(&dynamic_name);
                let _ = cat.unload_skill(&dynamic_name);
                if i.is_multiple_of(3) {
                    let _ = cat.remove_skill(&dynamic_name);
                }
                if i.is_multiple_of(5) {
                    let _ = cat.rediscover(Some(&paths_cloned), None);
                    cat.refresh_runtime_states();
                }
                i += 1;
            }
        }));
    }

    // Stress for 600ms, then join all threads within a strict 10s watchdog.
    std::thread::sleep(Duration::from_millis(600));
    stop.store(true, Ordering::Release);

    let deadline = Instant::now() + Duration::from_secs(10);
    for handle in handles {
        while !handle.is_finished() {
            assert!(
                Instant::now() < deadline,
                "AB-BA deadlock detected: worker thread did not exit within 10s"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        handle.join().expect("worker thread panicked");
    }
}

#[test]
fn test_shard_remove_concurrent_insert_never_drops_nonempty_shard() {
    let catalog = Arc::new(make_test_catalog());

    // Exercise the last-skill-in-shard removal vs concurrent insert race in a tight loop.
    for iter in 0..300 {
        let temp_name = format!("photoshop-temp-{iter}");
        let survivor_name = format!("photoshop-survivor-{iter}");
        catalog.add_skill(make_test_skill(&temp_name, "photoshop", &["crop"]));

        let barrier = Arc::new(Barrier::new(2));
        let cat_a = Arc::clone(&catalog);
        let bar_a = Arc::clone(&barrier);
        let temp_cloned = temp_name.clone();
        let t_remove = std::thread::spawn(move || {
            bar_a.wait();
            cat_a.remove_skill(&temp_cloned);
        });

        let cat_b = Arc::clone(&catalog);
        let bar_b = Arc::clone(&barrier);
        let surv_cloned = survivor_name.clone();
        let t_insert = std::thread::spawn(move || {
            bar_b.wait();
            cat_b.add_skill(make_test_skill(&surv_cloned, "photoshop", &["export"]));
        });

        t_remove.join().unwrap();
        t_insert.join().unwrap();

        let hits = catalog.search_skills(None, &[], Some("photoshop"), None, None);
        assert!(
            hits.iter().any(|s| s.name == survivor_name),
            "iteration {iter}: concurrent shard_remove dropped newly inserted '{survivor_name}'"
        );
        catalog.remove_skill(&survivor_name);
    }
}

#[test]
fn test_search_with_dcc_only_scans_matching_shard() {
    let catalog = make_test_catalog();

    for i in 0..200 {
        catalog.add_skill(make_test_skill(
            &format!("blender-mesh-{i:03}"),
            "blender",
            &["subdivide"],
        ));
        catalog.add_skill(make_test_skill(
            &format!("photoshop-filter-{i:03}"),
            "photoshop",
            &["sharpen"],
        ));
    }
    for i in 0..5 {
        let scope = if i == 0 {
            SkillScope::Admin
        } else {
            SkillScope::Repo
        };
        add_skill_with_scope(
            &catalog,
            make_test_skill(&format!("maya-rig-{i:02}"), "maya", &["create_joint"]),
            scope,
        );
    }

    let maya_hits = catalog.search_skills(Some("rig"), &[], Some("maya"), None, None);
    assert_eq!(maya_hits.len(), 5);
    assert!(maya_hits.iter().all(|s| s.dcc == "maya"));

    let limited = catalog.search_skills(None, &[], Some("maya"), None, Some(2));
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].name, "maya-rig-00");
}

#[test]
fn test_get_skill_info_with_options_skips_markdown_and_uses_cached_runtime() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", Some("1"))]);
    let tmp = tempfile::tempdir().unwrap();
    write_skill_with_runtime(
        tmp.path(),
        "photoshop-review",
        "photoshop",
        Some("DCC_MCP_TEST_MISSING_PS_TOKEN"),
    );

    let catalog = make_test_catalog();
    let paths = vec![tmp.path().to_string_lossy().to_string()];
    assert!(catalog.rediscover(Some(&paths), Some("photoshop")).unwrap() >= 1);

    // Intact on disk: include_markdown=false skips reading SKILL.md, while true reads it.
    let no_md = catalog
        .get_skill_info_with_options("photoshop-review", false)
        .expect("skill detail must exist");
    assert!(
        no_md.markdown.is_none(),
        "include_markdown=false must skip disk read"
    );
    assert_eq!(no_md.runtimes.len(), 1);
    assert_eq!(no_md.runtime.as_ref().unwrap().missing, 1);

    let with_md = catalog
        .get_skill_info("photoshop-review")
        .expect("skill detail must exist");
    assert!(
        with_md
            .markdown
            .as_deref()
            .is_some_and(|m| m.contains("# photoshop-review"))
    );

    // Delete SKILL.md on disk after discovery: metadata-only call still succeeds
    // with cached runtimes and without reading disk.
    std::fs::remove_file(
        tmp.path()
            .join("photoshop-review")
            .join(crate::constants::SKILL_METADATA_FILE),
    )
    .unwrap();
    let after_delete = catalog
        .get_skill_info_with_options("photoshop-review", false)
        .expect("cached entry must still be returned");
    assert!(after_delete.markdown.is_none());
    assert_eq!(after_delete.runtimes.len(), 1);
}

#[test]
fn test_refresh_runtime_states_updates_cached_probes_multi_dcc() {
    let catalog = make_test_catalog();
    let mut maya = make_test_skill("maya-arnold", "maya", &["render"]);
    maya.runtimes.push(SkillRuntimeDescriptor {
        name: "arnold-license".into(),
        kind: SkillRuntimeKind::EnvVar,
        env: Some("DCC_MCP_PR03_MAYA_LIC".into()),
        ..Default::default()
    });
    let mut blender = make_test_skill("blender-cycles", "blender", &["bake"]);
    blender.runtimes.push(SkillRuntimeDescriptor {
        name: "cycles-device".into(),
        kind: SkillRuntimeKind::EnvVar,
        env: Some("DCC_MCP_PR03_BLENDER_DEV".into()),
        optional: true,
        ..Default::default()
    });

    {
        let _unset = EnvVarsGuard::set(&[
            ("DCC_MCP_PR03_MAYA_LIC", None),
            ("DCC_MCP_PR03_BLENDER_DEV", None),
        ]);
        catalog.add_skill(maya);
        catalog.add_skill(blender);
    }

    let maya_initial = catalog
        .get_skill_info_with_options("maya-arnold", false)
        .unwrap();
    assert_eq!(
        maya_initial.runtime.unwrap().state,
        SkillRuntimeState::Missing
    );
    let blender_initial = catalog
        .get_skill_info_with_options("blender-cycles", false)
        .unwrap();
    assert_eq!(
        blender_initial.runtime.unwrap().state,
        SkillRuntimeState::Degraded
    );

    // Setting env vars alone does NOT mutate cached summaries until refresh_runtime_states().
    let _set = EnvVarsGuard::set(&[
        ("DCC_MCP_PR03_MAYA_LIC", Some("1")),
        ("DCC_MCP_PR03_BLENDER_DEV", Some("OPTIX")),
    ]);
    let cached_hit = catalog
        .search_skills(Some("arnold"), &[], Some("maya"), None, None)
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(
        cached_hit.runtime.unwrap().state,
        SkillRuntimeState::Missing
    );

    catalog.refresh_runtime_states();

    let maya_after = catalog
        .get_skill_info_with_options("maya-arnold", false)
        .unwrap();
    assert_eq!(
        maya_after.runtime.unwrap().state,
        SkillRuntimeState::Available
    );
    let blender_after = catalog
        .search_skills(Some("cycles"), &[], Some("blender"), None, None)
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(
        blender_after.runtime.unwrap().state,
        SkillRuntimeState::Available
    );
}

#[test]
fn test_for_each_loaded_metadata_allows_reentrant_catalog_calls() {
    let catalog = make_test_catalog();
    catalog.add_skill(make_test_skill("maya-camera", "maya", &["create_cam"]));
    catalog.add_skill(make_test_skill("blender-camera", "blender", &["add_cam"]));
    catalog.load_skill("maya-camera").unwrap();
    catalog.load_skill("blender-camera").unwrap();

    let mut visited = Vec::new();
    catalog.for_each_loaded_metadata(|meta| {
        let hits = catalog.search_skills(Some(&meta.name), &[], Some(&meta.dcc), None, None);
        assert_eq!(hits.len(), 1);
        let detail = catalog
            .get_skill_info_with_options(&meta.name, false)
            .unwrap();
        assert_eq!(detail.name, meta.name);
        visited.push(meta.name.clone());
    });
    assert_eq!(visited.len(), 2);
}

#[test]
fn test_refresh_dependency_states_vs_concurrent_load_unload_never_diverges() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", Some("1"))]);
    let tmp = tempfile::tempdir().unwrap();
    let empty_dir = tmp.path().join("empty");
    let skills_dir = tmp.path().join("skills");
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::create_dir_all(&skills_dir).unwrap();

    let names = ["maya-r-0", "maya-r-1", "blender-r-0", "blender-r-1"];
    for (idx, name) in names.iter().enumerate() {
        let dcc = if idx < 2 { "maya" } else { "blender" };
        write_skill_with_runtime(&skills_dir, name, dcc, None);
    }

    let empty_paths = vec![empty_dir.to_string_lossy().to_string()];
    let skill_paths = vec![skills_dir.to_string_lossy().to_string()];

    for trial in 0..50 {
        let catalog = Arc::new(make_test_catalog());
        catalog.discover(Some(&skill_paths), None);

        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::new();

        for t in 0..2 {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            handles.push(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    let target = names[(t + i) % names.len()];
                    let _ = cat.load_skill(target);
                    let _ = cat.unload_skill(target);
                    i += 1;
                }
            }));
        }

        for t in 0..2 {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            let empty_cloned = empty_paths.clone();
            let skills_cloned = skill_paths.clone();
            handles.push(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    if (t + i).is_multiple_of(2) {
                        cat.discover(Some(&empty_cloned), None);
                    } else {
                        let _ = cat.rediscover(Some(&skills_cloned), None);
                    }
                    i += 1;
                }
            }));
        }

        std::thread::sleep(Duration::from_millis(12));
        stop.store(true, Ordering::Release);
        for handle in handles {
            handle.join().expect("worker thread panicked");
        }

        let summaries = catalog.list_skills(None);
        assert_eq!(summaries.len(), names.len());
        let mut loaded_entries = 0usize;
        for summary in &summaries {
            let is_loaded = catalog.is_loaded(&summary.name);
            let entry_state_loaded = catalog
                .entries
                .get(&summary.name)
                .is_some_and(|e| e.state == SkillState::Loaded);
            let detail = catalog
                .get_skill_info_with_options(&summary.name, false)
                .expect("skill info must exist");
            assert_eq!(
                is_loaded,
                entry_state_loaded,
                "trial {trial} skill {}: is_loaded={is_loaded} vs entry.state={:?}",
                summary.name,
                catalog.entries.get(&summary.name).map(|e| e.state.clone())
            );
            assert_eq!(
                is_loaded, summary.loaded,
                "trial {trial} skill {}: is_loaded={is_loaded} vs summary.loaded={}",
                summary.name, summary.loaded
            );
            assert_eq!(
                is_loaded,
                detail.state == "loaded",
                "trial {trial} skill {}: is_loaded={is_loaded} vs detail.state={}",
                summary.name,
                detail.state
            );
            if is_loaded {
                loaded_entries += 1;
            }
        }
        assert_eq!(catalog.loaded_count(), loaded_entries);
    }
}

#[test]
fn test_registry_remove_vs_register_interleave_preserves_shard() {
    use dcc_mcp_models::registry::Registry as _;

    let catalog = Arc::new(make_test_catalog());
    for iter in 0..300 {
        let skill_name = format!("houdini-interleave-{iter}");
        let entry = SkillEntry::new(
            make_test_skill(&skill_name, "houdini", &["sim"]),
            SkillState::Discovered,
            Vec::new(),
            SkillScope::Repo,
            Default::default(),
        );
        catalog.register(entry.clone());

        let barrier = Arc::new(Barrier::new(2));
        let cat_rm = Arc::clone(&catalog);
        let bar_rm = Arc::clone(&barrier);
        let name_rm = skill_name.clone();
        let t_rm = std::thread::spawn(move || {
            bar_rm.wait();
            cat_rm.remove(&name_rm);
        });

        let cat_reg = Arc::clone(&catalog);
        let bar_reg = Arc::clone(&barrier);
        let t_reg = std::thread::spawn(move || {
            bar_reg.wait();
            cat_reg.register(entry);
        });

        t_rm.join().unwrap();
        t_reg.join().unwrap();

        let exists_in_entries = catalog.get(&skill_name).is_some();
        let found_in_shard = catalog
            .search_skills(None, &[], Some("houdini"), None, None)
            .iter()
            .any(|s| s.name == skill_name);
        assert_eq!(
            exists_in_entries, found_in_shard,
            "iteration {iter}: shard state diverged from entries (exists={exists_in_entries}, shard={found_in_shard})"
        );
        if exists_in_entries {
            catalog.remove(&skill_name);
        }
    }
}

fn make_versioned_skill(name: &str, dcc: &str, tool_name: &str, version: &str) -> SkillMetadata {
    let mut meta = make_test_skill(name, dcc, &[tool_name]);
    meta.version = version.to_string();
    meta
}

#[test]
fn test_load_skill_object_concurrent_v1_v2_and_load_unload_never_diverges() {
    use std::sync::atomic::AtomicUsize;

    for trial in 0..60 {
        let registry = Arc::new(ToolRegistry::new());
        let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));

        let maya_v1 = make_versioned_skill("maya-obj", "maya", "op_v1", "1.0.0");
        let maya_v2 = make_versioned_skill("maya-obj", "maya", "op_v2", "2.0.0");
        let ps_v1 = make_versioned_skill("photoshop-obj", "photoshop", "ps_v1", "1.0.0");
        let ps_v2 = make_versioned_skill("photoshop-obj", "photoshop", "ps_v2", "2.0.0");

        catalog.add_skill(maya_v1.clone());
        catalog.add_skill(ps_v1.clone());

        let stop = Arc::new(AtomicBool::new(false));
        let empty_ok_returns = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();

        for (worker_idx, (m_meta, p_meta)) in
            [(maya_v1, ps_v1), (maya_v2, ps_v2)].into_iter().enumerate()
        {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            let empty_ok = Arc::clone(&empty_ok_returns);
            handles.push(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    let meta = if (worker_idx + i).is_multiple_of(2) {
                        m_meta.clone()
                    } else {
                        p_meta.clone()
                    };
                    if let Ok(tools) = cat.load_skill_object(meta)
                        && tools.is_empty()
                    {
                        empty_ok.fetch_add(1, Ordering::Relaxed);
                    }
                    i += 1;
                }
            }));
        }

        {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            let empty_ok = Arc::clone(&empty_ok_returns);
            handles.push(std::thread::spawn(move || {
                let names = ["maya-obj", "photoshop-obj"];
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    let target = names[i % names.len()];
                    if let Ok(tools) = cat.load_skill(target)
                        && tools.is_empty()
                    {
                        empty_ok.fetch_add(1, Ordering::Relaxed);
                    }
                    if i.is_multiple_of(3) {
                        let _ = cat.unload_skill(target);
                    }
                    i += 1;
                }
            }));
        }

        std::thread::sleep(Duration::from_millis(12));
        stop.store(true, Ordering::Release);
        for handle in handles {
            handle.join().expect("worker thread panicked");
        }

        assert_eq!(
            empty_ok_returns.load(Ordering::Relaxed),
            0,
            "trial {trial}: observed split-brain Ok([]) return from load_skill/load_skill_object"
        );

        let summaries = catalog.list_skills(None);
        assert_eq!(summaries.len(), 2);
        let mut expected_registry_total = 0usize;
        let mut loaded_entries = 0usize;

        for summary in &summaries {
            let is_loaded = catalog.is_loaded(&summary.name);
            let entry = catalog
                .entries
                .get(&summary.name)
                .map(|e| Arc::clone(e.value()))
                .expect("entry must exist");
            let detail = catalog
                .get_skill_info_with_options(&summary.name, false)
                .expect("detail must exist");
            let mut reg_actions: Vec<String> = registry
                .list_actions_by_skill(&summary.name)
                .into_iter()
                .map(|m| m.name)
                .collect();
            reg_actions.sort();

            assert_eq!(
                is_loaded,
                entry.state == SkillState::Loaded,
                "trial {trial} {}: is_loaded={is_loaded} vs entry.state={:?}",
                summary.name,
                entry.state
            );
            assert_eq!(is_loaded, summary.loaded);
            assert_eq!(is_loaded, detail.state == "loaded");
            assert_eq!(entry.registered_tools, detail.registered_tools);

            let mut entry_tools = entry.registered_tools.clone();
            entry_tools.sort();
            assert_eq!(
                entry_tools, reg_actions,
                "trial {trial} {}: entry.registered_tools={entry_tools:?} vs registry={reg_actions:?}",
                summary.name
            );
            if is_loaded {
                assert_eq!(entry.registered_tools.len(), 1);
                loaded_entries += 1;
                expected_registry_total += entry.registered_tools.len();
            } else {
                assert!(entry.registered_tools.is_empty());
            }
        }

        assert_eq!(catalog.loaded_count(), loaded_entries);
        assert_eq!(registry.list_actions(None).len(), expected_registry_total);
    }
}

#[test]
fn test_clear_vs_concurrent_load_skill_object_leaves_no_orphans() {
    use dcc_mcp_models::SkillGroup;
    use std::sync::atomic::AtomicUsize;

    for trial in 0..50 {
        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
            Arc::clone(&registry),
            Arc::clone(&dispatcher),
        ));

        let mut maya = make_versioned_skill("maya-clear", "maya", "render_op", "1.0.0");
        maya.groups.push(SkillGroup {
            name: "render_grp".into(),
            default_active: true,
            ..Default::default()
        });
        let mut ps = make_versioned_skill("photoshop-clear", "photoshop", "blend_op", "1.0.0");
        ps.groups.push(SkillGroup {
            name: "blend_grp".into(),
            default_active: true,
            ..Default::default()
        });

        let stop = Arc::new(AtomicBool::new(false));
        let empty_ok_returns = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();

        {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            let empty_ok = Arc::clone(&empty_ok_returns);
            let m = maya.clone();
            let p = ps.clone();
            handles.push(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    let meta = if i.is_multiple_of(2) {
                        m.clone()
                    } else {
                        p.clone()
                    };
                    if let Ok(tools) = cat.load_skill_object(meta)
                        && tools.is_empty()
                    {
                        empty_ok.fetch_add(1, Ordering::Relaxed);
                    }
                    i += 1;
                }
            }));
        }

        {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            let empty_ok = Arc::clone(&empty_ok_returns);
            handles.push(std::thread::spawn(move || {
                let mut i = 0usize;
                while !stop_flag.load(Ordering::Relaxed) {
                    let target = if i.is_multiple_of(2) {
                        "maya-clear"
                    } else {
                        "photoshop-clear"
                    };
                    if let Ok(tools) = cat.load_skill(target)
                        && tools.is_empty()
                    {
                        empty_ok.fetch_add(1, Ordering::Relaxed);
                    }
                    let _ = cat.unload_skill(target);
                    i += 1;
                }
            }));
        }

        {
            let cat = Arc::clone(&catalog);
            let stop_flag = Arc::clone(&stop);
            handles.push(std::thread::spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    cat.clear();
                    std::thread::yield_now();
                }
            }));
        }

        std::thread::sleep(Duration::from_millis(10));
        stop.store(true, Ordering::Release);
        for handle in handles {
            handle.join().expect("worker thread panicked");
        }

        assert_eq!(empty_ok_returns.load(Ordering::Relaxed), 0);

        // Verify quiescent state before final clear: no loaded/entry/registry mismatch.
        for name in ["maya-clear", "photoshop-clear"] {
            let is_loaded = catalog.is_loaded(name);
            let entry = catalog.entries.get(name).map(|e| Arc::clone(e.value()));
            let reg_actions = registry.list_actions_by_skill(name);
            match entry {
                Some(e) => {
                    assert_eq!(is_loaded, e.state == SkillState::Loaded);
                    assert_eq!(e.registered_tools.len(), reg_actions.len());
                }
                None => {
                    assert!(!is_loaded, "trial {trial}: orphan loaded flag for {name}");
                    assert!(
                        reg_actions.is_empty(),
                        "trial {trial}: orphan registry actions for {name}"
                    );
                }
            }
        }

        catalog.clear();
        assert_eq!(catalog.len(), 0);
        assert_eq!(catalog.loaded_count(), 0);
        assert!(catalog.active_groups().is_empty());
        assert!(registry.list_actions(None).is_empty());
        assert!(
            catalog
                .search_skills(None, &[], None, None, None)
                .is_empty()
        );
    }
}

#[test]
fn test_cross_dcc_load_skill_object_and_discovery_keeps_shards_consistent() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", Some("1"))]);
    let tmp = tempfile::tempdir().unwrap();
    write_skill_with_runtime(tmp.path(), "maya-anchor", "maya", None);
    let paths = vec![tmp.path().to_string_lossy().to_string()];

    let mut total_shard_ghosts = 0usize;
    for trial in 0..100 {
        let catalog = Arc::new(make_test_catalog());
        catalog.discover(Some(&paths), None);

        let maya_meta = make_versioned_skill("shared-skill", "maya", "maya_op", "1.0.0");
        let ps_meta = make_versioned_skill("shared-skill", "photoshop", "ps_op", "1.0.0");
        let extra_meta = make_versioned_skill("extra-skill", "blender", "bl_op", "1.0.0");

        let barrier = Arc::new(Barrier::new(3));
        let cat_m = Arc::clone(&catalog);
        let bar_m = Arc::clone(&barrier);
        let t_maya = std::thread::spawn(move || {
            bar_m.wait();
            cat_m.load_skill_object(maya_meta)
        });

        let cat_p = Arc::clone(&catalog);
        let bar_p = Arc::clone(&barrier);
        let ps_clone = ps_meta.clone();
        let t_ps = std::thread::spawn(move || {
            bar_p.wait();
            cat_p.load_skill_object(ps_clone)
        });

        let cat_d = Arc::clone(&catalog);
        let bar_d = Arc::clone(&barrier);
        let paths_d = paths.clone();
        let t_disc = std::thread::spawn(move || {
            bar_d.wait();
            if trial % 2 == 0 {
                cat_d.add_skill(extra_meta);
            } else {
                let _ = cat_d.rediscover(Some(&paths_d), None);
            }
        });

        let _ = t_maya.join().unwrap();
        let _ = t_ps.join().unwrap();
        t_disc.join().unwrap();

        if let Some(info) = catalog.get_skill_info_with_options("shared-skill", false) {
            let actual_dcc = info.dcc.as_str();
            let other_dcc = if actual_dcc == "maya" {
                "photoshop"
            } else {
                "maya"
            };
            let actual_hits: Vec<String> = catalog
                .search_skills(None, &[], Some(actual_dcc), None, None)
                .into_iter()
                .filter(|s| s.name == "shared-skill")
                .map(|s| s.name)
                .collect();
            let other_hits: Vec<String> = catalog
                .search_skills(None, &[], Some(other_dcc), None, None)
                .into_iter()
                .filter(|s| s.name == "shared-skill")
                .map(|s| s.name)
                .collect();

            if actual_hits != vec!["shared-skill".to_string()] || !other_hits.is_empty() {
                total_shard_ghosts += 1;
            }

            // Subsequent load_skill_object must keep/heal the shard cleanly.
            let target_meta = make_versioned_skill("shared-skill", other_dcc, "reheal_op", "2.0.0");
            catalog.load_skill_object(target_meta).unwrap();
            let post_other: Vec<String> = catalog
                .search_skills(None, &[], Some(other_dcc), None, None)
                .into_iter()
                .filter(|s| s.name == "shared-skill")
                .map(|s| s.name)
                .collect();
            let post_prev: Vec<String> = catalog
                .search_skills(None, &[], Some(actual_dcc), None, None)
                .into_iter()
                .filter(|s| s.name == "shared-skill")
                .map(|s| s.name)
                .collect();
            assert_eq!(post_other, vec!["shared-skill".to_string()]);
            assert!(post_prev.is_empty());
        }
    }

    assert_eq!(
        total_shard_ghosts, 0,
        "detected {total_shard_ghosts} cross-DCC shard desync(s)"
    );
}

#[test]
fn test_replay_loaded_vs_unload_and_remove_skill_no_orphan_active_groups() {
    use crate::catalog::persistence::{LoadReplayPolicy, LoadedSkillRecord, PersistedCatalogState};
    use dcc_mcp_models::SkillGroup;

    let mut unloaded_with_active_groups = 0usize;
    let mut orphan_active_groups_after_remove = 0usize;

    for _trial in 0..80 {
        let catalog = Arc::new(make_test_catalog());
        let mut ps = make_versioned_skill("photoshop-obj", "photoshop", "ps_op", "1.0.0");
        ps.groups.push(SkillGroup {
            name: "default_grp".into(),
            default_active: true,
            ..Default::default()
        });
        ps.tools[0].group = "default_grp".into();
        catalog.add_skill(ps);
        catalog.load_skill("photoshop-obj").unwrap();

        let state = PersistedCatalogState {
            skills: vec![LoadedSkillRecord {
                name: "photoshop-obj".into(),
                version: Some("1.0.0".into()),
                skill_path: None,
                loaded_at_ms: 0,
            }],
            active_groups: vec!["photoshop-obj:default_grp".into()],
            saved_at_ms: 0,
            schema_version: 1,
        };

        let barrier = Arc::new(Barrier::new(2));
        let cat_r = Arc::clone(&catalog);
        let bar_r = Arc::clone(&barrier);
        let t_replay = std::thread::spawn(move || {
            bar_r.wait();
            cat_r.replay_loaded(&state, LoadReplayPolicy::IgnoreVersion)
        });

        let cat_u = Arc::clone(&catalog);
        let bar_u = Arc::clone(&barrier);
        let t_unload = std::thread::spawn(move || {
            bar_u.wait();
            let _ = cat_u.unload_skill("photoshop-obj");
        });

        t_replay.join().unwrap();
        t_unload.join().unwrap();

        if !catalog.is_loaded("photoshop-obj") && !catalog.active_groups().is_empty() {
            unloaded_with_active_groups += 1;
        }

        assert!(catalog.remove_skill("photoshop-obj"));
        if !catalog.active_groups().is_empty() {
            orphan_active_groups_after_remove += 1;
        }
    }

    assert_eq!(unloaded_with_active_groups, 0);
    assert_eq!(orphan_active_groups_after_remove, 0);
}
