use std::sync::Arc;

use axum::{
    body::{Body, Bytes},
    http::{Request, StatusCode},
};
use dcc_mcp_gateway_core::capability::tool_slug;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use tower::ServiceExt;

use super::*;
use crate::gateway::capability::{CapabilityIndex, InstanceFingerprint};
use crate::gateway::capability_service::call_service;
use crate::gateway::handlers::test_gateway_state;

#[tokio::test]
async fn publication_policy_applies_to_tools_preview_and_resources_without_live_backends() {
    let dir = tempfile::tempdir().unwrap();
    let mut gs = test_gateway_state("1.0.0");
    gs.registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    gs.capability_index = Arc::new(CapabilityIndex::with_gateway_capabilities());
    let inputs = json!({"title":"Review","html":"<h1>Approved</h1>","project_id":"shot-01"});
    let publish = tool_slug("gateway", &OWNER, PUBLISH);
    let read = tool_slug("gateway", &OWNER, READ);
    let result = call_service(&gs, &publish, inputs.clone(), None, None, None)
        .await
        .unwrap();
    let version = &result["structuredContent"];
    let uri = version["files"][PAGE_NAME]["uri"].as_str().unwrap();
    // Registry churn must not replace or evict the Gateway-owned capability slice.
    gs.capability_index
        .upsert_instance(OWNER, vec![], InstanceFingerprint(0));
    assert!(!gs.capability_index.remove_instance(OWNER));
    Arc::make_mut(&mut gs.policy).read_only = true;
    let denied = call_service(&gs, &publish, inputs, None, None, None)
        .await
        .unwrap_err();
    assert_eq!(denied.kind, "policy-denied");
    call_service(&gs, &read, json!({"id":version["id"]}), None, None, None)
        .await
        .unwrap();
    assert!(read_resource(&gs, uri).await.unwrap().is_ok());

    Arc::make_mut(&mut gs.policy).allowed_tool_slugs = vec![tool_slug("gateway", &OWNER, LIST)];
    let denied = read_resource(&gs, uri).await.unwrap().unwrap_err();
    assert_eq!(denied.kind, "policy-denied");
    let request = Request::builder()
        .uri(version["version_path"].as_str().unwrap())
        .body(Body::empty())
        .unwrap();
    let response = preview::routes()
        .with_state(gs)
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn publication_import_bounds_chunked_response_and_verifies_body_digest() {
    use crate::gateway::backend_client::ops::read_resource_with_limit;
    use dcc_mcp_transport::discovery::types::ServiceEntry;
    let actual = axum::Router::new().route("/v1/resources/{uri}", axum::routing::get(
        |axum::extract::Path(uri): axum::extract::Path<String>| async move {
            let wire = json!({"contents":[{"uri":uri,"mimeType":"text/plain","text":"different body"}]}).to_string();
            let chunks = wire.into_bytes().chunks(8).map(|s| Ok::<_, std::io::Error>(Bytes::copy_from_slice(s))).collect::<Vec<_>>();
            Body::from_stream(futures::stream::iter(chunks))
        }
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let backend = tokio::spawn(async move { axum::serve(listener, actual).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let mut gs = test_gateway_state("1.0.0");
    gs.registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let entry = ServiceEntry::new("blender", "127.0.0.1", port);
    let owner = entry.instance_id.to_string();
    gs.registry.register(entry).unwrap();
    let uri = format!("artefact://sha256/{}", hash_bytes_sha256(b"expected body"));
    let url = format!("http://127.0.0.1:{port}/mcp");
    let error = read_resource_with_limit(
        &gs.http_client,
        &gs.resilience,
        &url,
        &uri,
        gs.backend_timeout,
        Some(16),
    )
    .await
    .unwrap_err();
    assert!(error.contains("exceeds 16"), "{error}");
    let inputs = json!({"title":"QC", "instance_id":owner, "files":{"report.txt":uri}});
    let err = publish(&gs, parse(inputs.clone()).unwrap())
        .await
        .unwrap_err();
    assert!(err.message.contains("SHA-256"), "{err:?}");
    Arc::make_mut(&mut gs.policy).allowed_dcc_types = vec!["gateway".into()];
    let err = publish(&gs, parse(inputs).unwrap()).await.unwrap_err();
    assert_eq!(err.kind, "policy-denied");
    assert!(!dir.path().join("publications.sqlite3").exists());
    backend.abort();
}
