use super::*;
use crate::testing::{
    InMemorySkillCatalog as FakeCatalog, RecordedInvocation, RecordingToolInvoker as FakeInvoker,
};
use dcc_mcp_actions::dispatcher::DispatchError;
use std::sync::Mutex;

fn sphere_action(loaded: bool) -> CatalogAction {
    CatalogAction {
        action_name: "create_sphere".into(),
        skill_name: "spheres".into(),
        dcc: "maya".into(),
        description: "Create a polygon sphere".into(),
        tags: vec!["geometry".into(), "poly".into()],
        search_aliases: Vec::new(),
        search_tokens: Vec::new(),
        input_schema: serde_json::json!({"type":"object"}),
        loaded,
        scope: "repo".into(),
        layer: None,
        path_source: "unknown".into(),
        annotations: Default::default(),
        execution: Default::default(),
        timeout_hint_secs: None,
        job_strategy: Default::default(),
        thread_affinity: Default::default(),
        enforce_thread_affinity: false,
        available_groups: Vec::new(),
        runtime: None,
        next_tools: Default::default(),
        call_examples: None,
        precomputed: Default::default(),
    }
}

fn build_service(actions: Vec<CatalogAction>) -> (SkillRestService, Arc<FakeInvoker>) {
    let cat = Arc::new(FakeCatalog::new(actions));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone());
    (svc, inv)
}

#[test]
fn slug_round_trip() {
    let s = ToolSlug::build("maya", "spheres", "create_sphere");
    let (d, sk, a) = s.parts().unwrap();
    assert_eq!((d, sk, a), ("maya", "spheres", "create_sphere"));
}

#[test]
fn slug_rejects_empty_parts() {
    assert!(ToolSlug("maya..create".into()).parts().is_none());
    assert!(ToolSlug("maya.spheres".into()).parts().is_none());
    assert!(ToolSlug(".spheres.create".into()).parts().is_none());
}

#[test]
fn search_returns_loaded_only_by_default() {
    let (svc, _) = build_service(vec![
        sphere_action(true),
        CatalogAction {
            action_name: "create_cube".into(),
            skill_name: "cubes".into(),
            loaded: false,
            ..sphere_action(true)
        },
    ]);
    let resp = svc.search(&SearchRequest::default());
    assert_eq!(resp.total, 1);
    assert_eq!(resp.hits[0].action, "create_sphere");
}

#[test]
fn search_loaded_only_false_returns_executable_next_step() {
    let mut action = sphere_action(false);
    action.available_groups = vec![SkillGroupState {
        name: "advanced".into(),
        description: "Heavier modeling tools".into(),
        tools: vec!["create_sphere".into()],
        default_active: false,
        active: Some(false),
    }];
    let (svc, _) = build_service(vec![action]);
    let resp = svc.search(&SearchRequest {
        loaded_only: false,
        ..Default::default()
    });

    assert_eq!(resp.total, 1);
    let next = resp.hits[0].next_step.as_ref().expect("next_step");
    assert_eq!(next.action, "load_skill");
    assert_eq!(next.arguments["skill_name"], "spheres");
    assert_eq!(next.arguments["dcc"], "maya");
    assert_eq!(resp.hits[0].available_groups[0].name, "advanced");
    assert_eq!(resp.hits[0].available_groups[0].active, Some(false));
}

#[test]
fn search_and_describe_surface_safety_and_execution_metadata() {
    let mut action = sphere_action(true);
    action.action_name = "ui_control__act".into();
    action.skill_name = "ui-control".into();
    action.annotations.read_only_hint = Some(false);
    action.annotations.destructive_hint = Some(false);
    action.annotations.idempotent_hint = Some(false);
    action.timeout_hint_secs = Some(5);
    action.job_strategy = dcc_mcp_models::JobStrategy::Chunked;
    let (svc, _) = build_service(vec![action]);

    let search = svc.search(&SearchRequest {
        query: Some("ui_control".into()),
        ..Default::default()
    });
    let hit = &search.hits[0];
    assert_eq!(hit.annotations.as_ref().unwrap()["readOnlyHint"], false);
    assert_eq!(
        hit.metadata.as_ref().unwrap()["dcc"]["timeoutHintSecs"],
        serde_json::json!(5)
    );
    assert_eq!(
        hit.metadata.as_ref().unwrap()["dcc"]["jobStrategy"],
        "chunked"
    );

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: hit.slug.clone(),
            include_schema: true,
        })
        .expect("describe");
    assert_eq!(desc.annotations["readOnlyHint"], false);
    assert_eq!(desc.metadata.as_ref().unwrap()["dcc"]["execution"], "sync");
    assert_eq!(
        desc.metadata.as_ref().unwrap()["dcc"]["jobStrategy"],
        "chunked"
    );
    assert_eq!(desc.metadata.as_ref().unwrap()["dcc"]["risk"], "mutation");
}

#[test]
fn timeout_hinted_sync_action_keeps_sync_rest_dispatch() {
    let mut action = sphere_action(true);
    action.timeout_hint_secs = Some(5);

    assert!(!super::should_dispatch_async(None, &action));
}

#[test]
fn short_sync_action_keeps_sync_rest_dispatch() {
    let action = sphere_action(true);

    assert!(!super::should_dispatch_async(None, &action));
}

#[test]
fn search_and_describe_surface_runtime_metadata() {
    let mut action = sphere_action(true);
    action.runtime = Some(dcc_mcp_models::SkillRuntimeSummary {
        state: dcc_mcp_models::SkillRuntimeState::Degraded,
        available: 0,
        degraded: 1,
        missing: 0,
        total: 1,
    });
    let (svc, _) = build_service(vec![action]);

    let search = svc.search(&SearchRequest {
        query: Some("sphere".into()),
        ..Default::default()
    });
    let metadata = search.hits[0].metadata.as_ref().expect("metadata");
    assert_eq!(metadata["runtime"]["state"], "degraded");

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: search.hits[0].slug.clone(),
            include_schema: false,
        })
        .expect("describe");
    assert_eq!(desc.metadata.as_ref().unwrap()["runtime"]["degraded"], 1);
}

#[test]
fn describe_surfaces_next_tools_both_branches() {
    // Authoring a tool with next-tools must expose BOTH branches at
    // describe-time so an agent can pre-plan success + failure recovery
    // (issue #1408). The flat `dcc.next_tools` key mirrors the post-call
    // `_meta` convention so agents look in the same place.
    let mut action = sphere_action(true);
    action.next_tools = dcc_mcp_models::NextTools {
        on_success: vec!["validate_naming".into(), "inspect_usd".into()],
        on_failure: vec!["dcc_diagnostics__screenshot".into()],
    };
    let (svc, _) = build_service(vec![action]);

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            include_schema: false,
        })
        .expect("describe");
    let next = &desc.metadata.as_ref().expect("metadata")["dcc.next_tools"];
    assert_eq!(
        next["on_success"],
        serde_json::json!(["validate_naming", "inspect_usd"])
    );
    assert_eq!(
        next["on_failure"],
        serde_json::json!(["dcc_diagnostics__screenshot"])
    );
}

#[test]
fn describe_omits_next_tools_when_none_declared() {
    // No follow-ups declared → the `dcc.next_tools` key must be absent so
    // the describe payload stays lean.
    let (svc, _) = build_service(vec![sphere_action(true)]);

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            include_schema: false,
        })
        .expect("describe");
    if let Some(metadata) = desc.metadata.as_ref() {
        assert!(metadata.get("dcc.next_tools").is_none());
    }
}

#[test]
fn describe_surfaces_call_examples_in_dcc_metadata() {
    let mut action = sphere_action(true);
    action.call_examples = Some(vec![dcc_mcp_models::CallExample {
        arguments: serde_json::json!({
            "radius": 5.0,
            "subdivisionsX": 32,
            "subdivisionsY": 32
        }),
        note: Some("Create a high-res sphere".into()),
    }]);
    let (svc, _) = build_service(vec![action]);

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            include_schema: false,
        })
        .expect("describe");
    let examples = &desc.metadata.as_ref().expect("metadata")["dcc"]["call_examples"];
    assert_eq!(examples[0]["arguments"]["radius"], serde_json::json!(5.0));
    assert_eq!(
        examples[0]["arguments"]["subdivisionsX"],
        serde_json::json!(32)
    );
    assert_eq!(examples[0]["note"], "Create a high-res sphere");
}

#[test]
fn search_metadata_keeps_call_examples_behind_describe() {
    let mut action = sphere_action(true);
    action.timeout_hint_secs = Some(5);
    action.call_examples = Some(vec![dcc_mcp_models::CallExample {
        arguments: serde_json::json!({"radius": 5.0}),
        note: Some("Create a sphere".into()),
    }]);
    let (svc, _) = build_service(vec![action]);

    let search = svc.search(&SearchRequest {
        query: Some("sphere".into()),
        ..Default::default()
    });
    let metadata = search.hits[0].metadata.as_ref().expect("metadata");
    assert_eq!(metadata["dcc"]["timeoutHintSecs"], serde_json::json!(5));
    assert!(metadata["dcc"].get("call_examples").is_none());
}

#[test]
fn load_skill_then_search_makes_action_callable() {
    let (svc, _) = build_service(vec![sphere_action(false)]);

    let loaded = svc
        .load_skill(&LoadSkillRequest {
            skill_name: "spheres".into(),
        })
        .unwrap();
    assert_eq!(loaded.actions, vec!["create_sphere"]);

    let resp = svc.search(&SearchRequest::default());
    assert_eq!(resp.total, 1);
    assert!(resp.hits[0].loaded);
    assert!(resp.hits[0].next_step.is_none());
}

#[test]
fn search_query_matches_description() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let req = SearchRequest {
        query: Some("polygon".into()),
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 1);
    let req = SearchRequest {
        query: Some("quaternion".into()),
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 0);
}

#[test]
fn search_matches_aliases_and_schema_tokens_without_schema_expansion() {
    let mut maya = sphere_action(true);
    maya.search_aliases = vec!["primitive ball".into()];
    maya.input_schema = serde_json::json!({
        "type": "object",
        "properties": {
            "radius": {"type": "number", "description": "Sphere radius in scene units"}
        },
        "required": ["radius"]
    });
    maya.search_tokens = vec!["schema:radius".into(), "required:radius".into()];

    let photoshop = CatalogAction {
        action_name: "resize_canvas".into(),
        skill_name: "photoshop-canvas".into(),
        dcc: "photoshop".into(),
        description: "Resize the active document canvas".into(),
        tags: vec!["image".into()],
        search_aliases: vec!["document bounds".into()],
        search_tokens: vec![
            "schema:width_pixels".into(),
            "required:height_pixels".into(),
        ],
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "width_pixels": {"type": "integer"},
                "height_pixels": {"type": "integer"}
            },
            "required": ["height_pixels"]
        }),
        loaded: true,
        scope: "repo".into(),
        layer: None,
        path_source: "unknown".into(),
        annotations: Default::default(),
        execution: Default::default(),
        timeout_hint_secs: None,
        job_strategy: Default::default(),
        thread_affinity: Default::default(),
        enforce_thread_affinity: false,
        available_groups: Vec::new(),
        runtime: None,
        next_tools: Default::default(),
        call_examples: None,
        precomputed: Default::default(),
    };

    let (svc, _) = build_service(vec![maya, photoshop]);

    let alias_hits = svc.search(&SearchRequest {
        query: Some("primitive ball".into()),
        ..Default::default()
    });
    assert_eq!(alias_hits.total, 1);
    assert_eq!(alias_hits.hits[0].action, "create_sphere");
    assert_eq!(
        alias_hits.hits[0].metadata.as_ref().unwrap()["dcc"]["searchAliases"],
        serde_json::json!(["primitive ball"])
    );

    let schema_hits = svc.search(&SearchRequest {
        query: Some("width_pixels".into()),
        dcc_type: Some("photoshop".into()),
        ..Default::default()
    });
    assert_eq!(schema_hits.total, 1);
    assert_eq!(schema_hits.hits[0].action, "resize_canvas");
    assert_eq!(
        schema_hits.hits[0].metadata.as_ref().unwrap()["dcc"]["searchTokens"],
        serde_json::json!(["schema:width_pixels", "required:height_pixels"])
    );

    let serialized = serde_json::to_string(&schema_hits.hits[0]).unwrap();
    assert!(
        !serialized.contains("input_schema"),
        "search hits must stay compact and keep full schemas behind describe"
    );
}

#[test]
fn search_dcc_filter_is_case_insensitive() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let req = SearchRequest {
        dcc_type: Some("MAYA".into()),
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 1);
}

#[test]
fn search_tags_are_anded() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let req = SearchRequest {
        tags: vec!["geometry".into(), "poly".into()],
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 1);
    let req = SearchRequest {
        tags: vec!["geometry".into(), "rig".into()],
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 0);
}

#[test]
fn search_limit_caps_hits() {
    let mut many = Vec::new();
    for i in 0..5 {
        let mut a = sphere_action(true);
        a.action_name = format!("create_{i}");
        many.push(a);
    }
    let (svc, _) = build_service(many);
    let req = SearchRequest {
        limit: Some(2),
        ..Default::default()
    };
    assert_eq!(svc.search(&req).total, 2);
}

#[test]
fn describe_returns_schema_when_asked() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let slug = ToolSlug::build("maya", "spheres", "create_sphere");
    let d = svc
        .describe(&DescribeRequest {
            tool_slug: slug.clone(),
            include_schema: true,
        })
        .unwrap();
    assert!(d.input_schema.is_some());
    let d = svc
        .describe(&DescribeRequest {
            tool_slug: slug,
            include_schema: false,
        })
        .unwrap();
    assert!(d.input_schema.is_none());
}

#[test]
fn missing_tool_schema_does_not_run_python_by_default() {
    use dcc_mcp_actions::ToolRegistry;
    use dcc_mcp_skills::SkillCatalog;
    use std::sync::Arc;

    struct TempSkillDir {
        root: std::path::PathBuf,
    }

    impl Drop for TempSkillDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    let skill_dir = TempSkillDir {
        root: std::env::temp_dir().join(format!(
            "dcc-mcp-rest-missing-schema-{}",
            uuid::Uuid::new_v4()
        )),
    };
    std::fs::create_dir_all(skill_dir.root.join("scripts")).unwrap();
    let counter = skill_dir.root.join("counter.txt");
    std::fs::write(&counter, "0").unwrap();
    std::fs::write(
        skill_dir.root.join("SKILL.md"),
        r#"---
name: auto-schema-skill
description: Generates schema from a Python signature.
allowed-tools: python
metadata:
  dcc-mcp:
    dcc: maya
    version: "1.0.0"
    tools: tools.yaml
---

# Auto Schema Skill
"#,
    )
    .unwrap();
    std::fs::write(
        skill_dir.root.join("tools.yaml"),
        r#"tools:
  - name: set_timeline
    description: Set the playback timeline range.
    source_file: scripts/set_timeline.py
"#,
    )
    .unwrap();
    let counter_literal = counter.to_string_lossy().replace('\\', "/");
    std::fs::write(
        skill_dir.root.join("scripts").join("set_timeline.py"),
        format!(
            r#"
from pathlib import Path

counter = Path(r"{counter_literal}")
counter.write_text(str(int(counter.read_text() or "0") + 1))


def main(start_frame: int, end_frame: int, playback: bool = False):
    """Set the playback timeline range."""
    pass
"#
        ),
    )
    .unwrap();

    let _introspection_env =
        dcc_mcp_test_utils::EnvVarGuard::set("DCC_MCP_ENABLE_SCHEMA_INTROSPECTION", None);
    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(registry));
    let path = skill_dir.root.to_string_lossy().into_owned();
    assert!(catalog.discover(Some(&[path]), Some("maya")) > 0);

    let catalog_src = Arc::new(CatalogSource::new(catalog));
    let actions = catalog_src.list_actions();
    let action = actions
        .iter()
        .find(|a| a.action_name == "auto_schema_skill__set_timeline")
        .expect("missing-schema tool should still be discoverable");
    assert!(!action.loaded);
    assert_eq!(action.input_schema, serde_json::json!({"type": "object"}));

    let svc = SkillRestService::new(catalog_src, Arc::new(FakeInvoker::default()));
    for _ in 0..2 {
        let search = svc.search(&SearchRequest {
            query: Some("set_timeline".into()),
            dcc_type: Some("maya".into()),
            loaded_only: false,
            ..Default::default()
        });
        let hit = search
            .hits
            .iter()
            .find(|hit| hit.action == "auto_schema_skill__set_timeline")
            .expect("search should surface the missing-schema tool");
        assert!(!hit.has_schema);
    }

    let desc = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build(
                "maya",
                "auto-schema-skill",
                "auto_schema_skill__set_timeline",
            ),
            include_schema: true,
        })
        .unwrap();
    assert_eq!(
        desc.input_schema,
        Some(serde_json::json!({"type": "object"}))
    );
    assert_eq!(std::fs::read_to_string(counter).unwrap(), "0");
}

#[test]
fn catalog_source_lists_discovered_tools_with_input_schema() {
    use dcc_mcp_actions::ToolRegistry;
    use dcc_mcp_skills::SkillCatalog;
    use std::sync::Arc;

    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let skill_dir = repo_root.join("examples/skills/multi-script");
    if !skill_dir.is_dir() {
        return;
    }

    let registry = Arc::new(ToolRegistry::new());
    let catalog = Arc::new(SkillCatalog::new(registry));
    let path = skill_dir.to_string_lossy().into_owned();
    assert!(catalog.discover(Some(&[path]), Some("python")) > 0);
    assert!(!catalog.is_loaded("multi-script"));

    let catalog_src = Arc::new(CatalogSource::new(catalog.clone()));
    let actions = catalog_src.list_actions();
    let action = actions
        .iter()
        .find(|a| a.action_name == "multi_script__action_python")
        .expect("discovered tool should be indexed before load_skill");
    assert!(!action.loaded);
    assert!(
        action
            .input_schema
            .get("properties")
            .and_then(|p| p.get("message"))
            .is_some(),
        "tools.yaml properties must survive on discovered tools"
    );

    let svc = SkillRestService::new(catalog_src, Arc::new(FakeInvoker::default()));
    let slug = ToolSlug::build("python", "multi-script", "multi_script__action_python");
    let hit = svc
        .search(&SearchRequest {
            query: Some("action_python".into()),
            tags: vec!["example".into()],
            loaded_only: false,
            ..Default::default()
        })
        .hits
        .into_iter()
        .find(|h| h.action == "multi_script__action_python")
        .expect("search should surface discovered tool");
    assert!(hit.has_schema);

    let described = svc
        .describe(&DescribeRequest {
            tool_slug: slug,
            include_schema: true,
        })
        .unwrap();
    let schema = described.input_schema.expect("describe must return schema");
    assert!(
        schema
            .get("properties")
            .and_then(|p| p.get("message"))
            .is_some()
    );
}

#[test]
fn describe_unknown_slug_is_404_class() {
    let (svc, _) = build_service(vec![]);
    let err = svc
        .describe(&DescribeRequest {
            tool_slug: ToolSlug::build("maya", "missing", "tool"),
            include_schema: true,
        })
        .unwrap_err();
    assert_eq!(err.kind, ServiceErrorKind::UnknownSlug);
}

#[tokio::test]
async fn call_rejects_unloaded_skill() {
    let (svc, _) = build_service(vec![sphere_action(false)]);
    let err = svc
        .call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            params: Value::Null,
            meta: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.kind, ServiceErrorKind::SkillNotLoaded);
}

#[test]
fn dispatch_veto_maps_to_policy_denied() {
    let err = dispatch_error_to_service_error(DispatchError::Vetoed {
        action: "delete_scene".into(),
        code: "policy_denied".into(),
        reason: "destructive tools are disabled".into(),
    });

    assert_eq!(err.kind, ServiceErrorKind::PolicyDenied);
    assert_eq!(err.http_status(), 403);
    assert_eq!(err.context.as_ref().unwrap()["veto_code"], "policy_denied");
}

#[test]
fn queue_overload_maps_to_host_busy() {
    for message in [
        "host-busy",
        "queue-overloaded: depth=16/16; retry in 1s",
        "queue overloaded (depth=16/16); retry in 1s",
    ] {
        let err = dispatch_error_to_service_error(DispatchError::HandlerError(message.into()));
        assert_eq!(err.kind, ServiceErrorKind::HostBusy);
        assert_eq!(err.http_status(), 503);
    }
}

#[test]
fn split_phase_errors_preserve_structured_instance_context() {
    let err = dispatch_error_to_service_error(DispatchError::HandlerError(
        "SPLIT_PHASE_TIMEOUT: continuation timed out".into(),
    ));
    assert_eq!(err.kind, ServiceErrorKind::BackendError);
    assert_eq!(err.message, "continuation timed out");
    let context = err.context.expect("structured split-phase context");
    assert_eq!(context["layer"], "instance");
    assert_eq!(context["code"], "SPLIT_PHASE_TIMEOUT");
}

#[tokio::test]
async fn call_dispatches_and_normalises_slug() {
    let (svc, inv) = build_service(vec![sphere_action(true)]);
    inv.set_next(Ok(serde_json::json!({"created": 1})));
    let out = svc
        .call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            params: serde_json::json!({"radius": 1.5}),
            meta: None,
        })
        .await
        .unwrap();
    assert_eq!(out.slug.0, "maya.spheres.create_sphere");
    assert_eq!(out.output["created"], 1);
    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].action_name, "create_sphere");
    assert_eq!(calls[0].params["radius"], 1.5);
}

#[tokio::test]
async fn invalid_slug_format_is_bad_request() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let err = svc
        .call(&CallRequest {
            tool_slug: ToolSlug("not-a-slug".into()),
            params: Value::Null,
            meta: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.kind, ServiceErrorKind::BadRequest);
}

#[test]
fn context_snapshot_counts_loaded_skills() {
    let (svc, _) = build_service(vec![
        sphere_action(true),
        CatalogAction {
            skill_name: "cubes".into(),
            loaded: true,
            ..sphere_action(true)
        },
        CatalogAction {
            skill_name: "ghosts".into(),
            loaded: false,
            ..sphere_action(false)
        },
    ]);
    svc.update_context(|c| c.dcc = Some("maya".into()));
    let snap = svc.context_snapshot();
    assert_eq!(snap.dcc.as_deref(), Some("maya"));
    assert_eq!(snap.action_count, 3);
    assert_eq!(snap.loaded_skill_count, 2);
}

#[test]
fn context_snapshot_reads_provider_on_each_request() {
    let (svc, _) = build_service(vec![sphere_action(true)]);
    let scene = Arc::new(Mutex::new("FirstMap".to_string()));
    let provider_scene = scene.clone();
    let svc = svc.with_context_provider(Arc::new(move || ContextSnapshot {
        scene: Some(provider_scene.lock().unwrap().clone()),
        dcc: Some("unreal".into()),
        ..Default::default()
    }));

    assert_eq!(svc.context_snapshot().scene.as_deref(), Some("FirstMap"));
    *scene.lock().unwrap() = "SecondMap".to_string();
    assert_eq!(svc.context_snapshot().scene.as_deref(), Some("SecondMap"));
}

/// Regression guard against token-budget bloat on /v1/search. A
/// single hit must fit inside a strict byte budget so agents can
/// page through hundreds of tools per turn without blowing the
/// context window.
#[test]
fn search_hit_stays_under_token_budget() {
    let mut long = sphere_action(true);
    long.description = "x".repeat(5000); // absurdly long on purpose
    let (svc, _) = build_service(vec![long]);
    let resp = svc.search(&SearchRequest::default());
    let hit = &resp.hits[0];
    let serialised = serde_json::to_string(hit).unwrap();
    assert!(
        serialised.len() < crate::SEARCH_HIT_BUDGET_BYTES,
        "search hit serialised to {} bytes (>{} budget) — probable schema expansion",
        serialised.len(),
        crate::SEARCH_HIT_BUDGET_BYTES,
    );
}

/// A REST call that omits `_meta.dcc.scope` gets the configured host DCC
/// injected, so a host-scoped adapter replacement is selected on the same
/// entry the MCP route uses. Mirrors the MCP `host_dcc_type` default.
#[tokio::test]
async fn call_injects_configured_host_dcc_scope_when_absent() {
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true)]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
        params: serde_json::json!({"radius": 1.0}),
        meta: None,
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "maya");
}

/// A fully-qualified slug selects a concrete catalog entry. When two hosts
/// register the same action name, the entry's DCC must drive `_meta.dcc.scope`
/// instead of the configured host — otherwise the dispatcher runs another
/// host's same-name handler while the response cites the requested slug.
#[tokio::test]
async fn call_uses_slug_dcc_over_configured_host_for_same_name_tool() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: None,
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "blender");
}

/// The async-aware dispatch entry point must derive its scope from the same
/// catalog entry as `call`, so the job and the response cannot cite a slug
/// whose handler belongs to another host.
#[tokio::test]
async fn dispatch_call_uses_slug_dcc_over_configured_host_for_same_name_tool() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.dispatch_call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: None,
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "blender");
}

/// An explicit per-call scope wins over the configured host DCC for a
/// universal entry; the helper must not clobber a caller-supplied scope.
#[tokio::test]
async fn call_preserves_explicit_request_dcc_scope() {
    // A universal (`any`) entry has no concrete DCC, so a different explicit
    // scope is legitimate and must survive: the configured host is only a
    // fallback. Concrete entries with conflicting scopes are rejected.
    let mut universal = sphere_action(true);
    universal.dcc = "any".into();
    let cat = Arc::new(FakeCatalog::new(vec![universal]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("any", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({"dcc": {"scope": "houdini"}})),
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "houdini");
}

/// A fully-qualified slug selects a concrete entry. An explicit scope that
/// names a different DCC must be rejected before dispatch: otherwise the
/// dispatcher would run the other host's same-name tool while the response
/// still cites the requested slug.
#[tokio::test]
async fn call_rejects_explicit_scope_conflicting_with_slug_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    let err = svc
        .call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            params: serde_json::json!({}),
            meta: Some(serde_json::json!({"dcc": {"scope": "blender"}})),
        })
        .await
        .unwrap_err();

    assert_eq!(err.kind, ServiceErrorKind::BadRequest);
    assert!(err.message.contains("blender"));
    assert!(
        inv.calls().is_empty(),
        "conflicting scope must not dispatch"
    );
}

/// An invoker whose deferred execution actually takes the async branch of
/// `dispatch_call`, so conflict checks are exercised before a job is queued.
struct AsyncRecordingInvoker {
    calls: parking_lot::Mutex<Vec<RecordedInvocation>>,
    async_calls: parking_lot::Mutex<usize>,
    async_meta: parking_lot::Mutex<Option<Value>>,
}

impl Default for AsyncRecordingInvoker {
    fn default() -> Self {
        Self {
            calls: parking_lot::Mutex::new(Vec::new()),
            async_calls: parking_lot::Mutex::new(0),
            async_meta: parking_lot::Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl ToolInvoker for AsyncRecordingInvoker {
    async fn invoke(
        &self,
        action_name: &str,
        params: Value,
        meta: Option<Value>,
    ) -> Result<CallOutcome, ServiceError> {
        self.calls.lock().push(RecordedInvocation {
            action_name: action_name.to_owned(),
            params,
            meta,
        });
        Ok(CallOutcome {
            slug: ToolSlug(action_name.to_owned()),
            output: Value::Null,
            validation_skipped: false,
        })
    }

    fn invoke_async(
        &self,
        _tool_slug: &ToolSlug,
        _action_name: &str,
        _params: Value,
        meta: Option<Value>,
    ) -> Result<Option<PendingCall>, ServiceError> {
        *self.async_calls.lock() += 1;
        *self.async_meta.lock() = meta;
        Ok(Some(PendingCall::new("job-1", None)))
    }
}

/// The async-aware dispatch path must apply the same conflict rejection so a
/// pending job cannot cite a slug whose handler belongs to another host.
#[tokio::test]
async fn dispatch_call_rejects_explicit_scope_conflicting_with_slug_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(AsyncRecordingInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");

    let err = svc
        .dispatch_call(&CallRequest {
            tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
            params: serde_json::json!({}),
            // The explicit async opt-in would take the async branch; the
            // conflicting scope must be rejected before any job is queued.
            meta: Some(serde_json::json!({
                "dcc": {"scope": "blender", "async": true}
            })),
        })
        .await
        .unwrap_err();

    assert_eq!(err.kind, ServiceErrorKind::BadRequest);
    assert!(err.message.contains("blender"));
    assert_eq!(*inv.async_calls.lock(), 0, "no async job may be queued");
    assert!(
        inv.calls.lock().is_empty(),
        "conflicting scope must not dispatch"
    );
}

/// A matching explicit scope is preserved even for a concrete entry; the
/// conflict check must not reject legitimate per-call scopes.
#[tokio::test]
async fn call_preserves_matching_explicit_scope_for_concrete_entry() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({"dcc": {"scope": "blender"}})),
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "blender");
}

/// The registry looks up DCC buckets by exact key. A case-insensitive match
/// must be forwarded as the resolved entry's canonical DCC, otherwise a
/// mixed-case scope misses the concrete entry and selects a generic tool.
#[tokio::test]
async fn call_canonicalizes_mixed_case_explicit_scope_to_slug_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({"dcc": {"scope": "Blender"}})),
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "blender");
}

/// The async dispatch path must forward the same canonical key so a pending
/// job and its handler both come from the concrete entry the slug selected.
#[tokio::test]
async fn dispatch_call_canonicalizes_mixed_case_explicit_scope_to_slug_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(AsyncRecordingInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");

    svc.dispatch_call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({
            "dcc": {"scope": "Blender", "async": true}
        })),
    })
    .await
    .unwrap();

    assert_eq!(*inv.async_calls.lock(), 1);
    let meta = inv.async_meta.lock().as_ref().unwrap().clone();
    assert_eq!(meta["dcc"]["scope"], "blender");
}

/// Canonicalizing an accepted explicit scope must not depend on a configured
/// host. A host-less service still forwards a mixed-case scope as the
/// resolved entry's DCC so the case-sensitive registry reaches the concrete
/// registration instead of a generic same-name tool.
#[tokio::test]
async fn call_canonicalizes_mixed_case_explicit_scope_without_host_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone());
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({"dcc": {"scope": "Blender"}})),
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "blender");
}

/// The async dispatch path on a host-less service must canonicalize the
/// explicit scope too, so queued jobs keep the concrete entry's DCC.
#[tokio::test]
async fn dispatch_call_canonicalizes_mixed_case_explicit_scope_without_host_dcc() {
    let mut blender = sphere_action(true);
    blender.dcc = "blender".into();
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true), blender]));
    let inv = Arc::new(AsyncRecordingInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone());

    svc.dispatch_call(&CallRequest {
        tool_slug: ToolSlug::build("blender", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({
            "dcc": {"scope": "Blender", "async": true}
        })),
    })
    .await
    .unwrap();

    assert_eq!(*inv.async_calls.lock(), 1);
    let meta = inv.async_meta.lock().as_ref().unwrap().clone();
    assert_eq!(meta["dcc"]["scope"], "blender");
}

/// A non-object `dcc` in request metadata cannot carry a scope, so the
/// configured host is injected instead of leaving the call silently unscoped.
#[tokio::test]
async fn call_replaces_non_object_dcc_with_host_scope() {
    let cat = Arc::new(FakeCatalog::new(vec![sphere_action(true)]));
    let inv = Arc::new(FakeInvoker::default());
    let svc = SkillRestService::new(cat, inv.clone()).with_host_dcc_type("maya");
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: Some(serde_json::json!({"dcc": "legacy"})),
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "maya");
}

/// Without a configured host DCC, REST calls stay unscoped (legacy behavior).
#[tokio::test]
async fn call_without_host_dcc_keeps_meta_absent() {
    let (svc, inv) = build_service(vec![sphere_action(true)]);
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call(&CallRequest {
        tool_slug: ToolSlug::build("maya", "spheres", "create_sphere"),
        params: serde_json::json!({}),
        meta: None,
    })
    .await
    .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].meta.is_none());
}

/// The `/v1/dcc/{dcc_type}/call` route passes the path DCC as the scope even
/// when no host DCC is configured on the service.
#[tokio::test]
async fn dcc_backend_call_uses_path_dcc_as_scope() {
    let (svc, inv) = build_service(vec![sphere_action(true)]);
    inv.set_next(Ok(serde_json::json!({"ok": true})));

    svc.call_backend_tool_for_dcc("maya", "create_sphere", serde_json::json!({}))
        .await
        .unwrap();

    let calls = inv.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].meta.as_ref().unwrap()["dcc"]["scope"], "maya");
}
