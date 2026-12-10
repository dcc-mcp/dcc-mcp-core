use super::*;
use crate::registry::ToolMeta;
use serde_json::json;

fn make_dispatcher_with_action(schema: Value) -> (ToolDispatcher, ToolRegistry) {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "test_action".into(),
        dcc: "maya".into(),
        input_schema: schema,
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg.clone());
    (dispatcher, reg)
}

// ── happy path ────────────────────────────────────────────────────────────

#[test]
fn test_dispatch_echo() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "echo".into(),
        dcc: "python".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("echo", Ok);

    let result = dispatcher
        .dispatch("echo", json!({"msg": "hello"}), None)
        .unwrap();
    assert_eq!(result.action, "echo");
    assert_eq!(result.output, json!({"msg": "hello"}));
}

#[test]
fn test_dispatch_enforces_thread_affinity_when_opted_in() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "main_only".into(),
        dcc: "maya".into(),
        thread_affinity: ThreadAffinity::Main,
        enforce_thread_affinity: true,
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("main_only", |_| Ok(json!({"ok": true})));

    let err = dispatcher
        .dispatch("main_only", json!({}), None)
        .unwrap_err();
    assert!(matches!(err, DispatchError::ThreadAffinityViolation { .. }));
    assert!(err.to_string().contains("THREAD_AFFINITY_VIOLATION"));

    let result = with_thread_affinity(ThreadAffinity::Main, || {
        dispatcher.dispatch("main_only", json!({}), None)
    })
    .unwrap();
    assert_eq!(result.output, json!({"ok": true}));
}

#[test]
fn test_dispatch_with_valid_schema() {
    let (dispatcher, _reg) = make_dispatcher_with_action(json!({
        "type": "object",
        "required": ["radius"],
        "properties": { "radius": { "type": "number", "minimum": 0.0 } }
    }));
    dispatcher.register_handler("test_action", |params| {
        let r = params["radius"].as_f64().unwrap_or(1.0);
        Ok(json!({ "created": true, "radius": r }))
    });

    let result = dispatcher
        .dispatch("test_action", json!({"radius": 5.0}), None)
        .unwrap();
    assert_eq!(result.output["radius"], json!(5.0));
    assert!(!result.validation_skipped);
}

#[cfg(not(feature = "python-bindings"))]
#[test]
fn test_dispatch_emits_tool_lifecycle_events() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "echo".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-core".into()),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("echo", Ok);

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let _id = dispatcher
        .event_bus()
        .subscribe_event("tool.*".to_string(), move |event| {
            captured
                .lock()
                .unwrap()
                .push((event.name.clone(), event.attributes.clone()));
        });

    let result = dispatcher
        .dispatch("echo", json!({"msg": "hello"}), None)
        .unwrap();
    assert_eq!(result.output, json!({"msg": "hello"}));

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].0, "tool.dispatched");
    assert_eq!(events[0].1["tool_slug"], "echo");
    assert_eq!(events[0].1["skill_name"], "maya-core");
    assert_eq!(events[0].1["dcc_type"], "maya");
    assert_eq!(events[1].0, "tool.completed");
    assert_eq!(events[1].1["result_success"], true);
}

#[cfg(not(feature = "python-bindings"))]
#[test]
fn test_dispatch_before_hook_veto_blocks_handler() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "delete_scene".into(),
        dcc: "maya".into(),
        skill_name: Some("maya-danger".into()),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    let handler_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handler_called_clone = Arc::clone(&handler_called);
    dispatcher.register_handler("delete_scene", move |_| {
        handler_called_clone.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(json!({"deleted": true}))
    });

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let _id = dispatcher
        .event_bus()
        .subscribe_event("tool.*".to_string(), move |event| {
            captured
                .lock()
                .unwrap()
                .push((event.name.clone(), event.attributes.clone()));
        });
    let _before = dispatcher
        .event_bus()
        .before("tool.dispatched".to_string(), |event| {
            assert_eq!(event.attributes["tool_slug"], "delete_scene");
            Some(crate::events::EventVeto::with_code(
                "policy_denied",
                "destructive tools are disabled",
            ))
        })
        .unwrap();

    let err = dispatcher
        .dispatch("delete_scene", json!({}), None)
        .unwrap_err();

    assert!(matches!(
        err,
        DispatchError::Vetoed {
            ref action,
            ref code,
            ..
        } if action == "delete_scene" && code == "policy_denied"
    ));
    assert!(!handler_called.load(std::sync::atomic::Ordering::Relaxed));
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "tool.failed");
    assert_eq!(events[0].1["error_kind"], "event_vetoed");
    assert_eq!(events[0].1["veto_code"], "policy_denied");
}

#[cfg(not(feature = "python-bindings"))]
#[test]
fn test_dispatch_completed_event_respects_success_false_payload() {
    let reg = ToolRegistry::new();
    reg.register_action(ToolMeta {
        name: "soft_fail".into(),
        dcc: "maya".into(),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("soft_fail", |_| {
        Ok(json!({
            "success": false,
            "message": "tool reported a domain failure"
        }))
    });

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let _id = dispatcher
        .event_bus()
        .subscribe_event("tool.*".to_string(), move |event| {
            captured
                .lock()
                .unwrap()
                .push((event.name.clone(), event.attributes.clone()));
        });

    let result = dispatcher.dispatch("soft_fail", json!({}), None).unwrap();
    assert_eq!(result.output["success"], false);

    let events = events.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["tool.dispatched", "tool.completed"]
    );
    assert_eq!(events[1].1["result_success"], false);
}

#[cfg(not(feature = "python-bindings"))]
#[test]
fn test_dispatch_validation_failure_emits_tool_failed() {
    let (dispatcher, _reg) = make_dispatcher_with_action(json!({
        "type": "object",
        "required": ["radius"]
    }));
    dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let _id = dispatcher
        .event_bus()
        .subscribe_event("tool.*".to_string(), move |event| {
            captured
                .lock()
                .unwrap()
                .push((event.name.clone(), event.attributes.clone()));
        });

    let err = dispatcher
        .dispatch("test_action", json!({}), None)
        .unwrap_err();
    assert!(matches!(err, DispatchError::ValidationFailed(_)));

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "tool.failed");
    assert_eq!(events[0].1["tool_slug"], "test_action");
    assert_eq!(events[0].1["error_kind"], "validation_failed");
    assert_eq!(events[0].1["result_success"], false);
}

#[test]
fn test_dispatch_empty_schema_skips_validation() {
    let (dispatcher, _reg) = make_dispatcher_with_action(json!({}));
    dispatcher.register_handler("test_action", |_params| Ok(json!("ok")));

    let result = dispatcher
        .dispatch("test_action", json!({"anything": "goes"}), None)
        .unwrap();
    assert!(result.validation_skipped);
}

#[test]
fn test_dispatch_no_metadata_skips_validation() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("orphan", |_| Ok(json!("no meta needed")));

    let result = dispatcher.dispatch("orphan", json!(null), None).unwrap();
    assert!(result.validation_skipped);
}

// ── error paths ───────────────────────────────────────────────────────────

#[test]
fn test_dispatch_handler_not_found() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);

    let err = dispatcher.dispatch("missing", json!({}), None).unwrap_err();
    assert!(matches!(err, DispatchError::HandlerNotFound(_)));
    assert!(err.to_string().contains("missing"));
}

#[test]
fn test_dispatch_validation_fails_missing_required() {
    let (dispatcher, _reg) = make_dispatcher_with_action(json!({
        "type": "object",
        "required": ["radius"]
    }));
    dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

    let err = dispatcher
        .dispatch("test_action", json!({}), None)
        .unwrap_err();
    assert!(matches!(err, DispatchError::ValidationFailed(_)));
    assert!(err.to_string().contains("radius"));
}

#[test]
fn test_dispatch_validation_fails_type_mismatch() {
    let (dispatcher, _reg) = make_dispatcher_with_action(json!({
        "type": "object",
        "properties": { "x": { "type": "number" } }
    }));
    dispatcher.register_handler("test_action", |_| Ok(json!("ok")));

    let err = dispatcher
        .dispatch("test_action", json!({"x": "not_a_number"}), None)
        .unwrap_err();
    assert!(matches!(err, DispatchError::ValidationFailed(_)));
}

#[test]
fn test_dispatch_handler_error() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("failing", |_| Err("something went wrong".into()));

    let err = dispatcher.dispatch("failing", json!({}), None).unwrap_err();
    assert!(matches!(err, DispatchError::HandlerError(_)));
    assert!(err.to_string().contains("something went wrong"));
}

// ── handler management ────────────────────────────────────────────────────

#[test]
fn test_has_handler() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    assert!(!dispatcher.has_handler("my_action"));
    dispatcher.register_handler("my_action", |_| Ok(json!(null)));
    assert!(dispatcher.has_handler("my_action"));
}

#[test]
fn test_handler_count() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    assert_eq!(dispatcher.handler_count(), 0);
    dispatcher.register_handler("a", |_| Ok(json!(null)));
    dispatcher.register_handler("b", |_| Ok(json!(null)));
    assert_eq!(dispatcher.handler_count(), 2);
}

#[test]
fn test_handler_names_sorted() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("zz", |_| Ok(json!(null)));
    dispatcher.register_handler("aa", |_| Ok(json!(null)));
    dispatcher.register_handler("mm", |_| Ok(json!(null)));

    let names = dispatcher.handler_names();
    assert_eq!(names, vec!["aa", "mm", "zz"]);
}

#[test]
fn test_remove_handler() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("to_remove", |_| Ok(json!(null)));
    assert!(dispatcher.has_handler("to_remove"));
    assert!(dispatcher.remove_handler("to_remove"));
    assert!(!dispatcher.has_handler("to_remove"));
    assert!(!dispatcher.remove_handler("to_remove")); // second time returns false
}

#[test]
fn test_replace_handler() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handler("action", |_| Ok(json!("v1")));
    dispatcher.register_handler("action", |_| Ok(json!("v2")));

    let result = dispatcher.dispatch("action", json!({}), None).unwrap();
    assert_eq!(result.output, json!("v2"));
}

#[test]
fn test_register_handlers_batch() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    dispatcher.register_handlers([
        ("a", (|_: Value| Ok(json!(1))) as fn(Value) -> _),
        ("b", |_| Ok(json!(2))),
        ("c", |_| Ok(json!(3))),
    ]);
    assert_eq!(dispatcher.handler_count(), 3);
    assert!(dispatcher.has_handler("a"));
    assert!(dispatcher.has_handler("c"));
}

// ── clone / debug ─────────────────────────────────────────────────────────

#[test]
fn test_dispatcher_clone_shares_handlers() {
    let reg = ToolRegistry::new();
    let d1 = ToolDispatcher::new(reg);
    d1.register_handler("shared", |_| Ok(json!("ok")));
    let d2 = d1.clone();
    // Both share the same Arc<DashMap<...>> handler map
    assert!(d2.has_handler("shared"));
}

#[test]
fn test_dispatcher_debug() {
    let reg = ToolRegistry::new();
    let dispatcher = ToolDispatcher::new(reg);
    let s = format!("{dispatcher:?}");
    assert!(s.contains("ToolDispatcher"));
}

// ── dispatch_error display ────────────────────────────────────────────────

#[test]
fn test_dispatch_error_display_handler_not_found() {
    let err = DispatchError::HandlerNotFound("my_fn".into());
    assert!(err.to_string().contains("my_fn"));
}

#[test]
fn test_dispatch_error_display_validation() {
    let err = DispatchError::ValidationFailed("field missing".into());
    assert!(err.to_string().contains("validation failed"));
}

#[test]
fn test_dispatch_error_display_metadata_not_found() {
    let err = DispatchError::MetadataNotFound("x".into());
    assert!(err.to_string().contains("x"));
}

#[test]
fn test_dispatch_error_is_error() {
    let err: Box<dyn std::error::Error> = Box::new(DispatchError::HandlerNotFound("x".into()));
    assert!(!err.to_string().is_empty());
}

// ── _meta injection tests ──────────────────────────────────────────

#[test]
fn meta_is_injected_after_validation() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "test_tool".into(),
        dcc: "maya".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"name": {"type": "string"}},
        }),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry.clone());
    dispatcher.register_handler("test_tool", |params| {
        let meta = params.get("_meta");
        assert!(
            meta.is_some(),
            "_meta should be injected when meta is provided"
        );
        assert_eq!(meta.unwrap()["allowed_key"], "value1");
        Ok(json!({"status": "ok"}))
    });
    let meta = json!({"allowed_key": "value1"});
    let result = dispatcher
        .dispatch("test_tool", json!({"name": "test"}), Some(meta))
        .unwrap();
    assert_eq!(result.output["status"], "ok");
}

#[test]
fn no_meta_no_injection_backward_compatible() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "test_tool".into(),
        dcc: "maya".into(),
        input_schema: json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry.clone());
    dispatcher.register_handler("test_tool", |params| {
        assert!(
            params.get("_meta").is_none(),
            "_meta should NOT be present when meta is None"
        );
        Ok(json!({"status": "ok"}))
    });
    let result = dispatcher
        .dispatch("test_tool", json!({"name": "test"}), None)
        .unwrap();
    assert_eq!(result.output["status"], "ok");
}

#[test]
fn additional_properties_false_still_works_with_meta() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "strict_tool".into(),
        dcc: "maya".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"radius": {"type": "number"}},
            "required": ["radius"],
            "additionalProperties": false,
        }),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry.clone());
    dispatcher.register_handler("strict_tool", |params| {
        // Handler receives _meta injected AFTER validation
        assert!(params.get("_meta").is_some());
        // The declared property still works
        assert_eq!(params["radius"], 2.0);
        Ok(json!({"created": true}))
    });
    let meta = json!({"agent_context": {"session_id": "123"}});
    // This should pass validation (no _meta during validation), then handler gets _meta
    let result = dispatcher
        .dispatch("strict_tool", json!({"radius": 2.0}), Some(meta))
        .unwrap();
    assert_eq!(result.output["created"], true);
}

#[test]
fn meta_is_not_injected_when_params_is_not_object() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "array_tool".into(),
        dcc: "maya".into(),
        input_schema: json!({"type": "array", "items": {"type": "number"}}),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry.clone());
    dispatcher.register_handler("array_tool", |params| {
        // params is an array, not an object, so _meta is not injected
        assert!(params.as_array().is_some());
        Ok(json!({"handled": true}))
    });
    let meta = json!({"agent_context": {"session_id": "123"}});
    let result = dispatcher
        .dispatch("array_tool", json!([1, 2, 3]), Some(meta))
        .unwrap();
    assert_eq!(result.output["handled"], true);
}

#[test]
fn dcc_scope_selects_the_scoped_handler_and_schema() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "maya".into(),
        description: "Maya variant".into(),
        input_schema: json!({"type": "object", "properties": {"from_maya": {"type": "boolean"}}}),
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "blender".into(),
        description: "Blender variant".into(),
        input_schema: json!({"type": "object", "properties": {"from_blender": {"type": "boolean"}}}),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "global"})));
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));

    // A scoped call runs the scoped handler and validates its schema.
    let result = dispatcher
        .dispatch(
            "shared_op",
            json!({"from_maya": true}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(result.output["handler"], "maya");

    // Unscoped calls use the global metadata winner (Blender). Blender owns
    // no callback of its own, so the call must fail instead of borrowing
    // Maya's same-name handler and pairing it with Blender's metadata.
    let err = dispatcher
        .dispatch("shared_op", json!({}), None)
        .unwrap_err();
    assert!(
        matches!(err, DispatchError::HandlerNotFound(_)),
        "expected HandlerNotFound, got {err:?}"
    );
}

#[test]
fn scoped_any_action_uses_matching_handler_not_global_last_registration() {
    let registry = ToolRegistry::new();
    // Maya has no dedicated entry: the scoped lookup resolves `any`.
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "any".into(),
        description: "Universal variant".into(),
        input_schema: json!({"type": "object", "properties": {"universal": {"type": "boolean"}}}),
        ..Default::default()
    });
    // Blender registered last and owns the global handler under this name.
    registry.register_action(ToolMeta {
        name: "shared_op".into(),
        dcc: "blender".into(),
        description: "Blender variant".into(),
        input_schema: json!({"type": "object", "properties": {"blender_only": {"type": "boolean"}}}),
        ..Default::default()
    });
    let dispatcher = ToolDispatcher::new(registry);
    dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "global"})));
    dispatcher.register_handler_for_dcc("any", "shared_op", |_| Ok(json!({"handler": "any"})));

    // Resolving to `any` must run the `any` handler and validate its
    // schema, not the last globally registered Blender handler.
    let result = dispatcher
        .dispatch(
            "shared_op",
            json!({"universal": true}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap();
    assert_eq!(result.output["handler"], "any");
}

/// A resolved entry without a matching scoped handler must fail rather
/// than silently run another host's global same-name handler. This covers
/// the runtime SDK path, which registers metadata for a DCC but installs
/// the handler only into the global map.
#[test]
fn scoped_call_without_matching_handler_does_not_use_another_host_handler() {
    let registry = ToolRegistry::new();
    // Blender owns the global handler and a scoped handler for its host.
    // Maya resolves its own metadata but has no handler at its key.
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
    dispatcher.register_handler("shared_op", |_| Ok(json!({"handler": "blender"})));
    dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
        Ok(json!({"handler": "blender"}))
    });

    let err = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap_err();
    assert!(
        matches!(err, DispatchError::HandlerNotFound(_)),
        "expected HandlerNotFound, got {err:?}"
    );
}

/// After a scoped entry is unloaded, a call still carrying that scope must
/// not silently validate against and run the surviving global same-name
/// entry from a different host. A scoped metadata lookup does not fall back
/// to the global name map, so the call fails instead.
#[test]
fn scoped_call_after_unload_does_not_fall_back_to_global_from_another_host() {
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
    let dispatcher = ToolDispatcher::new(registry.clone());
    dispatcher.register_handler_for_dcc("maya", "shared_op", |_| Ok(json!({"handler": "maya"})));
    dispatcher.register_handler_for_dcc("blender", "shared_op", |_| {
        Ok(json!({"handler": "blender"}))
    });

    // Unload the Maya skill; the global slot now holds Blender's entry.
    assert!(registry.unregister("shared_op", Some("maya")));

    // A Maya-scoped call must not run Blender's surviving global tool.
    let err = dispatcher
        .dispatch(
            "shared_op",
            json!({}),
            Some(json!({"dcc": {"scope": "maya"}})),
        )
        .unwrap_err();
    assert!(
        matches!(err, DispatchError::HandlerNotFound(_)),
        "expected HandlerNotFound, got {err:?}"
    );

    // An unscoped call keeps working against the surviving Blender entry.
    let result = dispatcher.dispatch("shared_op", json!({}), None).unwrap();
    assert_eq!(result.output["handler"], "blender");
}

/// A Skill with no declared DCC gets the default `python` scope. When the
/// host adapter replaces its handler under its own DCC, a scoped call must
/// run the replacement, not the stale original script binding.
#[test]
fn default_python_skill_uses_the_host_handler_override() {
    let registry = ToolRegistry::new();
    registry.register_action(ToolMeta {
        name: "scene_preflight__read_objects".into(),
        dcc: dcc_mcp_naming::DEFAULT_DCC.into(),
        ..Default::default()
    });
    assert_eq!(
        registry
            .get_action("scene_preflight__read_objects", Some("blender"))
            .unwrap()
            .dcc,
        "python"
    );
    let dispatcher = ToolDispatcher::new(registry);
    dispatcher.register_handler_for_dcc("python", "scene_preflight__read_objects", |_| {
        Ok(json!({"handler": "original_script"}))
    });
    dispatcher.register_handler_for_dcc("blender", "scene_preflight__read_objects", |_| {
        Ok(json!({"handler": "host_replacement"}))
    });

    let output = dispatcher
        .dispatch(
            "scene_preflight__read_objects",
            json!({}),
            Some(json!({"dcc": {"scope": "blender"}})),
        )
        .unwrap()
        .output;
    assert_eq!(output["handler"], "host_replacement");
}
