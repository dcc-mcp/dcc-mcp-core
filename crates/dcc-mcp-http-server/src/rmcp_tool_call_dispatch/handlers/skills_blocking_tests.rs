//! Regression tests verifying skill-lifecycle MCP tools offload blocking hooks (`R2-P0-7`).

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use dcc_mcp_actions::{ToolDispatcher, ToolRegistry};
use dcc_mcp_models::{SkillMetadata, ToolDeclaration};
use dcc_mcp_skills::SkillCatalog;
use serde_json::json;

use crate::rmcp_tool_call_dispatch::dispatch_rmcp_tool_call;
use crate::rmcp_tool_call_dispatch::helpers::ready_context;
use crate::server_state::ServerState;

#[tokio::test(flavor = "current_thread")]
async fn load_skill_blocking_hook_does_not_stall_current_thread_runtime() {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));

    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let release_rx = Arc::new(Mutex::new(release_rx));

    catalog.add_skill(SkillMetadata {
        name: "maya-rigging".to_string(),
        dcc: "maya".to_string(),
        description: "Maya rigging toolkit".to_string(),
        tools: vec![ToolDeclaration {
            name: "create_ik".to_string(),
            description: "Create IK handle".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });
    catalog.set_skill_load_transform(move |metadata| {
        let _ = entered_tx.send(metadata.name.clone());
        let _ = release_rx.lock().unwrap().recv();
        Ok(metadata)
    });

    let state = Arc::new(ServerState::builder(registry, dispatcher, catalog).build());
    let ctx = ready_context();

    let load_state = Arc::clone(&state);
    let load_ctx = ctx.clone();
    let load_task = tokio::spawn(async move {
        dispatch_rmcp_tool_call(
            &load_state,
            &load_ctx,
            None,
            "load_skill",
            Some(json!({"skill_name": "maya-rigging"})),
            None,
        )
        .await
    });

    let skill_name =
        tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
            .await
            .unwrap()
            .expect("skill_load_transform did not run");
    assert_eq!(skill_name, "maya-rigging");

    // While load_skill is blocked inside skill_load_transform, a concurrent
    // async MCP call (`jobs_get_status`) on the same `current_thread` runtime
    // must still make immediate progress.
    let concurrent = tokio::time::timeout(
        Duration::from_millis(100),
        dispatch_rmcp_tool_call(
            &state,
            &ctx,
            None,
            "jobs_get_status",
            Some(json!({"job_id": "nonexistent"})),
            None,
        ),
    )
    .await
    .expect("concurrent async task stalled while load_skill was blocked")
    .expect("jobs_get_status returned Err");
    assert!(concurrent.is_error);

    release_tx.send(()).unwrap();
    let loaded = tokio::time::timeout(Duration::from_secs(2), load_task)
        .await
        .expect("load_skill did not complete after releasing hook")
        .unwrap()
        .expect("load_skill returned Err");
    assert!(!loaded.is_error, "{loaded:?}");
}
