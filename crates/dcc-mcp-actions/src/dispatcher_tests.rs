use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::json;

use super::*;
use crate::registry::ToolMeta;

#[test]
fn concurrent_dashmap_handlers_and_zero_subscriber_dispatch() {
    let reg = ToolRegistry::new();
    let dccs = ["maya", "blender", "photoshop"];
    for (idx, dcc) in dccs.iter().enumerate() {
        reg.register_action(ToolMeta {
            name: format!("tool_{idx}"),
            dcc: (*dcc).into(),
            input_schema: json!({
                "type": "object",
                "required": ["val"],
                "properties": { "val": { "type": "integer" } }
            }),
            ..Default::default()
        });
    }

    let dispatcher = Arc::new(ToolDispatcher::new(reg));
    for idx in 0..dccs.len() {
        let name = format!("tool_{idx}");
        let name_for_cb = name.clone();
        dispatcher.register_handler(&name, move |params| {
            Ok(json!({ "echo": params["val"], "tool": name_for_cb }))
        });
    }

    let completed = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for worker in 0..8 {
        let d = Arc::clone(&dispatcher);
        let c = Arc::clone(&completed);
        handles.push(thread::spawn(move || {
            for iter in 0..50 {
                let target = format!("tool_{}", (worker + iter) % 3);
                let res = d
                    .dispatch(&target, json!({ "val": iter }), None)
                    .expect("dispatch succeeds");
                assert_eq!(res.output["echo"], json!(iter));
                c.fetch_add(1, Ordering::Relaxed);
                if iter % 10 == 0 {
                    let dyn_name = format!("dyn_{worker}");
                    d.register_handler(&dyn_name, Ok);
                    assert!(d.has_handler(&dyn_name));
                    assert!(d.remove_handler(&dyn_name));
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(completed.load(Ordering::Relaxed), 400);
    assert!(!dispatcher.event_bus().has_subscribers("tool.dispatched"));
    assert!(!dispatcher.event_bus().has_subscribers("tool.completed"));
}

#[cfg(not(feature = "python-bindings"))]
#[test]
fn dispatcher_subscribe_unsubscribe_returns_to_zero_subscriber_fast_path() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "render_frame".into(),
        dcc: "blender".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("render_frame", |_| Ok(json!({"rendered": true})));

    let seen = Arc::new(AtomicUsize::new(0));
    let seen_clone = Arc::clone(&seen);
    let sub_id = dispatcher
        .event_bus()
        .subscribe_event("tool.completed".to_string(), move |_| {
            seen_clone.fetch_add(1, Ordering::Relaxed);
        });

    dispatcher
        .dispatch("render_frame", json!({}), None)
        .unwrap();
    assert_eq!(seen.load(Ordering::Relaxed), 1);

    assert!(
        dispatcher
            .event_bus()
            .unsubscribe_event("tool.completed", sub_id)
    );
    assert!(!dispatcher.event_bus().has_subscribers("tool.completed"));

    dispatcher
        .dispatch("render_frame", json!({}), None)
        .unwrap();
    assert_eq!(seen.load(Ordering::Relaxed), 1);
}

/// A DCC-scoped registration replaces only the owning host's binding. Other
/// hosts keep their handlers, so their scoped calls still run their own
/// functions rather than a different host's replacement.
#[test]
fn scoped_registration_does_not_clobber_other_hosts() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "maya".into(),
        description: "Maya variant".into(),
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "blender".into(),
        description: "Blender variant".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);

    // Blender has a scoped handler installed during skill load.
    dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
        Ok(json!({"handler": "blender"}))
    });
    // The Maya adapter re-registers the same name under its own scope.
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));

    // Both hosts keep their own scoped handler and validation metadata.
    let blender = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "blender"}})),
        )
        .unwrap();
    assert_eq!(blender.output["handler"], "blender");
    let maya = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(maya.output["handler"], "maya");
}

/// A name-only registration must not disturb DCC-scoped bindings owned by
/// other hosts: their scoped calls keep dispatching to their own functions.
#[test]
fn name_only_registration_preserves_scoped_bindings() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "blender".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);

    // Blender owns a scoped handler installed during skill load.
    dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
        Ok(json!({"handler": "blender"}))
    });
    // A name-only registration (e.g. a legacy global handler API) follows.
    dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "global"})));

    // Blender's scoped binding survives and its scoped call runs its handler.
    assert!(dispatcher.has_handler_for_dcc("blender", "shared_op"));
    let scoped = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "blender"}})),
        )
        .unwrap();
    assert_eq!(scoped.output["handler"], "blender");
}

/// Removing all scoped handlers for a name must include the empty (untyped)
/// and `any` scopes, and report the actual number of entries removed.
#[test]
fn remove_all_scoped_handlers_includes_untyped_and_any_scopes() {
    let dispatcher = ToolDispatcher::new(ToolRegistry::new());
    dispatcher.register_handler_for_dcc("", "shared_op", |_| Ok(json!({"handler": "untyped"})));
    dispatcher.register_handler_for_dcc("any", "shared_op", |_| Ok(json!({"handler": "any"})));
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));

    assert_eq!(dispatcher.remove_all_scoped_handlers_for("shared_op"), 3);
    assert!(!dispatcher.has_handler_for_dcc("", "shared_op"));
    assert!(!dispatcher.has_handler_for_dcc("any", "shared_op"));
    assert!(!dispatcher.has_handler_for_dcc("maya", "shared_op"));
    // A second removal is a no-op and must not underflow or over-report.
    assert_eq!(dispatcher.remove_all_scoped_handlers_for("shared_op"), 0);
}

/// A Python adapter registers its replacement handler under its own DCC scope.
/// When the action's metadata is universal (`any`), dispatch must run that
/// replacement instead of a stale universal binding or another host's global
/// same-name handler.
#[test]
fn host_scoped_handler_replaces_any_scoped_universal_binding() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "any".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);

    // Skill loading installed the original universal handler.
    dispatcher.register_handler_for_dcc("any", "shared_op", |_| Ok(json!({"handler": "old"})));
    // Another host owns the global same-name handler.
    dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "blender"})));
    // The Maya adapter replaces the universal action under its own scope.
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "new"})));

    let result = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(result.output["handler"], "new");
}

/// Same replacement guarantee for an untyped (empty-DCC) universal action.
#[test]
fn host_scoped_handler_replaces_untyped_universal_binding() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);

    dispatcher.register_handler_for_dcc("", "shared_op", |_| Ok(json!({"handler": "old"})));
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "new"})));

    let result = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(result.output["handler"], "new");
}

/// A scoped lookup that misses an entry but falls back to a global-only
/// handler must still honour that global registration's enabled gate. Without
/// this, a disabled action would execute merely because its metadata lives
/// outside the requested scope.
#[test]
fn scoped_miss_global_fallback_respects_disabled_action() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "global_only".into(),
        dcc: "blender".into(),
        enabled: false,
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    // Global-only registration: no scoped handler exists for this name.
    dispatcher.register_handler("global_only", |_| Ok(json!({"handler": "global"})));

    let err = dispatcher
        .dispatch(
            "global_only",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap_err();
    assert!(
        matches!(err, DispatchError::ActionDisabled { .. }),
        "expected ActionDisabled, got {err:?}"
    );
}

/// A scoped lookup that misses an entry but falls back to a global-only
/// handler must validate against that global registration's schema. Without
/// this, a payload rejected by the selected action's schema reaches the
/// handler unchecked merely because its metadata lives outside the scope.
#[test]
fn scoped_miss_global_fallback_validates_against_global_schema() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "global_only".into(),
        dcc: "blender".into(),
        input_schema: json!({
            "type": "object",
            "required": ["count"],
            "properties": { "count": { "type": "integer" } }
        }),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    // Global-only registration: no scoped handler exists for this name.
    dispatcher.register_handler("global_only", |_| Ok(json!({"handler": "global"})));

    let err = dispatcher
        .dispatch(
            "global_only",
            json!({"count": "not-an-integer"}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap_err();
    assert!(
        matches!(err, DispatchError::ValidationFailed(_)),
        "expected ValidationFailed, got {err:?}"
    );
}

/// An unscoped call must use a name-only handler installed by the host even
/// when skill loading auto-installed a script handler under the action's DCC.
/// The host's `register_handler` runs after skill load and is authoritative;
/// without this, REST calls reach the script executor and lose the handler's
/// result contract.
#[test]
fn unscoped_call_prefers_explicit_global_handler_over_skill_script_handler() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "scene_tool".into(),
        dcc: "photoshop".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    // Skill loading installs a scoped script handler first.
    dispatcher.register_handler_for_dcc("photoshop", "scene_tool", |_| {
        Ok(json!({"source": "script"}))
    });
    // The host then installs its name-only handler deliberately.
    dispatcher.register_handler("scene_tool", |_| Ok(json!({"dcc": "photoshop"})));

    let result = dispatcher.dispatch("scene_tool", json!({}), None).unwrap();
    assert_eq!(result.output["dcc"], "photoshop");

    // An explicit scoped call still reaches the skill's script handler.
    let scoped = dispatcher
        .dispatch(
            "scene_tool",
            json!({}),
            Some(json!({"dcc": {"scope": "photoshop"}})),
        )
        .unwrap();
    assert_eq!(scoped.output["source"], "script");
}
