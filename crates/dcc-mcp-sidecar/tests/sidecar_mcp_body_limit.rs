//! Regression and concurrency tests for HTTP request body size limits on `dcc-mcp-sidecar`.

use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_host_rpc::{HostRpcClient, StubHostRpcClient};
use dcc_mcp_sidecar::sidecar_mcp::{
    DEFAULT_MAX_REQUEST_BODY_BYTES, SidecarMcpListenerHandle, SidecarMcpState, spawn_listener,
    spawn_listener_with_body_limit,
};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn connected_stub_state() -> SidecarMcpState {
    let mut client = StubHostRpcClient::new();
    client
        .connect("stub://localhost", Duration::from_millis(10))
        .await
        .expect("connect stub client");
    SidecarMcpState::new(Box::new(client), "body-limit-test-0.1.0")
}

async fn spawn_with_limit(limit: usize) -> SidecarMcpListenerHandle {
    let state = connected_stub_state().await;
    spawn_listener_with_body_limit(state, "127.0.0.1", 0, limit)
        .await
        .expect("spawn_listener_with_body_limit")
}

fn padded_ping(id: usize, target_bytes: usize) -> String {
    let mut body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "ping",
        "params": {"padding": ""}
    });
    let overhead = body.to_string().len();
    let pad = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    body["params"]["padding"] = json!("x".repeat(pad));
    let encoded = body.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

fn padded_tool_call(id: usize, tool_name: &str, dcc_label: &str, target_bytes: usize) -> String {
    let mut body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": {
                "dcc": dcc_label,
                "padding": ""
            }
        }
    });
    let overhead = body.to_string().len();
    let pad = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    body["params"]["arguments"]["padding"] = json!("x".repeat(pad));
    let encoded = body.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boundary_1024_enforces_limit_on_mcp_post() {
    let limit = 1024;
    let handle = spawn_with_limit(limit).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let ok_resp = client
        .post(&handle.mcp_url)
        .header("content-type", "application/json")
        .body(padded_ping(1, limit))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);
    let body: Value = ok_resp.json().await.unwrap();
    assert_eq!(body["id"], 1);

    let err_resp = client
        .post(&handle.mcp_url)
        .header("content-type", "application/json")
        .body(padded_ping(2, limit + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(err_resp.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_4mib_accepts_over_2mib_and_rejects_4mib_plus_1() {
    assert_eq!(DEFAULT_MAX_REQUEST_BODY_BYTES, 4 * 1024 * 1024);
    let state = connected_stub_state().await;
    let handle = spawn_listener(state, "127.0.0.1", 0)
        .await
        .expect("spawn_listener");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();

    let two_point_five_mib = 2 * 1024 * 1024 + 512 * 1024;
    let ok_resp = client
        .post(&handle.mcp_url)
        .header("content-type", "application/json")
        .body(padded_ping(10, two_point_five_mib))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    let payload = padded_ping(11, DEFAULT_MAX_REQUEST_BODY_BYTES + 1);
    let stream = TcpStream::connect(handle.bind_addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        handle.bind_addr,
        payload.len()
    );
    writer.write_all(header.as_bytes()).await.unwrap();
    let write_task = tokio::spawn(async move {
        let _ = writer.write_all(payload.as_bytes()).await;
    });
    let mut resp_buf = Vec::new();
    reader.read_to_end(&mut resp_buf).await.unwrap();
    write_task.abort();
    let status_line = String::from_utf8_lossy(&resp_buf);
    assert!(
        status_line.starts_with("HTTP/1.1 413 "),
        "expected HTTP/1.1 413, got: {}",
        status_line.lines().next().unwrap_or("")
    );

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chunked_streaming_body_over_limit_returns_413() {
    let limit = 1024;
    let handle = spawn_with_limit(limit).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    for bytes in [limit, limit + 1] {
        let payload = padded_ping(bytes, bytes);
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = payload
            .into_bytes()
            .chunks(128)
            .map(|c| Ok(c.to_vec()))
            .collect();
        let resp = client
            .post(&handle.mcp_url)
            .header("content-type", "application/json")
            .body(reqwest::Body::wrap_stream(stream::iter(chunks)))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            if bytes > limit {
                reqwest::StatusCode::PAYLOAD_TOO_LARGE
            } else {
                reqwest::StatusCode::OK
            },
            "chunked body of {bytes} bytes"
        );
    }

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_multi_dcc_stress_test() {
    let limit = 2048;
    let handle = spawn_with_limit(limit).await;
    let client = Arc::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap(),
    );
    let cases = [
        ("maya", "maya_scene__ping"),
        ("blender", "blender_mesh__ping"),
        ("photoshop", "photoshop_layer__ping"),
    ];

    let mut tasks = Vec::new();
    for i in 0..36usize {
        let client = Arc::clone(&client);
        let url = handle.mcp_url.clone();
        let (dcc, tool) = cases[i % cases.len()];
        let oversized = i % 2 == 1;
        tasks.push(tokio::spawn(async move {
            let size = if oversized { limit + 64 } else { 512 };
            let resp = client
                .post(&url)
                .header("content-type", "application/json")
                .body(padded_tool_call(i + 1, tool, dcc, size))
                .send()
                .await
                .unwrap();
            (oversized, resp.status())
        }));
    }

    for task in tasks {
        let (oversized, status) = task.await.unwrap();
        if oversized {
            assert_eq!(status, reqwest::StatusCode::PAYLOAD_TOO_LARGE);
        } else {
            assert_eq!(status, reqwest::StatusCode::OK);
        }
    }

    handle.shutdown().await;
}
