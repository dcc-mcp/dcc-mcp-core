//! Regression tests for unloading same-name actions owned by different skills
//! and different DCC hosts.

use super::*;

fn action(name: &str, dcc: &str, skill: &str) -> ToolMeta {
    ToolMeta {
        name: name.into(),
        dcc: dcc.into(),
        skill_name: Some(skill.into()),
        enabled: true,
        ..Default::default()
    }
}

/// Unloading a skill that owns a non-global DCC variant must remove exactly
/// that variant. A global same-name entry owned by another skill must survive.
#[test]
fn unregister_skill_removes_only_the_owned_dcc_variant() {
    let reg = ToolRegistry::new();
    // Maya is registered first; Blender overwrites the global slot later.
    reg.register_action(action("shared_op", "maya", "maya-skill"));
    reg.register_action(action("shared_op", "blender", "blender-skill"));

    assert_eq!(reg.unregister_skill("maya-skill"), 1);
    assert!(
        reg.get_action_arc("shared_op", Some("maya")).is_none(),
        "the unloaded skill's Maya variant is still discoverable"
    );
    let global = reg.get_action_arc("shared_op", None).unwrap();
    assert_eq!(global.dcc, "blender");
    assert_eq!(global.skill_name.as_deref(), Some("blender-skill"));
    assert!(
        reg.get_action_arc("shared_op", Some("blender")).is_some(),
        "the other skill's variant was removed"
    );
    assert!(reg.list_actions_by_skill_arc("maya-skill").is_empty());
}

/// Unloading the skill that owns the global (last-registered) variant must not
/// also remove a still-loaded skill's non-global DCC variant.
#[test]
fn unregister_skill_keeps_surviving_dcc_variant() {
    let reg = ToolRegistry::new();
    reg.register_action(action("shared_op", "maya", "maya-skill"));
    reg.register_action(action("shared_op", "blender", "blender-skill"));

    assert_eq!(reg.unregister_skill("blender-skill"), 1);
    assert!(
        reg.get_action_arc("shared_op", Some("maya")).is_some(),
        "the surviving Maya variant was removed"
    );
    assert!(
        reg.get_action_arc("shared_op", None).unwrap().dcc == "maya",
        "the global slot was not promoted to a surviving entry"
    );
    assert!(reg.list_actions_by_skill_arc("blender-skill").is_empty());
}
