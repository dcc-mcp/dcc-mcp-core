//! Exercises the Tasks extension through the production HTTP mount.

#![cfg(feature = "mcp-2026-07-28")]

use std::{sync::Arc, time::Duration};

use dcc_mcp_actions::{
    ToolDispatcher, ToolRegistry, current_dispatch_job_context, registry::ToolMeta,
};
use dcc_mcp_http::{McpHttpConfig, McpHttpServer};
use dcc_mcp_models::ExecutionMode;
use serde_json::{Value, json};

const EXTENSION: &str = "io.modelcontextprotocol/tasks";

async fn send(
    client: &reqwest::Client,
    url: &str,
    method: &str,
    mut params: Value,
    tasks: bool,
) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": if tasks {
            json!({"extensions": {EXTENSION: {}}})
        } else {
            json!({})
        }
    });
    let mut request = client
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .header("Mcp-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", method);
    if let Some(name) = params
        .get("name")
        .or_else(|| params.get("taskId"))
        .and_then(Value::as_str)
    {
        request = request.header("Mcp-Name", name);
    }
    let response = request
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": method, "params": params,
        }))
        .send()
        .await
        .unwrap();
    let expected = if method.starts_with("tasks/") && !tasks {
        reqwest::StatusCode::BAD_REQUEST
    } else {
        reqwest::StatusCode::OK
    };
    let status = response.status();
    assert!(response.headers().get("Mcp-Session-Id").is_none());
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, expected, "{method}: {body}");
    body
}

#[cfg(feature = "job-persist-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_handle_resolves_after_http_server_restart() {
    let temp = tempfile::tempdir().unwrap();
    exercise_tasks(Some(temp.path().join("jobs.sqlite"))).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_negotiation_progress_completion_and_cancellation() {
    exercise_tasks(None).await;
}

async fn exercise_tasks(job_storage: Option<std::path::PathBuf>) {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    for (name, dcc) in [
        ("maya_export_mesh", "maya"),
        ("blender_bake_frames", "blender"),
    ] {
        registry.register_action(ToolMeta {
            name: name.into(),
            dcc: dcc.into(),
            description: name.into(),
            input_schema: json!({"type": "object"}),
            execution: ExecutionMode::Async,
            ..Default::default()
        });
    }
    dispatcher.register_handler("maya_export_mesh", |_| {
        let job_id = current_dispatch_job_context().unwrap().job_id().to_owned();
        Ok(json!({"success": false, "message": "mesh is empty", "core_job_id": job_id}))
    });
    dispatcher.register_handler("blender_bake_frames", |_| {
        let job = current_dispatch_job_context().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !job.is_cancelled() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(json!({"success": true, "cancel_observed": job.is_cancelled()}))
    });
    let mut config = McpHttpConfig::default();
    config.server.port = 0;
    config.gateway.gateway_port = 0;
    config.job.job_storage_path = job_storage.clone();
    config.features.lazy_actions = true;
    let server = McpHttpServer::new(registry, config.clone())
        .with_dispatcher(dispatcher)
        .start()
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", server.port);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    let discover = send(&client, &url, "server/discover", json!({}), false).await;
    assert_eq!(
        discover["result"]["capabilities"]["extensions"][EXTENSION],
        json!({})
    );
    let legacy_async = send(
        &client,
        &url,
        "tools/call",
        json!({"name": "maya_export_mesh"}),
        false,
    )
    .await;
    assert_eq!(legacy_async["result"]["resultType"], "complete");
    assert!(legacy_async["result"].get("taskId").is_none());

    let seed = send(
        &client,
        &url,
        "tools/call",
        json!({"name": "call_action", "arguments": {"id": "maya_export_mesh", "args": {}}}),
        true,
    )
    .await;
    assert_eq!(seed["result"]["resultType"], "task", "{seed}");
    let task_id = seed["result"]["taskId"].as_str().unwrap();
    let params = json!({"taskId": task_id});
    let unnegotiated = send(&client, &url, "tasks/get", params.clone(), false).await;
    assert_eq!(unnegotiated["error"]["code"], -32021);
    assert_eq!(
        unnegotiated["error"]["data"]["requiredCapabilities"]["extensions"][EXTENSION],
        json!({})
    );
    let completed = poll_terminal(&client, &url, task_id).await;
    assert_eq!(completed["status"], "completed");
    assert_eq!(completed["result"]["isError"], true);
    assert_eq!(completed["result"]["resultType"], "complete");
    let core_job_id = completed["result"]["structuredContent"]["core_job_id"]
        .as_str()
        .unwrap();
    assert_ne!(task_id, core_job_id);
    let invalid = send(
        &client,
        &url,
        "tasks/get",
        json!({"taskId": core_job_id}),
        true,
    )
    .await;
    assert_eq!(invalid["error"]["code"], -32602);

    let ack = send(
        &client,
        &url,
        "tasks/update",
        json!({"taskId": task_id, "inputResponses": {}}),
        true,
    )
    .await;
    assert_eq!(ack["result"]["resultType"], "complete");

    let seed = send(
        &client,
        &url,
        "tools/call",
        json!({"name": "blender_bake_frames"}),
        true,
    )
    .await;
    let cancel_id = seed["result"]["taskId"].as_str().unwrap();
    let working = send(
        &client,
        &url,
        "tasks/get",
        json!({"taskId": cancel_id}),
        true,
    )
    .await;
    assert_eq!(working["result"]["status"], "working");
    let ack = send(
        &client,
        &url,
        "tasks/cancel",
        json!({"taskId": cancel_id}),
        true,
    )
    .await;
    assert_eq!(ack["result"]["resultType"], "complete");
    let cancelled = poll_terminal(&client, &url, cancel_id).await;
    assert_eq!(cancelled["status"], "cancelled");
    assert!(cancelled.get("result").is_none());

    server.shutdown().await;
    if job_storage.is_some() {
        let restarted = McpHttpServer::new(Arc::new(ToolRegistry::new()), config)
            .start()
            .await
            .unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", restarted.port);
        let recovered = send(&client, &url, "tasks/get", params, true).await;
        assert_eq!(recovered["result"], completed);
        restarted.shutdown().await;
    }
}

async fn poll_terminal(client: &reqwest::Client, url: &str, task_id: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response = send(client, url, "tasks/get", json!({"taskId": task_id}), true).await;
            assert_eq!(response["result"]["resultType"], "complete", "{response}");
            if response["result"]["status"] != "working" {
                return response["result"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}
