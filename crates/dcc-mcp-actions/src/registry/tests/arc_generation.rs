use super::*;

#[test]
fn arc_lookups_share_same_allocation_across_multi_dcc() {
    let reg = ToolRegistry::new();
    let maya_sphere = ToolMeta {
        name: "create_sphere".into(),
        dcc: "maya".into(),
        skill_name: Some("modeling".into()),
        group: "primitives".into(),
        category: "geometry".into(),
        tags: vec!["mesh".into()],
        ..Default::default()
    };
    let ps_layer = ToolMeta {
        name: "flatten_layers".into(),
        dcc: "photoshop".into(),
        skill_name: Some("layers".into()),
        group: "compositing".into(),
        category: "image".into(),
        tags: vec!["raster".into()],
        ..Default::default()
    };
    reg.register_action(maya_sphere);
    reg.register_action(ps_layer);

    let g1 = reg.get_action_arc("create_sphere", None).unwrap();
    let g2 = reg.get_action_arc("create_sphere", Some("maya")).unwrap();
    assert!(Arc::ptr_eq(&g1, &g2));

    let by_skill = reg.list_actions_by_skill_arc("modeling");
    assert_eq!(by_skill.len(), 1);
    assert!(Arc::ptr_eq(&g1, &by_skill[0]));

    let by_group = reg.list_actions_in_group_arc("primitives");
    assert_eq!(by_group.len(), 1);
    assert!(Arc::ptr_eq(&g1, &by_group[0]));

    let enabled = reg.list_actions_enabled_arc(Some("maya"));
    assert_eq!(enabled.len(), 1);
    assert!(Arc::ptr_eq(&g1, &enabled[0]));

    let searched = reg.search_actions_arc(Some("image"), &["raster"], Some("photoshop"));
    assert_eq!(searched.len(), 1);
    let ps_arc = reg
        .get_action_arc("flatten_layers", Some("photoshop"))
        .unwrap();
    assert!(Arc::ptr_eq(&ps_arc, &searched[0]));
}

#[test]
fn generation_tracks_every_mutation_and_skips_noops() {
    let reg = ToolRegistry::new();
    assert_eq!(reg.generation(), 0);

    reg.register_action(ToolMeta {
        name: "universal_ping".into(),
        dcc: "any".into(),
        skill_name: Some("core-a".into()),
        group: "base".into(),
        enabled: true,
        ..Default::default()
    });
    assert!(reg.contains_action("universal_ping"));
    let g1 = reg.generation();
    assert!(g1 > 0);

    // Re-register under a different skill_name updates skill_actions cleanly.
    reg.register_action(ToolMeta {
        name: "universal_ping".into(),
        dcc: "maya".into(),
        skill_name: Some("core-b".into()),
        group: "base".into(),
        enabled: true,
        ..Default::default()
    });
    assert!(reg.list_actions_by_skill_arc("core-a").is_empty());
    assert_eq!(reg.list_actions_by_skill_arc("core-b").len(), 1);
    let g2 = reg.generation();
    assert!(g2 > g1);

    // No-op enable does not bump generation.
    assert!(reg.set_action_enabled("universal_ping", true));
    assert_eq!(reg.generation(), g2);

    // Disabling bumps generation and replaces Arc via copy-on-write.
    let before_arc = reg.get_action_arc("universal_ping", None).unwrap();
    assert!(reg.set_action_enabled("universal_ping", false));
    let g3 = reg.generation();
    assert!(g3 > g2);
    let after_arc = reg.get_action_arc("universal_ping", None).unwrap();
    assert!(!Arc::ptr_eq(&before_arc, &after_arc));
    assert!(before_arc.enabled);
    assert!(!after_arc.enabled);

    // Re-enable via set_skill_group_enabled bumps generation.
    assert_eq!(reg.set_skill_group_enabled("core-b", "base", true), 1);
    let g4 = reg.generation();
    assert!(g4 > g3);
    assert!(reg.get_action_arc("universal_ping", None).unwrap().enabled);

    // Disable via set_group_enabled bumps generation.
    assert_eq!(reg.set_group_enabled("base", false), 1);
    let g5 = reg.generation();
    assert!(g5 > g4);

    // No-op unregister does not bump generation.
    assert!(!reg.unregister("does_not_exist", None));
    assert_eq!(reg.generation(), g5);

    // unregister_skill removes only the owned DCC variant and bumps
    // generation. The `any` variant still owned by core-a survives and
    // becomes the global entry.
    assert_eq!(reg.unregister_skill("core-b"), 1);
    let g6 = reg.generation();
    assert!(g6 > g5);
    assert!(reg.contains_action("universal_ping"));
    assert_eq!(
        reg.get_action_arc("universal_ping", None).unwrap().dcc,
        "any"
    );

    // reset bumps generation.
    reg.reset();
    assert!(reg.generation() > g6);
}

#[test]
fn multi_dcc_scope_precedence_with_arc_lookups() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "export_scene".into(),
        dcc: "any".into(),
        description: "generic".into(),
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "export_scene".into(),
        dcc: "blender".into(),
        description: "blender override".into(),
        ..Default::default()
    });

    let maya = reg.get_action_arc("export_scene", Some("maya")).unwrap();
    assert_eq!(maya.description, "generic");

    let blender = reg.get_action_arc("export_scene", Some("blender")).unwrap();
    assert_eq!(blender.description, "blender override");
}

#[test]
fn scoped_unregister_promotes_remaining_dcc_and_syncs_skill_actions() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "maya".into(),
        skill_name: Some("skill_maya".into()),
        group: "g1".into(),
        enabled: true,
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "blender".into(),
        skill_name: Some("skill_blender".into()),
        group: "g1".into(),
        enabled: true,
        ..Default::default()
    });

    // Both per-DCC maps remain independently queryable.
    assert_eq!(
        reg.get_action_arc("shared_op", Some("maya")).unwrap().dcc,
        "maya"
    );
    assert_eq!(
        reg.get_action_arc("shared_op", Some("blender"))
            .unwrap()
            .dcc,
        "blender"
    );
    assert_eq!(
        reg.get_action_arc("shared_op", None).unwrap().dcc,
        "blender"
    );

    // Unregistering blender must promote maya into `actions` + sync `skill_actions`
    // and prune the empty blender map from `get_all_dccs()`.
    assert!(reg.unregister("shared_op", Some("blender")));
    assert!(reg.get_action_arc("shared_op", Some("blender")).is_none());
    let promoted = reg.get_action_arc("shared_op", None).unwrap();
    assert_eq!(promoted.dcc, "maya");
    assert_eq!(promoted.skill_name.as_deref(), Some("skill_maya"));
    assert!(reg.list_actions_by_skill_arc("skill_blender").is_empty());
    let maya_skill_actions = reg.list_actions_by_skill_arc("skill_maya");
    assert_eq!(maya_skill_actions.len(), 1);
    assert!(Arc::ptr_eq(&promoted, &maya_skill_actions[0]));
    assert_eq!(reg.get_all_dccs(), vec!["maya".to_string()]);

    // Unregistering the last remaining DCC clears global, skill, and DCC maps.
    assert!(reg.unregister("shared_op", Some("maya")));
    assert!(reg.get_action_arc("shared_op", None).is_none());
    assert!(reg.list_actions_by_skill_arc("skill_maya").is_empty());
    assert!(reg.get_all_dccs().is_empty());

    // Global unregister on multi-DCC also prunes all empty maps.
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "maya".into(),
        skill_name: Some("skill_maya".into()),
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "photoshop".into(),
        skill_name: Some("skill_ps".into()),
        ..Default::default()
    });
    assert!(reg.unregister("shared_op", None));
    assert!(reg.get_all_dccs().is_empty());
    assert!(reg.list_actions_by_skill_arc("skill_ps").is_empty());
}

#[test]
fn cow_mutators_share_single_arc_across_all_three_maps() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "maya_bevel".into(),
        dcc: "maya".into(),
        skill_name: Some("skill-a".into()),
        group: "group-1".into(),
        enabled: true,
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "ps_blur".into(),
        dcc: "photoshop".into(),
        skill_name: Some("skill-b".into()),
        group: "group-2".into(),
        enabled: true,
        ..Default::default()
    });
    // Multi-DCC action sharing the same name must retain distinct DCC metadata.
    reg.register_action(ToolMeta {
        name: "shared_export".into(),
        dcc: "maya".into(),
        skill_name: Some("skill-shared".into()),
        group: "group-1".into(),
        enabled: true,
        ..Default::default()
    });
    reg.register_action(ToolMeta {
        name: "shared_export".into(),
        dcc: "blender".into(),
        skill_name: Some("skill-shared".into()),
        group: "group-1".into(),
        enabled: true,
        ..Default::default()
    });

    let assert_single_arc = |name: &str, dcc: &str, skill: &str| {
        let g = reg.get_action_arc(name, None).unwrap();
        let d = reg.get_action_arc(name, Some(dcc)).unwrap();
        let s = reg
            .list_actions_by_skill_arc(skill)
            .into_iter()
            .find(|m| m.name == name)
            .unwrap();
        assert!(Arc::ptr_eq(&g, &d), "actions vs dcc_actions Arc mismatch");
        assert!(Arc::ptr_eq(&g, &s), "actions vs skill_actions Arc mismatch");
    };

    assert_single_arc("maya_bevel", "maya", "skill-a");
    assert_single_arc("ps_blur", "photoshop", "skill-b");

    assert!(reg.set_action_enabled("maya_bevel", false));
    assert_single_arc("maya_bevel", "maya", "skill-a");

    assert_eq!(reg.set_skill_group_enabled("skill-a", "group-1", true), 1);
    assert_single_arc("maya_bevel", "maya", "skill-a");

    assert_eq!(reg.set_group_enabled("group-1", false), 2);
    assert_single_arc("maya_bevel", "maya", "skill-a");
    assert_single_arc("shared_export", "blender", "skill-shared");
    // Distinct DCC metadata for shared_export("maya") must remain intact and disabled.
    let maya_shared = reg.get_action_arc("shared_export", Some("maya")).unwrap();
    assert_eq!(maya_shared.dcc, "maya");
    assert!(!maya_shared.enabled);
}
