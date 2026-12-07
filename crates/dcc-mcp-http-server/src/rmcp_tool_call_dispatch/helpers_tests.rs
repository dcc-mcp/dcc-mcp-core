use std::sync::Arc;
use std::thread;

use dcc_mcp_actions::ToolDispatcher;
use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_skills::SkillCatalog;

use super::*;

fn make_state(registry: Arc<ToolRegistry>) -> ServerState {
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new(Arc::clone(&registry)));
    ServerState::builder(registry, dispatcher, catalog).build()
}

/// An rmcp request without dcc metadata deserializes to a default
/// `CallToolMeta` that serializes to `{}`. Forwarding it injects a spurious
/// `_meta: {}` into handler params; only meaningful metadata is forwarded.
#[test]
fn with_dispatch_dcc_scope_drops_empty_meta() {
    assert_eq!(
        with_dispatch_dcc_scope(None, None),
        None,
        "no call meta and no scope must not create an empty meta object"
    );
    let empty = dcc_mcp_jsonrpc::CallToolMeta::default();
    assert_eq!(
        with_dispatch_dcc_scope(Some(&empty), None),
        None,
        "a default (empty) CallToolMeta must not be forwarded"
    );
    let scoped = with_dispatch_dcc_scope(Some(&empty), Some("maya"));
    assert_eq!(
        scoped.as_ref().and_then(|v| v.pointer("/dcc/scope")),
        Some(&serde_json::json!("maya")),
        "a resolved scope must still be forwarded"
    );
}

#[test]
fn resolve_action_name_handles_exact_skill_qualified_and_bare_multi_dcc() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "maya_scene__create_sphere".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-scene".into()),
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "photoshop_layer__flatten_image".into(),
        dcc: "photoshop".into(),
        skill_name: Some("photoshop-layer".into()),
        ..Default::default()
    });

    let state = make_state(Arc::clone(&registry));

    // Exact match
    assert_eq!(
        resolve_action_name(&state, "maya_scene__create_sphere"),
        "maya_scene__create_sphere"
    );
    // Skill-qualified hyphenated skill name
    assert_eq!(
        resolve_action_name(&state, "maya-scene__create_sphere"),
        "maya_scene__create_sphere"
    );
    // Bare name across multiple DCCs
    assert_eq!(
        resolve_action_name(&state, "create_sphere"),
        "maya_scene__create_sphere"
    );
    assert_eq!(
        resolve_action_name(&state, "flatten_image"),
        "photoshop_layer__flatten_image"
    );
    // Unknown tool falls back unchanged
    assert_eq!(
        resolve_action_name(&state, "nonexistent_tool"),
        "nonexistent_tool"
    );
}

#[test]
fn resolve_action_name_invalidates_on_direct_registry_mutation_without_server_bump() {
    let registry = Arc::new(ToolRegistry::new());
    let state = make_state(Arc::clone(&registry));

    // Warm the index while empty
    assert_eq!(resolve_action_name(&state, "render_pass"), "render_pass");
    assert_eq!(state.bare_name_index.load().generation, 0);

    // Mutate ToolRegistry directly (never calling state.bump_registry_generation())
    registry.register_action(ToolMeta {
        name: "blender_cycles__render_pass".into(),
        dcc: "blender".into(),
        skill_name: Some("blender-cycles".into()),
        ..Default::default()
    });

    assert_eq!(
        resolve_action_name(&state, "render_pass"),
        "blender_cycles__render_pass"
    );
    assert_eq!(
        state.bare_name_index.load().generation,
        registry.generation()
    );

    // Unregister directly and verify cache invalidates again
    assert!(registry.unregister("blender_cycles__render_pass", None));
    assert_eq!(resolve_action_name(&state, "render_pass"), "render_pass");
    assert_eq!(
        state.bare_name_index.load().generation,
        registry.generation()
    );
}

#[test]
fn resolve_action_name_collision_prefers_enabled_then_lexicographical() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "alpha_skill__export".into(),
        dcc: "maya".into(),
        skill_name: Some("alpha-skill".into()),
        enabled: false,
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "zeta_skill__export".into(),
        dcc: "blender".into(),
        skill_name: Some("zeta-skill".into()),
        enabled: true,
        ..Default::default()
    });

    let state = make_state(Arc::clone(&registry));
    // Enabled action wins over disabled action even though alpha < zeta
    assert_eq!(resolve_action_name(&state, "export"), "zeta_skill__export");

    // Once alpha is also enabled, lexicographical tie-break picks alpha_skill__export
    assert!(registry.set_action_enabled("alpha_skill__export", true));
    assert_eq!(resolve_action_name(&state, "export"), "alpha_skill__export");

    // Skill-qualified lookup always selects the specific skill regardless
    assert_eq!(
        resolve_action_name(&state, "zeta-skill__export"),
        "zeta_skill__export"
    );
}

#[test]
fn resolve_action_name_concurrent_reads_and_registry_mutations() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "maya_core__ping".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-core".into()),
        ..Default::default()
    });
    let state = Arc::new(make_state(Arc::clone(&registry)));

    let mut handles = Vec::new();
    for worker in 0..6 {
        let s = Arc::clone(&state);
        handles.push(thread::spawn(move || {
            for i in 0..100 {
                let resolved = resolve_action_name(&s, "ping");
                assert_eq!(resolved, "maya_core__ping");
                let _ = resolve_action_name(&s, &format!("tool_{}", (worker + i) % 10));
            }
        }));
    }

    let writer_reg = Arc::clone(&registry);
    handles.push(thread::spawn(move || {
        for i in 0..20 {
            let name = format!("blender_mod__tool_{}", i % 10);
            writer_reg.register_action(ToolMeta {
                name: name.clone(),
                dcc: "blender".into(),
                skill_name: Some("blender-mod".into()),
                ..Default::default()
            });
            if i % 2 == 1 {
                writer_reg.unregister(&name, None);
            }
        }
    }));

    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(resolve_action_name(&state, "ping"), "maya_core__ping");
    assert_eq!(
        state.bare_name_index.load().generation,
        registry.generation()
    );
}

#[test]
fn resolve_action_name_never_regresses_bare_name_index_generation() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "maya_core__ping".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-core".into()),
        ..Default::default()
    });
    assert_eq!(registry.generation(), 1);
    let state = Arc::new(make_state(Arc::clone(&registry)));

    // Simulate a concurrent thread having already stored a newer generation (5 > 1).
    let mut by_skill_bare = HashMap::new();
    by_skill_bare.insert(
        ("maya-core".to_string(), "ping".to_string()),
        "maya_core__ping".to_string(),
    );
    let mut by_bare = HashMap::new();
    by_bare.insert("ping".to_string(), "maya_core__ping".to_string());
    state.bare_name_index.store(Arc::new(BareNameIndex {
        initialized: true,
        generation: 5,
        host_dcc_type: None,
        by_skill_bare,
        by_bare,
    }));

    assert_eq!(resolve_action_name(&state, "ping"), "maya_core__ping");
    assert_eq!(
        state.bare_name_index.load().generation,
        5,
        "older registry generation (1) must never overwrite newer cached generation (5)"
    );

    // Concurrent stress: ensure monotonic generation progression under heavy contention.
    let stress_reg = Arc::new(ToolRegistry::new());
    let stress_state = Arc::new(make_state(Arc::clone(&stress_reg)));
    let mut handles = Vec::new();
    for t in 0..8 {
        let s = Arc::clone(&stress_state);
        handles.push(thread::spawn(move || {
            let mut last_seen = 0u64;
            for i in 0..150 {
                let _ = resolve_action_name(&s, &format!("op_{}", (t + i) % 8));
                let idx = s.bare_name_index.load();
                if idx.initialized {
                    assert!(
                        idx.generation >= last_seen,
                        "bare_name_index generation regressed from {last_seen} to {}",
                        idx.generation
                    );
                    last_seen = idx.generation;
                }
            }
        }));
    }
    let w_reg = Arc::clone(&stress_reg);
    handles.push(thread::spawn(move || {
        for i in 0..30 {
            w_reg.register_action(ToolMeta {
                name: format!("ps_mod__op_{}", i % 8),
                dcc: "photoshop".into(),
                skill_name: Some("ps-mod".into()),
                ..Default::default()
            });
        }
    }));
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(resolve_action_name(&stress_state, "op_0"), "ps_mod__op_0");
    assert!(
        stress_state.bare_name_index.load().generation >= stress_reg.generation(),
        "final index must catch up to registry generation"
    );
}

/// A listed bare name must resolve to the same host-scoped action the scoped
/// `get_action` lookup uses. When a foreign host owns the global same-name
/// entry, resolving from the global index would yield a name the scoped call
/// cannot find (ACTION_NOT_FOUND).
#[test]
fn resolve_action_name_bare_name_uses_host_scoped_variant() {
    let registry = Arc::new(ToolRegistry::new());
    // Blender registers last, so the global name map keeps its entry.
    registry.register_action(ToolMeta {
        name: "maya_scene__shared".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-scene".into()),
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "blender_scene__shared".into(),
        dcc: "blender".into(),
        skill_name: Some("blender-scene".into()),
        ..Default::default()
    });

    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));
    let maya = ServerState::builder(registry.clone(), dispatcher.clone(), catalog.clone())
        .with_host_dcc_type("maya")
        .build();
    let blender = ServerState::builder(registry, dispatcher, catalog)
        .with_host_dcc_type("blender")
        .build();

    assert_eq!(
        resolve_action_name(&maya, "maya-scene__shared"),
        "maya_scene__shared"
    );
    assert_eq!(resolve_action_name(&maya, "shared"), "maya_scene__shared");
    assert_eq!(
        resolve_action_name(&blender, "blender-scene__shared"),
        "blender_scene__shared"
    );
    assert_eq!(
        resolve_action_name(&blender, "shared"),
        "blender_scene__shared"
    );

    // Cloned states share the index Arc. Changing only the host must rebuild it
    // instead of reusing the previous host's bare-name winner.
    let mut switched = maya.clone();
    switched.host_dcc_type = Some("blender".to_string());
    assert_eq!(
        resolve_action_name(&switched, "shared"),
        "blender_scene__shared"
    );
    assert_eq!(
        switched.bare_name_index.load().host_dcc_type.as_deref(),
        Some("blender")
    );
}
