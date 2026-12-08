//! Tests for Skills-First dispatcher integration.
use super::fixtures::{make_catalog_with_dispatcher, make_test_skill};
use super::*;

#[test]
fn test_load_skill_registers_dispatcher_handler_for_scripts() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    // Skill with no tool declarations — script-only path
    let mut skill = make_test_skill("echo-skill", "python", &[]);
    skill.scripts = vec!["/fake/echo.py".to_string()];
    catalog.add_skill(skill);

    let actions = catalog.load_skill("echo-skill").unwrap();
    assert_eq!(actions.len(), 1);
    // Handler auto-registered in dispatcher
    assert!(dispatcher.has_handler("echo_skill__echo"));
}

#[test]
fn test_unload_skill_removes_dispatcher_handlers() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    let mut skill = make_test_skill("rm-skill", "python", &[]);
    skill.scripts = vec!["/fake/run.py".to_string()];
    catalog.add_skill(skill);

    catalog.load_skill("rm-skill").unwrap();
    assert!(dispatcher.has_handler("rm_skill__run"));

    catalog.unload_skill("rm-skill").unwrap();
    assert!(!dispatcher.has_handler("rm_skill__run"));
}

#[test]
fn test_load_skill_with_tool_decl_and_source_file() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    let skill = SkillMetadata {
        name: "explicit-skill".to_string(),
        description: "Explicit source file".to_string(),
        tools: vec![dcc_mcp_models::ToolDeclaration {
            name: "do_thing".to_string(),
            source_file: "/fake/do_thing.py".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    catalog.add_skill(skill);

    let actions = catalog.load_skill("explicit-skill").unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0], "explicit_skill__do_thing");
    assert!(dispatcher.has_handler("explicit_skill__do_thing"));
    // Verify source_file propagated to ToolMeta
    let meta = dispatcher
        .registry()
        .get_action("explicit_skill__do_thing", None)
        .unwrap();
    assert_eq!(meta.source_file, Some("/fake/do_thing.py".to_string()));
}

/// Regression for the inline/declarative builtin ownership race:
/// `register_diagnostic_mcp_tools` installs `dcc_diagnostics__*` with an
/// inline handler and no `source_file`. Loading a YAML skill that declares
/// the same action names must borrow those registry entries without
/// replacing the handler (GH-1696). Unloading the skill must not remove the
/// borrowed inline handler, otherwise the action stays visible in
/// `tools/list` but is no longer callable, and reload cannot restore it.
#[test]
fn test_unload_reload_preserves_borrowed_inline_builtin_handler() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    // Simulate an inline builtin: registry metadata owned by nobody (no
    // skill_name), with a live handler in the shared dispatcher.
    dispatcher.registry().register_action(ToolMeta {
        name: "dcc_diagnostics__audit_log".to_string(),
        description: "inline builtin".to_string(),
        source_file: Some(String::new()),
        skill_name: None,
        ..Default::default()
    });
    dispatcher.register_handler("dcc_diagnostics__audit_log", |_| {
        Ok(serde_json::json!({"owner": "builtin"}))
    });

    let mut skill = make_test_skill("dcc-diagnostics", "python", &[]);
    skill.tools = vec![dcc_mcp_models::ToolDeclaration {
        name: "dcc_diagnostics__audit_log".to_string(),
        source_file: "scripts/audit_log.py".to_string(),
        ..Default::default()
    }];
    catalog.add_skill(skill);

    // Load borrows the builtin entry; the inline handler survives.
    let loaded = catalog.load_skill("dcc-diagnostics").unwrap();
    assert_eq!(loaded, vec!["dcc_diagnostics__audit_log".to_string()]);
    assert!(dispatcher.has_handler("dcc_diagnostics__audit_log"));

    // Unload must not remove the borrowed handler, and the builtin registry
    // entry must stay intact (skill_name is still None).
    let removed = catalog.unload_skill("dcc-diagnostics").unwrap();
    assert_eq!(
        removed, 0,
        "the borrowed builtin entry is not owned by the skill"
    );
    assert!(dispatcher.has_handler("dcc_diagnostics__audit_log"));
    let meta = dispatcher
        .registry()
        .get_action("dcc_diagnostics__audit_log", None)
        .unwrap();
    assert!(meta.skill_name.is_none());
    assert_eq!(meta.source_file, Some(String::new()));

    // An arbitrary number of reloads keeps the builtin callable and its
    // ownership unchanged — no visible-but-not-callable residue.
    for _ in 0..2 {
        catalog.load_skill("dcc-diagnostics").unwrap();
        assert!(dispatcher.has_handler("dcc_diagnostics__audit_log"));
        catalog.unload_skill("dcc-diagnostics").unwrap();
        assert!(dispatcher.has_handler("dcc_diagnostics__audit_log"));
    }

    let output = dispatcher
        .dispatch("dcc_diagnostics__audit_log", serde_json::json!({}), None)
        .unwrap();
    assert_eq!(output.output, serde_json::json!({"owner": "builtin"}));
}

/// A skill that owns its actions (no pre-existing registry entry) still has
/// its handler removed on unload and restored on reload.
#[test]
fn test_unload_reload_owned_skill_handler_lifecycle() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    let mut skill = make_test_skill("owned-skill", "python", &[]);
    skill.scripts = vec!["/fake/run.py".to_string()];
    catalog.add_skill(skill);

    catalog.load_skill("owned-skill").unwrap();
    assert!(dispatcher.has_handler("owned_skill__run"));
    catalog.unload_skill("owned-skill").unwrap();
    assert!(!dispatcher.has_handler("owned_skill__run"));
    assert!(
        dispatcher
            .registry()
            .get_action("owned_skill__run", None)
            .is_none()
    );

    catalog.load_skill("owned-skill").unwrap();
    assert!(dispatcher.has_handler("owned_skill__run"));
    assert!(
        dispatcher
            .registry()
            .get_action("owned_skill__run", None)
            .is_some()
    );
}

/// Normal skill loading must register a scoped handler so a scoped call
/// cannot validate one host's schema and execute another host's script.
#[test]
fn test_load_skill_registers_scoped_handler_from_catalog_loading() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    let mut skill = make_test_skill("scoped-skill", "maya", &[]);
    skill.scripts = vec!["/fake/scoped.py".to_string()];
    catalog.add_skill(skill);

    catalog.load_skill("scoped-skill").unwrap();
    assert!(dispatcher.has_handler_for_dcc("maya", "scoped_skill__scoped"));

    catalog.unload_skill("scoped-skill").unwrap();
    assert!(!dispatcher.has_handler_for_dcc("maya", "scoped_skill__scoped"));
}

/// When two skills own the same action name under different DCC hosts,
/// unloading one must remove only that skill's scoped binding. The surviving
/// host's metadata and handler stay paired, including the global fallback.
#[test]
fn unload_shadowed_same_name_skill_keeps_surviving_host_binding() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    // The Maya skill owns the tool through a normal load, so the catalog
    // records it in `registered_tools` and installs its scoped handler.
    let mut maya_skill = make_test_skill("maya-scene", "maya", &[]);
    maya_skill.tools = vec![dcc_mcp_models::ToolDeclaration {
        name: "scene_tool__inspect".to_string(),
        source_file: "/fake/maya_inspect.py".to_string(),
        ..Default::default()
    }];
    catalog.add_skill(maya_skill);
    catalog.load_skill("maya-scene").unwrap();
    assert!(dispatcher.has_handler_for_dcc("maya", "scene_tool__inspect"));

    // A mixed-host registry can hold the same action name for several hosts.
    // Simulate a second host registering its variant afterwards; Blender owns
    // the global slot.
    dispatcher.registry().register_action(ToolMeta {
        name: "scene_tool__inspect".to_string(),
        dcc: "blender".to_string(),
        skill_name: Some("blender-scene".to_string()),
        ..Default::default()
    });
    dispatcher.register_handler("scene_tool__inspect", |_| {
        Ok(serde_json::json!({"host": "blender"}))
    });
    dispatcher.register_handler_for_dcc("blender", "scene_tool__inspect", |_| {
        Ok(serde_json::json!({"host": "blender"}))
    });

    catalog.unload_skill("maya-scene").unwrap();
    assert!(
        !dispatcher.has_handler_for_dcc("maya", "scene_tool__inspect"),
        "unloaded Maya handler is still installed"
    );
    assert!(
        dispatcher
            .registry()
            .get_action("scene_tool__inspect", Some("maya"))
            .is_none(),
        "unloaded Maya metadata is still discoverable"
    );
    assert!(dispatcher.has_handler_for_dcc("blender", "scene_tool__inspect"));
    let global = dispatcher
        .registry()
        .get_action("scene_tool__inspect", None)
        .unwrap();
    assert_eq!(global.dcc, "blender");
}

/// A skill with no DCC scope installs an empty-key scoped handler. Unloading
/// it must remove that binding so a later name-only re-registration runs the
/// new function instead of the stale unloaded one.
#[test]
fn unload_untyped_skill_clears_empty_scope_handler() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();

    let mut skill = make_test_skill("untyped-skill", "", &[]);
    skill.scripts = vec!["/fake/untyped.py".to_string()];
    catalog.add_skill(skill);

    catalog.load_skill("untyped-skill").unwrap();
    assert!(
        dispatcher.has_handler_for_dcc("", "untyped_skill__untyped"),
        "untyped skill did not install an empty-scope handler"
    );

    catalog.unload_skill("untyped-skill").unwrap();
    assert!(
        !dispatcher.has_handler_for_dcc("", "untyped_skill__untyped"),
        "unloaded untyped skill left a stale empty-scope handler"
    );

    // A later name-only registration must be the one that executes.
    dispatcher.register_handler("untyped_skill__untyped", |_| {
        Ok(serde_json::json!({"handler": "replacement"}))
    });
    let result = dispatcher
        .dispatch("untyped_skill__untyped", serde_json::json!({}), None)
        .unwrap();
    assert_eq!(result.output["handler"], "replacement");
}

/// A Skill that omits `dcc` gets the default `python` scope from serde.
/// Its tools must still be discoverable under an embedded Blender host:
/// the real preflight fixture loads it this way and lists it via tools/list.
#[test]
fn test_default_python_skill_tools_are_visible_to_another_host() {
    // Parse a real SKILL.md with no declared DCC so this covers the loader's
    // default-scope path, not just a hand-built empty scope.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join(crate::constants::SKILL_METADATA_FILE),
        "---\nname: dcc-skills-preflight\ndescription: read scene\nmetadata:\n  dcc-mcp:\n    tools: tools.yaml\n---\n# Preflight\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("tools.yaml"),
        "tools:\n  - name: list_scene_objects\n    source_file: scripts/list_scene_objects.py\n",
    )
    .unwrap();
    let mut skill = crate::parse_skill_md(tmp.path()).expect("fixture skill parses");
    assert_eq!(skill.dcc, "python", "undeclared DCC uses the serde default");
    skill.scripts = vec!["/fake/list_scene_objects.py".to_string()];

    let (catalog, _dispatcher) = make_catalog_with_dispatcher();
    catalog.add_skill(skill);

    let actions = catalog
        .load_skill("dcc-skills-preflight")
        .expect("default-scope skill loads");
    assert_eq!(actions, vec!["dcc_skills_preflight__list_scene_objects"]);

    let registry = catalog.registry();
    let action = registry
        .get_action("dcc_skills_preflight__list_scene_objects", Some("blender"))
        .expect("default-scope tool remains resolvable under Blender");
    assert_eq!(action.dcc, "python");
    assert!(
        registry
            .list_actions_arc(Some("blender"))
            .iter()
            .any(|meta| meta.name == "dcc_skills_preflight__list_scene_objects"),
        "default-scope tool is missing from Blender's scoped listing"
    );
}

/// A host replacement registered under a concrete DCC must be released when
/// the Skill that owns the action is unloaded. Otherwise a later reload
/// dispatches to the previous generation's stale callback.
#[test]
fn default_skill_reload_releases_old_host_handler() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();
    let name = "scene_preflight__read_objects";
    let mut skill = make_test_skill("scene-preflight", "python", &[]);
    skill.scripts = vec!["/fake/read_objects.py".to_string()];
    catalog.add_skill(skill);
    catalog.set_in_process_executor(|_, _, _| Ok(serde_json::json!("fresh_script")));

    let invoke = || {
        dispatcher.dispatch(
            name,
            serde_json::json!({}),
            Some(serde_json::json!({"dcc": {"scope": "blender"}})),
        )
    };
    assert_eq!(catalog.load_skill("scene-preflight").unwrap(), vec![name]);
    dispatcher.register_handler_for_dcc("blender", name, |_| {
        Ok(serde_json::json!("old_host_callback"))
    });
    assert_eq!(invoke().unwrap().output, "old_host_callback");

    assert_eq!(catalog.unload_skill("scene-preflight").unwrap(), 1);
    assert!(invoke().is_err());
    assert_eq!(catalog.load_skill("scene-preflight").unwrap(), vec![name]);
    assert_eq!(invoke().unwrap().output, "fresh_script");
}

/// After unloading a default-scope Skill, an unscoped dispatch must use the
/// handler paired with the surviving same-name registration, not a stale
/// name-only copy of a removed host override.
#[test]
fn unload_keeps_unscoped_call_on_surviving_registration() {
    let (catalog, dispatcher) = make_catalog_with_dispatcher();
    let name = "scene_preflight__read_objects";
    let mut skill = make_test_skill("scene-preflight", "python", &[]);
    skill.scripts = vec!["/fake/read_objects.py".to_string()];
    catalog.add_skill(skill);
    catalog.set_in_process_executor(|_, _, _| Ok(serde_json::json!("script")));
    assert_eq!(catalog.load_skill("scene-preflight").unwrap(), vec![name]);

    dispatcher.registry().register_action(ToolMeta {
        name: name.into(),
        dcc: "maya".into(),
        enabled: true,
        ..Default::default()
    });
    dispatcher.register_handler_for_dcc("maya", name, |_| Ok(serde_json::json!("maya")));
    dispatcher.register_handler_for_dcc("blender", name, |_| {
        Ok(serde_json::json!("old_blender_callback"))
    });
    let blender = dispatcher.dispatch(
        name,
        serde_json::json!({}),
        Some(serde_json::json!({"dcc": {"scope": "blender"}})),
    );
    assert_eq!(blender.unwrap().output, "old_blender_callback");

    assert_eq!(catalog.unload_skill("scene-preflight").unwrap(), 1);
    assert!(!dispatcher.has_handler_for_dcc("blender", name));
    assert_eq!(
        dispatcher.registry().get_action(name, None).unwrap().dcc,
        "maya"
    );
    assert_eq!(
        dispatcher
            .dispatch(name, serde_json::json!({}), None)
            .unwrap()
            .output,
        "maya"
    );
}
