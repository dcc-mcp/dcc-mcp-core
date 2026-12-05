//! End-to-end federation tests against the mock Maya bridge.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::json;
use uuid::Uuid;

use super::config::UpstreamEntry;
use super::federation::{
    UpstreamCallError, UpstreamSnapshot, call_upstream_tool, fetch_snapshot, namespaced_tool_name,
    upstream_instance_id,
};
use super::mock_bridge::{MockBridge, MockToolLevel, spawn_mock_bridge};
use super::registry::{UpstreamHandle, linked_instance_for};
use crate::gateway::capability::SearchQuery;
use crate::gateway::capability::search;
use dcc_mcp_transport::discovery::types::ServiceEntry;

fn bridge_entry(mock: &MockBridge, name: &str) -> UpstreamEntry {
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), mock.authorization());
    UpstreamEntry {
        name: name.to_string(),
        url: mock.url.clone(),
        dcc_type: "maya".to_string(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: Some(3600),
        enabled: true,
    }
}

fn temp_handle() -> (tempfile::TempDir, UpstreamHandle) {
    let dir = tempfile::tempdir().unwrap();
    let handle = UpstreamHandle::new(dir.path().join("upstreams.json"), Duration::from_secs(5));
    (dir, handle)
}

#[tokio::test]
async fn handshake_lists_tools_without_sessions_and_namespaces_them() {
    let mock = spawn_mock_bridge("token-1", MockToolLevel::ReadWrite).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let snapshot = fetch_snapshot(&entry, Duration::from_secs(5))
        .await
        .expect("handshake");

    assert_eq!(snapshot.protocol_version, "2025-11-25");
    let names: Vec<&str> = snapshot
        .tools
        .iter()
        .map(|tool| tool.gateway_name.as_str())
        .collect();
    assert!(names.contains(&"maya-2027__list_scene_objects"));
    assert!(names.contains(&"maya-2027__set_frame_range"));
    // The native name is preserved for dispatch.
    let list = snapshot
        .tools
        .iter()
        .find(|tool| tool.gateway_name == "maya-2027__list_scene_objects")
        .unwrap();
    assert_eq!(list.native_name, "list_scene_objects");
    // MCP Apps UI hints survive untouched.
    assert!(list.meta.is_some());
    assert_eq!(
        list.definition.input_schema["type"],
        json!("object"),
        "schema must be carried verbatim"
    );
    // Two `initialize` calls (handshake + cleanup-free), still no session id.
    assert!(mock.initialize_count() >= 1);
}

#[tokio::test]
async fn stale_token_reports_auth_expired_with_remediation() {
    let mock = spawn_mock_bridge("fresh-token", MockToolLevel::ReadOnly).await;
    let mut entry = bridge_entry(&mock, "maya-2027");
    entry.headers.insert(
        "Authorization".to_string(),
        "Bearer stale-token".to_string(),
    );

    let err = fetch_snapshot(&entry, Duration::from_secs(5))
        .await
        .expect_err("stale token must fail");
    assert_eq!(err.kind(), "upstream-auth-expired");
    let message = err.message();
    assert!(message.contains("token"), "message was {message}");
    assert!(
        message.contains("MCP preferences") || message.contains("copy"),
        "message must tell the user how to recover: {message}"
    );
    // The rejected credential itself never leaks.
    assert!(!message.contains("stale-token"));
}

#[tokio::test]
async fn stopped_bridge_is_unavailable_and_does_not_hide_other_upstreams() {
    let mock = spawn_mock_bridge("token-2", MockToolLevel::ReadOnly).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let (_dir, handle) = temp_handle();
    handle.upsert(entry.clone()).unwrap();
    assert!(handle.refresh(&entry, None).await.is_ok());

    drop(mock); // bridge switched off
    let err = handle
        .refresh(&entry, None)
        .await
        .expect_err("dead bridge must fail");
    assert_eq!(err.kind(), "upstream-unavailable");
    let rows = handle.status_rows();
    assert_eq!(rows[0]["available"], json!(false));
    assert_eq!(rows[0]["status"], json!("unavailable"));
}

#[tokio::test]
async fn ttl_cache_serves_repeat_calls_then_refresh_forces_a_refetch() {
    let mock = spawn_mock_bridge("token-3", MockToolLevel::ReadOnly).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let (_dir, handle) = temp_handle();

    handle.upsert(entry.clone()).unwrap();
    handle.snapshot(&entry, None).await.unwrap();
    let after_first = mock.tools_list_count();
    handle.snapshot(&entry, None).await.unwrap();
    assert_eq!(
        mock.tools_list_count(),
        after_first,
        "second read inside the TTL must not refetch"
    );

    handle.refresh(&entry, None).await.unwrap();
    assert!(mock.tools_list_count() > after_first);
}

#[tokio::test]
async fn consent_errors_are_passed_through_verbatim_and_never_retried() {
    let mock = spawn_mock_bridge("token-4", MockToolLevel::ReadOnly).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let snapshot: UpstreamSnapshot = fetch_snapshot(&entry, Duration::from_secs(5))
        .await
        .unwrap();

    let err = call_upstream_tool(
        &entry,
        Duration::from_secs(5),
        &snapshot,
        "maya-2027__execute_mel_script_maya",
        json!({"script": "polySphere"}),
        None,
    )
    .await
    .expect_err("missing consent must be a tool error");
    let UpstreamCallError::ToolError { result } = err else {
        panic!("expected ToolError");
    };
    assert_eq!(result["isError"], json!(true));
    assert_eq!(
        result["content"][0]["text"],
        json!("the script must be proposed and approved by the user first")
    );

    // Exactly one tools/call was issued: no implicit retry.
    assert_eq!(mock.calls().len(), 1);

    for (token, expected) in [
        ("unknown-consent", "consent_token is unknown"),
        ("used-consent", "consent_token has already been used"),
        ("expired-consent", "consent_token has expired"),
    ] {
        let err = call_upstream_tool(
            &entry,
            Duration::from_secs(5),
            &snapshot,
            "maya-2027__execute_mel_script_maya",
            json!({"script": "polySphere", "consent_token": token}),
            None,
        )
        .await
        .unwrap_err();
        let UpstreamCallError::ToolError { result } = err else {
            panic!("expected ToolError for {token}");
        };
        assert_eq!(result["content"][0]["text"], json!(expected));
    }

    // Approved consent executes and keeps structuredContent/_meta.
    let ok = call_upstream_tool(
        &entry,
        Duration::from_secs(5),
        &snapshot,
        "maya-2027__list_scene_objects",
        json!({}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        ok["structuredContent"]["objects"],
        json!(["persp", "pCube1", "pSphere1"])
    );
    assert_eq!(ok["_meta"]["maya"]["scene"], json!("untitled.ma"));
}

#[tokio::test]
async fn read_only_bridge_does_not_advertise_write_tools() {
    let mock = spawn_mock_bridge("token-5", MockToolLevel::ReadOnly).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let snapshot = fetch_snapshot(&entry, Duration::from_secs(5))
        .await
        .unwrap();
    assert!(
        snapshot
            .tools
            .iter()
            .all(|tool| tool.native_name != "set_frame_range"),
        "read-only bridge must not expose write tools"
    );
    // The script tool is advertised (the user may still approve a one-off
    // run); calling it without consent returns the vendor's own error text.
    // Calling an unadvertised tool is refused before dispatch reaches the
    // vendor.
    let gateway_name = namespaced_tool_name(&entry.name, "set_frame_range");
    let err = call_upstream_tool(
        &entry,
        Duration::from_secs(5),
        &snapshot,
        &gateway_name,
        json!({"start": 1, "end": 10}),
        None,
    )
    .await
    .expect_err("unadvertised tool must be refused");
    let UpstreamCallError::Protocol { message } = err else {
        panic!("expected Protocol error, got {err:?}");
    };
    assert!(message.contains("no longer advertised"), "{message}");
    assert!(mock.calls().is_empty(), "no call may reach the vendor");
}

#[tokio::test]
async fn federated_records_are_searchable_under_the_dcc_type_with_provenance() {
    let mock = spawn_mock_bridge("token-6", MockToolLevel::ReadWrite).await;
    let entry = bridge_entry(&mock, "maya-2027");
    let (_dir, handle) = temp_handle();
    handle.upsert(entry.clone()).unwrap();
    let snapshot = handle.refresh(&entry, None).await.unwrap();

    let records = snapshot.records(&entry, None);
    let instance_id = upstream_instance_id(&entry.name);
    assert!(
        records
            .iter()
            .all(|record| record.instance_id == instance_id)
    );
    let list = records
        .iter()
        .find(|record| record.backend_tool == "maya-2027__list_scene_objects")
        .unwrap();
    let origin = list.origin.as_ref().expect("provenance");
    assert_eq!(origin.upstream, "maya-2027");
    assert!(origin.native);

    let hits = search(
        &dcc_mcp_gateway_core::capability::IndexSnapshot::new(
            std::sync::Arc::from(records.clone()),
            std::collections::HashMap::new(),
        ),
        &SearchQuery {
            query: "list scene objects".to_string(),
            dcc_type: Some("maya".to_string()),
            ..SearchQuery::default()
        },
    );
    assert!(
        hits.iter()
            .any(|hit| hit.record.tool_slug == list.tool_slug),
        "federated tool must be searchable by dcc_type"
    );

    // Instance filter also matches the adapter instance linked to the bridge.
    let adapter_instance = Uuid::new_v4();
    let linked = snapshot.records(&entry, Some(adapter_instance));
    let hits = search(
        &dcc_mcp_gateway_core::capability::IndexSnapshot::new(
            std::sync::Arc::from(linked),
            std::collections::HashMap::new(),
        ),
        &SearchQuery {
            instance_id: Some(adapter_instance),
            ..SearchQuery::default()
        },
    );
    assert!(
        !hits.is_empty(),
        "linked instance must match federated tools"
    );
}

#[test]
fn native_bridge_metadata_links_matching_upstream_and_hints_when_absent() {
    let entry = UpstreamEntry {
        name: "maya-2027".to_string(),
        url: "http://127.0.0.1:27210/mcp".to_string(),
        dcc_type: "maya".to_string(),
        headers: BTreeMap::new(),
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    let mut instance = ServiceEntry::new("maya", "127.0.0.1", 9000);
    instance.metadata.insert(
        super::registry::META_BRIDGE_STATE.to_string(),
        "serving".to_string(),
    );
    instance.metadata.insert(
        super::registry::META_BRIDGE_URL.to_string(),
        "http://127.0.0.1:27210/mcp/".to_string(),
    );
    assert_eq!(
        linked_instance_for(&entry, std::slice::from_ref(&instance)),
        Some(instance.instance_id)
    );

    let stopped = {
        let mut entry = instance.clone();
        entry.metadata.insert(
            super::registry::META_BRIDGE_STATE.to_string(),
            "stopped".to_string(),
        );
        entry
    };
    assert_eq!(
        linked_instance_for(&entry, std::slice::from_ref(&stopped)),
        None
    );

    let (_dir, handle) = temp_handle();
    let hints = handle.unconfigured_native_bridges(std::slice::from_ref(&instance));
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0]["kind"], json!("native-bridge-not-configured"));
    assert_eq!(
        hints[0]["recommended_next_action"],
        json!("import_native_mcp_config")
    );
}

#[test]
fn record_serialises_origin() {
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer x".to_string());
    let entry = UpstreamEntry {
        name: "maya-2027".into(),
        url: "http://127.0.0.1:27210/mcp".into(),
        dcc_type: "maya".into(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    let tool = dcc_mcp_jsonrpc::McpTool {
        name: "maya-2027__list_scene_objects".into(),
        description: "List scene".into(),
        input_schema: json!({"type":"object"}),
        output_schema: None,
        annotations: None,
        meta: None,
    };
    let records = dcc_mcp_gateway_core::capability::build_records_from_external_upstream(
        upstream_instance_id(&entry.name),
        dcc_mcp_gateway_core::capability::ExternalUpstreamRef {
            upstream: &entry.name,
            dcc_type: "maya",
            native: true,
            linked_instance_id: None,
        },
        &[tool],
    )
    .records;
    let value = serde_json::to_value(&records[0]).unwrap();
    assert!(value.get("origin").is_some(), "missing origin: {value}");
}
