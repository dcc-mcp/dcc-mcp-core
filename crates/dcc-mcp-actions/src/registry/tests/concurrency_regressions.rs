//! Regression tests for concurrent multi-index mutations in `ToolRegistry`.

use super::*;

fn action(name: &str, dcc: &str, skill: &str, group: &str) -> ToolMeta {
    ToolMeta {
        name: name.into(),
        dcc: dcc.into(),
        skill_name: Some(skill.into()),
        group: group.into(),
        enabled: true,
        ..Default::default()
    }
}

/// Overlapping registrations of one action name must leave the global owner
/// and the skill index in agreement: the losing skill must not keep a stale
/// entry that a later `unregister_skill` could use to delete the winner.
#[test]
fn concurrent_same_name_registration_keeps_skill_index_consistent() {
    let reg = Arc::new(ToolRegistry::new());
    let mut handles = Vec::new();
    for skill in ["skill-a", "skill-b"] {
        let reg = Arc::clone(&reg);
        handles.push(std::thread::spawn(move || {
            for _ in 0..64 {
                reg.register_action(action("shared_action", "maya", skill, "g"));
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let owner = reg
        .get_action_arc("shared_action", None)
        .unwrap()
        .skill_name
        .clone()
        .unwrap();
    let other = if owner == "skill-a" {
        "skill-b"
    } else {
        "skill-a"
    };

    // The non-owning skill may hold a stale bucket entry, but removing it
    // must not delete the winning action.
    reg.unregister_skill(other);
    assert!(
        reg.contains_action("shared_action"),
        "unregister_skill on a stale skill index removed another skill's action"
    );
    assert_eq!(
        reg.get_action_arc("shared_action", None)
            .unwrap()
            .skill_name
            .as_deref(),
        Some(owner.as_str())
    );
}

/// Even when a stale skill index entry is deliberately left behind,
/// `unregister_skill` must prune it without touching the current owner.
#[test]
fn unregister_skill_prunes_stale_index_without_removing_current_owner() {
    let reg = ToolRegistry::new();
    reg.register_action(action("ping", "maya", "skill-a", "g"));
    // Re-register under a different skill; the global owner is now skill-b.
    reg.register_action(action("ping", "maya", "skill-b", "g"));

    assert_eq!(reg.unregister_skill("skill-a"), 0);
    assert!(reg.contains_action("ping"));
    assert_eq!(
        reg.get_action_arc("ping", None)
            .unwrap()
            .skill_name
            .as_deref(),
        Some("skill-b")
    );
    assert!(reg.list_actions_by_skill_arc("skill-a").is_empty());
}

/// The global entry's replacement must be selected and published while the
/// removal is still in progress, so a concurrently removed `any` candidate
/// cannot be promoted into the global slot.
#[test]
fn concurrent_scoped_unregister_promotes_only_live_entries() {
    let reg = Arc::new(ToolRegistry::new());
    for dcc in ["any", "maya", "blender"] {
        reg.register_action(action("shared", dcc, "skill", "g"));
    }

    let mut handles = Vec::new();
    for dcc in ["any", "maya"] {
        let reg = Arc::clone(&reg);
        handles.push(std::thread::spawn(move || {
            reg.unregister("shared", Some(dcc));
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    // A global entry either points to a still-registered DCC or is gone.
    // It must never reference a removed DCC.
    if let Some(global) = reg.get_action_arc("shared", None) {
        let dcc = global.dcc.as_str();
        assert!(
            reg.get_action_arc("shared", Some(dcc)).is_some(),
            "global entry references removed DCC {dcc}"
        );
    }
}

/// Concurrent toggles of one action must not leave the global, DCC and skill
/// enabled flags disagreeing with one another.
#[test]
fn concurrent_toggles_keep_all_indexes_in_agreement() {
    let reg = Arc::new(ToolRegistry::new());
    reg.register_action(action("toggle", "maya", "skill", "g"));

    let mut handles = Vec::new();
    for enabled in [false, true, false, true] {
        let reg = Arc::clone(&reg);
        handles.push(std::thread::spawn(move || {
            reg.set_action_enabled("toggle", enabled);
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let global = reg.get_action_arc("toggle", None).unwrap().enabled;
    let dcc = reg.get_action_arc("toggle", Some("maya")).unwrap().enabled;
    let skill = reg
        .list_actions_by_skill_arc("skill")
        .into_iter()
        .find(|m| m.name == "toggle")
        .unwrap()
        .enabled;
    assert_eq!(global, dcc, "global and DCC enabled flags diverged");
    assert_eq!(global, skill, "global and skill enabled flags diverged");
}

/// A DCC-scoped-only group change must still bump the generation counter so
/// caches that track the global index are invalidated.
#[test]
fn dcc_only_group_change_bumps_generation() {
    let reg = ToolRegistry::new();
    // Global winner is `maya` under skill core-b; `any` is non-global core-a.
    reg.register_action(action("universal_ping", "any", "core-a", "base"));
    reg.register_action(action("universal_ping", "maya", "core-b", "base"));

    let before = reg.generation();
    // Only the non-global `any` DCC entry matches this skill+group; the
    // skill-index entry was pruned on re-registration, so the return count is
    // zero. The generation must still advance for the scoped DCC change.
    let _ = reg.set_skill_group_enabled("core-a", "base", false);
    assert!(
        reg.generation() > before,
        "scoped-only change did not bump generation"
    );
    assert!(
        !reg.get_action_arc("universal_ping", Some("any"))
            .unwrap()
            .enabled
    );
}
