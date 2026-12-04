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
