//! Happy-path and edge-case tests for ToolRegistry basic operations.

use super::fixtures::make_action;
use super::*;

// ── Happy path ─────────────────────────────────────────────────────────────

#[test]
fn test_registry_register_and_get() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("create_sphere", "maya"));

    assert_eq!(reg.len(), 1);
    assert!(!reg.is_empty());
    assert!(reg.get_action("create_sphere", None).is_some());
    assert!(reg.get_action("create_sphere", Some("maya")).is_some());
}

#[test]
fn test_registry_default_is_empty() {
    let reg = ToolRegistry::default();
    assert!(reg.is_empty());
    assert_eq!(reg.len(), 0);
}

#[test]
fn test_registry_get_returns_correct_metadata() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("delete_mesh", "blender"));

    let meta = reg.get_action("delete_mesh", None).unwrap();
    assert_eq!(meta.name, "delete_mesh");
    assert_eq!(meta.dcc, "blender");
    assert_eq!(meta.version, "1.0.0");
}

#[test]
fn test_registry_list_actions_all() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("a1", "maya"));
    reg.register_action(make_action("a2", "maya"));
    reg.register_action(make_action("a3", "blender"));

    let all = reg.list_actions(None);
    assert_eq!(all.len(), 3);
}

#[test]
fn test_registry_list_actions_for_dcc() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("ma1", "maya"));
    reg.register_action(make_action("ma2", "maya"));
    reg.register_action(make_action("bl1", "blender"));

    let maya_actions = reg.list_actions(Some("maya"));
    assert_eq!(maya_actions.len(), 2);
    let blender_actions = reg.list_actions(Some("blender"));
    assert_eq!(blender_actions.len(), 1);
}

#[test]
fn any_scoped_lookup_includes_untyped_registrations() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("untyped_tool", ""));

    // `list_actions_arc(Some("any"))` advertises the untyped tool, so an
    // `any`-scoped name lookup must resolve the same registration.
    assert_eq!(
        reg.list_actions_arc(Some("any")).len(),
        1,
        "untyped tool is advertised to any scope"
    );
    assert_eq!(
        reg.get_action_arc("untyped_tool", Some("any"))
            .expect("untyped tool resolves under any scope")
            .dcc,
        ""
    );
}

#[test]
fn scoped_list_and_lookup_pick_the_same_universal_variant() {
    let reg = ToolRegistry::new();
    // An empty scope and the default python scope both claim the same name.
    reg.register_action(make_action("shared", ""));
    reg.register_action(make_action("shared", "python"));

    for scope in ["blender", "any"] {
        let listed = reg
            .list_actions_arc(Some(scope))
            .into_iter()
            .find(|meta| meta.name == "shared")
            .expect("same-name tool is listed");
        let looked_up = reg
            .get_action_arc("shared", Some(scope))
            .expect("same-name tool resolves");
        assert_eq!(
            listed.dcc, looked_up.dcc,
            "list and lookup disagree for scope {scope}"
        );
        assert_eq!(listed.dcc, "python", "python wins over untyped");
    }
}

#[test]
fn test_registry_list_actions_for_dcc_names() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("x", "houdini"));

    let names = reg.list_actions_for_dcc("houdini");
    assert_eq!(names, vec!["x"]);
}

#[test]
fn test_any_dcc_actions_are_available_to_specific_hosts() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("universal", "any"));
    reg.register_action(make_action("universal", "maya"));

    for (dcc, expected_owner) in [("maya", "maya"), ("studio-host", "any")] {
        assert_eq!(
            reg.get_action("universal", Some(dcc)).unwrap().dcc,
            expected_owner
        );
        assert_eq!(reg.list_actions(Some(dcc)).len(), 1);
        assert_eq!(reg.list_actions_for_dcc(dcc), vec!["universal"]);
    }
}

#[test]
fn test_registry_get_all_dccs() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("a", "maya"));
    reg.register_action(make_action("b", "blender"));
    reg.register_action(make_action("c", "maya"));

    let mut dccs = reg.get_all_dccs();
    dccs.sort();
    assert_eq!(dccs, vec!["blender", "maya"]);
}

// ── Error / edge paths ──────────────────────────────────────────────────────

#[test]
fn test_registry_get_unknown_returns_none() {
    let reg = ToolRegistry::new();
    assert!(reg.get_action("nonexistent", None).is_none());
    assert!(reg.get_action("nonexistent", Some("maya")).is_none());
}

#[test]
fn test_registry_rejects_invalid_mcp_tool_name() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("project.status", "maya"));

    assert!(reg.is_empty());
    assert!(reg.get_action("project.status", None).is_none());
}

#[test]
fn test_registry_get_action_wrong_dcc_returns_none() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("create_sphere", "maya"));
    assert!(reg.get_action("create_sphere", Some("blender")).is_none());
}

#[test]
fn test_registry_list_for_unknown_dcc_empty() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("a", "maya"));
    assert!(reg.list_actions(Some("unknown_dcc")).is_empty());
    assert!(reg.list_actions_for_dcc("unknown_dcc").is_empty());
}

#[test]
fn test_registry_reset_clears_all() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("a", "maya"));
    reg.register_action(make_action("b", "blender"));
    assert_eq!(reg.len(), 2);

    reg.reset();
    assert!(reg.is_empty());
    assert_eq!(reg.len(), 0);
    assert!(reg.list_actions(None).is_empty());
    assert!(reg.get_all_dccs().is_empty());
}

#[test]
fn test_registry_overwrite_existing_action() {
    let reg = ToolRegistry::new();
    reg.register_action(make_action("my_action", "maya"));
    let updated = ToolMeta {
        name: "my_action".into(),
        description: "updated description".into(),
        dcc: "maya".into(),
        version: "2.0.0".into(),
        ..Default::default()
    };
    reg.register_action(updated);

    // Latest version wins
    let meta = reg.get_action("my_action", None).unwrap();
    assert_eq!(meta.version, "2.0.0");
    assert_eq!(meta.description, "updated description");
    // len should still be 1
    assert_eq!(reg.len(), 1);
}

#[test]
fn test_registry_tags_preserved() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "tagged_action".into(),
        dcc: "maya".into(),
        tags: vec!["sculpt".into(), "deform".into()],
        ..Default::default()
    });
    let meta = reg.get_action("tagged_action", None).unwrap();
    assert_eq!(meta.tags, vec!["sculpt", "deform"]);
}

#[test]
fn test_registry_source_file_optional() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "no_source".into(),
        dcc: "blender".into(),
        source_file: None,
        ..Default::default()
    });
    let meta = reg.get_action("no_source", None).unwrap();
    assert!(meta.source_file.is_none());

    reg.register_action(ToolMeta {
        name: "with_source".into(),
        dcc: "blender".into(),
        source_file: Some("/path/to/action.py".into()),
        ..Default::default()
    });
    let meta2 = reg.get_action("with_source", None).unwrap();
    assert_eq!(meta2.source_file.as_deref(), Some("/path/to/action.py"));
}

#[test]
fn scoped_lookup_prefers_exact_then_any_then_untyped() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "".into(),
        description: "untyped variant".into(),
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "shared_with_any".into(),
        dcc: "any".into(),
        description: "any variant".into(),
        ..Default::default()
    });

    // With no exact-host variant, `any` and untyped entries stay discoverable.
    assert_eq!(
        reg.get_action("shared_op", Some("maya"))
            .unwrap()
            .description,
        "untyped variant"
    );
    assert_eq!(
        reg.get_action("shared_with_any", Some("maya"))
            .unwrap()
            .description,
        "any variant"
    );

    // An exact-host registration wins over both.
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "maya".into(),
        description: "maya variant".into(),
        ..Default::default()
    });
    assert_eq!(
        reg.get_action("shared_op", Some("maya"))
            .unwrap()
            .description,
        "maya variant"
    );
    // Other hosts still see the universal entry, never the Maya-only one.
    assert_eq!(
        reg.get_action("shared_op", Some("blender"))
            .unwrap()
            .description,
        "untyped variant"
    );

    // Scoped listing uses the same precedence and keeps untyped entries.
    let names: Vec<_> = reg
        .list_actions(Some("maya"))
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert!(names.contains(&"shared_op".to_string()));
    assert!(names.contains(&"shared_with_any".to_string()));
}
