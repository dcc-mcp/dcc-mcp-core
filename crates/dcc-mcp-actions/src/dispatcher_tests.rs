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
