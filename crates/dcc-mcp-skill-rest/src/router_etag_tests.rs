use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use serde_json::{Value, json};

use dcc_mcp_actions::dispatcher::ToolDispatcher;
use dcc_mcp_actions::registry::{ToolMeta, ToolRegistry};
use dcc_mcp_models::SkillMetadata;
use dcc_mcp_skills::SkillCatalog;

use crate::service::SkillRestService;
use crate::testing::SkillRestTestHarness;

fn build_multi_dcc_service() -> (SkillRestService, Arc<ToolRegistry>) {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_action(ToolMeta {
        name: "create_sphere".into(),
        dcc: "maya".into(),
        description: "Create a Maya sphere".into(),
        tags: vec!["geometry".into()],
        skill_name: Some("maya-modeling".into()),
        enabled: true,
        ..Default::default()
    });
    registry.register_action(ToolMeta {
        name: "apply_lut".into(),
        dcc: "photoshop".into(),
        description: "Apply Photoshop LUT".into(),
        tags: vec!["color".into()],
        skill_name: Some("ps-color".into()),
        enabled: true,
        ..Default::default()
    });
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = Arc::new(SkillCatalog::new_with_dispatcher(
        registry.clone(),
        dispatcher.clone(),
    ));
    catalog.add_skill(SkillMetadata {
        name: "maya-modeling".into(),
        dcc: "maya".into(),
        description: "Maya modeling".into(),
        ..Default::default()
    });
    catalog.add_skill(SkillMetadata {
        name: "ps-color".into(),
        dcc: "photoshop".into(),
        description: "Photoshop color".into(),
        ..Default::default()
    });
    let _ = catalog.load_skill("maya-modeling");
    let _ = catalog.load_skill("ps-color");

    let service = SkillRestService::from_catalog_and_dispatcher(catalog, dispatcher);
    (service, registry)
}

#[tokio::test]
async fn search_returns_deterministic_etag_and_304_on_if_none_match() {
    let (service, registry) = build_multi_dcc_service();
    let server = SkillRestTestHarness::new(service).server;

    let r1 = server.post("/v1/search").json(&json!({"query": ""})).await;
    r1.assert_status_ok();
    let etag1 = r1
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag header missing")
        .to_string();
    let body1: Value = r1.json();
    assert_eq!(body1["total"], 2);

    // Repeating with a different request does not change ETag.
    let r2 = server.post("/v1/search").json(&json!({"query": ""})).await;
    r2.assert_status_ok();
    let etag2 = r2
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert_eq!(etag1, etag2);

    // Exact If-None-Match -> 304 Not Modified with empty body.
    let r304 = server
        .post("/v1/search")
        .add_header(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&etag1).unwrap(),
        )
        .json(&json!({"query": ""}))
        .await;
    assert_eq!(r304.status_code(), StatusCode::NOT_MODIFIED);
    assert!(r304.as_bytes().is_empty());
    assert_eq!(
        r304.headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok()),
        Some(etag1.as_str())
    );

    // Weak ETag + comma-separated list also triggers 304.
    let weak_list = format!("\"stale-tag\", W/{etag1}");
    let r304_weak = server
        .post("/v1/search")
        .add_header(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&weak_list).unwrap(),
        )
        .json(&json!({"query": ""}))
        .await;
    assert_eq!(r304_weak.status_code(), StatusCode::NOT_MODIFIED);

    // Mismatched If-None-Match -> 200 OK.
    let r_miss = server
        .post("/v1/search")
        .add_header(header::IF_NONE_MATCH, HeaderValue::from_static("\"other\""))
        .json(&json!({"query": ""}))
        .await;
    assert_eq!(r_miss.status_code(), StatusCode::OK);

    // Mutating the catalog changes the ETag so stale ETag returns 200 OK.
    registry.register_action(ToolMeta {
        name: "bevel_mesh".into(),
        dcc: "maya".into(),
        description: "Bevel polygon edges".into(),
        skill_name: Some("maya-modeling".into()),
        enabled: true,
        ..Default::default()
    });
    let r_changed = server
        .post("/v1/search")
        .add_header(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&etag1).unwrap(),
        )
        .json(&json!({"query": ""}))
        .await;
    assert_eq!(r_changed.status_code(), StatusCode::OK);
    let etag_after = r_changed
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert_ne!(etag1, etag_after);
}
