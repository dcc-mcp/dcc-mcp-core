//! Gateway routing for hosts that still register in a legacy registry.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::ServiceEntry;
use serde_json::json;

use super::helpers::*;
use crate::gateway::state::RegistrySnapshotCache;

#[tokio::test]
async fn gateway_mcp_searches_loads_and_calls_a_host_in_the_legacy_registry() {
    let (backend_port, stop_backend, backend_mcp_calls) = spawn_canonical_workflow_backend().await;
    let primary_dir = tempfile::tempdir().unwrap();
    let legacy_dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(primary_dir.path()).unwrap());
    // A Nuke host on Core < 0.20.54 registers only in the legacy temp registry.
    let legacy_host = FileRegistry::new(legacy_dir.path()).unwrap();
    let mut entry = ServiceEntry::new("nuke", "127.0.0.1", backend_port);
    entry.instance_id = uuid::Uuid::parse_str("bbbbbbbb-0000-0000-0000-000000000131").unwrap();
    legacy_host.register(entry).unwrap();

    let mut gs = make_gateway_state(registry).await;
    gs.registry_cache = Arc::new(
        RegistrySnapshotCache::default()
            .with_legacy_registry_dirs(vec![legacy_dir.path().to_path_buf()]),
    );
    let live = gs.live_instances_async().await;
    assert_eq!(live.len(), 1, "the legacy host is a live instance");
    assert_eq!(
        gs.instance_json(&live[0])["source_meta"]["registry"],
        "legacy"
    );

    let router = crate::gateway::build_gateway_router(gs);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_port = listener.local_addr().unwrap().port();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{gateway_port}/mcp");
    let search = post_mcp_json(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "search",
                "arguments": {"query": "sphere", "dcc_type": "nuke", "limit": 5}
            }
        }),
    )
    .await;
    assert_eq!(search["result"]["isError"], false, "{search}");
    let search_payload = mcp_call_text_json(&search);
    assert_eq!(
        search_payload["hits"][0]["next_step"]["action"],
        "load_skill"
    );

    let load = post_mcp_json(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "load_skill",
                "arguments": search_payload["hits"][0]["next_step"]["arguments"].clone()
            }
        }),
    )
    .await;
    assert_eq!(load["result"]["isError"], false, "{load}");
    assert_eq!(
        backend_mcp_calls.load(Ordering::SeqCst),
        1,
        "load_skill must reach the legacy-registered backend"
    );
    let load_payload = mcp_call_text_json(&load);

    let mut call_arguments = load_payload["next_step"]["arguments"].clone();
    call_arguments["arguments"] = json!({"radius": 2.0});
    let call = post_mcp_json(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "call", "arguments": call_arguments}
        }),
    )
    .await;
    assert_eq!(call["result"]["isError"], false, "{call}");
    let call_payload = mcp_call_text_json(&call);
    assert_eq!(call_payload["isError"], false);
    assert!(
        call_payload["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("radius")),
        "the legacy-registered backend must answer the call: {call_payload}"
    );

    let _ = shutdown_tx.send(());
    server.await.unwrap();
    let _ = stop_backend.send(());
}
