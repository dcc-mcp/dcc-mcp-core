//! Regression and concurrency tests for HTTP request body size limits on `translate`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::*;

async fn spawn_translate_router(
    limit: Option<usize>,
    expose_sse: bool,
) -> (SocketAddr, JoinHandle<()>, JoinHandle<()>) {
    let (tx, mut rx) = mpsc::channel::<BridgeRequest>(128);
    let responder = tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            if let Some(resp_tx) = req.response_tx {
                let id = match req.message {
                    JsonRpcMessage::Request(r) => r.id,
                    _ => None,
                };
                let _ = resp_tx.send(JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id,
                    result: Some(json!({"ok": true})),
                    error: None,
                });
            }
        }
    });

    let bridge = StdioBridge {
        inner: Arc::new(StdioBridgeInner {
            tx,
            response_timeout: Some(Duration::from_secs(5)),
            next_owner: AtomicU64::new(0),
            pending: Arc::new(Mutex::new(HashMap::new())),
        }),
    };
    let state = BridgeState { bridge, expose_sse };
    let app = match limit {
        Some(bytes) => build_router_with_body_limit(state, bytes),
        None => build_router(state),
    };

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind translate test listener");
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, server, responder)
}

fn padded_rpc_request(id: usize, dcc: &str, target_bytes: usize) -> String {
    let mut body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": format!("{dcc}__ping"),
            "arguments": {"padding": ""}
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
async fn boundary_1024_enforces_limit_on_mcp_and_sse_with_cors_headers() {
    let limit = 1024;
    let (addr, server, responder) = spawn_translate_router(Some(limit), true).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    for path in ["/mcp", "/sse"] {
        let url = format!("http://{addr}{path}");
        let ok_resp = client
            .post(&url)
            .header("content-type", "application/json")
            .header("origin", "http://localhost:3000")
            .body(padded_rpc_request(1, "maya", limit))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);
        let body: Value = ok_resp.json().await.unwrap();
        assert_eq!(body["result"]["ok"], true);

        let err_resp = client
            .post(&url)
            .header("content-type", "application/json")
            .header("origin", "http://localhost:3000")
            .body(padded_rpc_request(2, "maya", limit + 1))
            .send()
            .await
            .unwrap();
        assert_eq!(
            err_resp.status(),
            reqwest::StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 on {path}"
        );
        assert_eq!(
            err_resp
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("*"),
            "413 response on {path} must keep CORS headers"
        );
    }

    server.abort();
    responder.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_4mib_accepts_over_2mib_and_rejects_4mib_plus_1() {
    assert_eq!(DEFAULT_MAX_REQUEST_BODY_BYTES, 4 * 1024 * 1024);
    let (addr, server, responder) = spawn_translate_router(None, false).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = format!("http://{addr}/mcp");

    let two_point_five_mib = 2 * 1024 * 1024 + 512 * 1024;
    let ok_resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body(padded_rpc_request(10, "blender", two_point_five_mib))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    let payload = padded_rpc_request(11, "blender", DEFAULT_MAX_REQUEST_BODY_BYTES + 1);
    let stream = TcpStream::connect(addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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

    server.abort();
    responder.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chunked_streaming_body_over_limit_returns_413() {
    let limit = 1024;
    let (addr, server, responder) = spawn_translate_router(Some(limit), false).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = format!("http://{addr}/mcp");

    for bytes in [limit, limit + 1] {
        let payload = padded_rpc_request(bytes, "photoshop", bytes);
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = payload
            .into_bytes()
            .chunks(128)
            .map(|c| Ok(c.to_vec()))
            .collect();
        let resp = client
            .post(&url)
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

    server.abort();
    responder.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_multi_dcc_stress_test() {
    let limit = 2048;
    let (addr, server, responder) = spawn_translate_router(Some(limit), false).await;
    let client = Arc::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap(),
    );
    let url = format!("http://{addr}/mcp");
    let dccs = ["maya", "blender", "photoshop"];

    let mut tasks = Vec::new();
    for i in 0..36usize {
        let client = Arc::clone(&client);
        let url = url.clone();
        let dcc = dccs[i % dccs.len()];
        let oversized = i % 2 == 1;
        tasks.push(tokio::spawn(async move {
            let size = if oversized { limit + 64 } else { 512 };
            let resp = client
                .post(&url)
                .header("content-type", "application/json")
                .body(padded_rpc_request(i + 1, dcc, size))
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

    server.abort();
    responder.abort();
}
