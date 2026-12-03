//! Integration tests proving REST handlers offload blocking work (`R1-P0-1`, `R2-P0-7`).

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use axum_test::TestServer;
use dcc_mcp_actions::{ToolDispatcher, ToolRegistry};
use dcc_mcp_models::{SkillMetadata, ToolDeclaration};
use dcc_mcp_skill_rest::{
    ResourceContent, ResourceListEntry, ResourceProvider, ResourceReadResponse, ServiceError,
    SkillRestConfig, SkillRestService, build_skill_rest_router,
};
use dcc_mcp_skills::SkillCatalog;
use serde_json::{Value, json};

struct BlockingResourceProvider {
    entered: mpsc::SyncSender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl ResourceProvider for BlockingResourceProvider {
    fn list(&self) -> Vec<ResourceListEntry> {
        let _ = self.entered.send(());
        let _ = self.release.lock().unwrap().recv();
        vec![ResourceListEntry {
            uri: "photoshop://document/active".to_string(),
            name: "Active PSD".to_string(),
            description: Some("Active Photoshop document".to_string()),
            mime_type: Some("application/json".to_string()),
        }]
    }

    fn read(&self, uri: &str) -> Result<ResourceReadResponse, ServiceError> {
        Ok(ResourceReadResponse {
            contents: vec![ResourceContent {
                uri: uri.to_string(),
                mime_type: Some("application/json".to_string()),
                text: Some("{\"layers\":[]}".to_string()),
                blob: None,
            }],
        })
    }
}

#[tokio::test(flavor = "current_thread")]
async fn current_thread_rest_call_load_and_resources_do_not_stall_healthz() {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        Arc::clone(&registry),
        Arc::clone(&dispatcher),
    ));

    let (call_entered_tx, call_entered_rx) = mpsc::sync_channel(1);
    let (call_release_tx, call_release_rx) = mpsc::sync_channel(1);
    let call_release_rx = Arc::new(Mutex::new(call_release_rx));

    let (load_entered_tx, load_entered_rx) = mpsc::sync_channel(1);
    let (load_release_tx, load_release_rx) = mpsc::sync_channel(1);
    let load_release_rx = Arc::new(Mutex::new(load_release_rx));

    let (res_entered_tx, res_entered_rx) = mpsc::sync_channel(1);
    let (res_release_tx, res_release_rx) = mpsc::sync_channel(1);

    catalog.add_skill(SkillMetadata {
        name: "maya-anim".to_string(),
        dcc: "maya".to_string(),
        description: "Maya animation".to_string(),
        tools: vec![ToolDeclaration {
            name: "bake_keys".to_string(),
            description: "Bake animation keys".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });
    catalog.load_skill("maya-anim").unwrap();

    dispatcher.register_handler("maya_anim__bake_keys", move |_params: Value| {
        let _ = call_entered_tx.send(());
        let _ = call_release_rx.lock().unwrap().recv();
        Ok(json!({"baked": true}))
    });

    catalog.add_skill(SkillMetadata {
        name: "photoshop-export".to_string(),
        dcc: "photoshop".to_string(),
        description: "Photoshop export".to_string(),
        tools: vec![ToolDeclaration {
            name: "export_png".to_string(),
            description: "Export PNG".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });
    catalog.set_skill_load_transform(move |metadata| {
        if metadata.name == "photoshop-export" {
            let _ = load_entered_tx.send(());
            let _ = load_release_rx.lock().unwrap().recv();
        }
        Ok(metadata)
    });

    let service = SkillRestService::from_catalog_and_dispatcher(catalog, dispatcher)
        .with_resources(Arc::new(BlockingResourceProvider {
            entered: res_entered_tx,
            release: Mutex::new(res_release_rx),
        }));

    let server = Arc::new(TestServer::new(build_skill_rest_router(
        SkillRestConfig::new(service),
    )));

    // 1. Block POST /v1/call inside DispatcherInvoker::invoke_inner.
    let s1 = Arc::clone(&server);
    let call_task = tokio::spawn(async move {
        s1.post("/v1/call")
            .json(&json!({"tool_slug": "maya.maya-anim.maya_anim__bake_keys", "params": {}}))
            .await
    });
    tokio::task::spawn_blocking(move || call_entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("POST /v1/call did not enter handler");

    // 2. Block POST /v1/load_skill inside SkillCatalog::load_skill transform.
    let s2 = Arc::clone(&server);
    let load_task = tokio::spawn(async move {
        s2.post("/v1/load_skill")
            .json(&json!({"skill_name": "photoshop-export"}))
            .await
    });
    tokio::task::spawn_blocking(move || load_entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("POST /v1/load_skill did not enter transform");

    // 3. Block GET /v1/resources inside ResourceProvider::list.
    let s3 = Arc::clone(&server);
    let res_task = tokio::spawn(async move { s3.get("/v1/resources").await });
    tokio::task::spawn_blocking(move || res_entered_rx.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .expect("GET /v1/resources did not enter provider");

    // GET /v1/healthz must remain immediately responsive on the current_thread runtime!
    let health = tokio::time::timeout(Duration::from_millis(100), server.get("/v1/healthz"))
        .await
        .expect("GET /v1/healthz stalled on current_thread runtime");
    health.assert_status_ok();

    call_release_tx.send(()).unwrap();
    load_release_tx.send(()).unwrap();
    res_release_tx.send(()).unwrap();

    tokio::time::timeout(Duration::from_secs(2), call_task)
        .await
        .unwrap()
        .unwrap()
        .assert_status_ok();
    tokio::time::timeout(Duration::from_secs(2), load_task)
        .await
        .unwrap()
        .unwrap()
        .assert_status_ok();
    tokio::time::timeout(Duration::from_secs(2), res_task)
        .await
        .unwrap()
        .unwrap()
        .assert_status_ok();
}
