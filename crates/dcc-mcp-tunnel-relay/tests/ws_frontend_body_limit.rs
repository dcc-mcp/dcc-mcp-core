//! Regression and concurrency tests for HTTP request body size limits on `dcc-mcp-tunnel-relay`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dcc_mcp_tunnel_agent::{AgentConfig, run_once};
use dcc_mcp_tunnel_protocol::{TunnelClaims, auth};
use dcc_mcp_tunnel_relay::{
    OptionalBinds, RelayConfig, RelayServer, TunnelRegistry, admin, ws_frontend,
};
use futures_util::stream;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const SECRET: &[u8] = b"ws-frontend-body-limit-secret-exceeds-32b";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn spawn_http_backend() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end;
                loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) => return,
                        Ok(n) => n,
                        Err(_) => return,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }
                let header_str = String::from_utf8_lossy(&buf[..header_end]);
                let content_len = header_str
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(_) => return,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                }
                let resp_body = r#"{"ok":true,"source":"local-dcc"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    addr
}

async fn setup_relay_with_tunnel(dcc: &str) -> (RelayServer, String, JoinHandle<()>) {
    let backend = spawn_http_backend().await;
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start_with(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
        OptionalBinds {
            ws_frontend: None,
            admin: None,
        },
    )
    .await
    .unwrap();

    let claims = TunnelClaims {
        sub: format!("test-{dcc}"),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "body-limit-test".into(),
        allowed_dcc: vec![dcc.into()],
    };
    let token = auth::issue(&claims, SECRET).unwrap();
    let agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        token,
        dcc,
        backend.to_string(),
    );
    let agent_task = tokio::spawn(async move {
        let _ = run_once(agent_cfg).await;
    });

    let tunnel_id = timeout(Duration::from_secs(3), async {
        loop {
            if let Some(entry) = relay.registry.iter().next() {
                return entry.key().clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("tunnel registration timed out");

    (relay, tunnel_id, agent_task)
}

async fn spawn_ws_frontend(
    registry: Arc<TunnelRegistry>,
    max_body_bytes: Option<usize>,
) -> (SocketAddr, JoinHandle<()>) {
    let app = match max_body_bytes {
        Some(limit) => ws_frontend::router_with_body_limit(registry, limit),
        None => ws_frontend::router(registry),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let join = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, join)
}

fn padded_json(dcc: &str, target_bytes: usize) -> String {
    let mut val = json!({
        "dcc": dcc,
        "padding": ""
    });
    let overhead = val.to_string().len();
    let pad = target_bytes
        .checked_sub(overhead)
        .expect("target_bytes smaller than JSON overhead");
    val["padding"] = json!("x".repeat(pad));
    let encoded = val.to_string();
    assert_eq!(encoded.len(), target_bytes);
    encoded
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_boundary_1024_ws_upgrade_and_admin_router() {
    let limit = 1024;
    let (relay, tunnel_id, agent_task) = setup_relay_with_tunnel("maya").await;
    let (ws_addr, ws_join) = spawn_ws_frontend(Arc::clone(&relay.registry), Some(limit)).await;

    // Also spawn admin::router_with_body_limit to confirm it enforces RequestBodyLimitLayer.
    let admin_app = admin::router_with_body_limit(Arc::clone(&relay.registry), limit);
    let admin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_addr = admin_listener.local_addr().unwrap();
    let admin_join = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let proxy_url = format!("http://{ws_addr}/tunnel/{tunnel_id}/v1/call");

    // 1) Boundary on proxy_http: <= limit -> 200 OK, limit + 1 -> 413 Payload Too Large.
    let ok_resp = client
        .post(&proxy_url)
        .header("content-type", "application/json")
        .body(padded_json("maya", limit))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    let err_resp = client
        .post(&proxy_url)
        .header("content-type", "application/json")
        .body(padded_json("maya", limit + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(err_resp.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);

    // 2) WebSocket GET /tunnel/{id} upgrade still succeeds with RequestBodyLimitLayer active.
    let ws_url = format!("ws://{ws_addr}/tunnel/{tunnel_id}");
    let (mut ws_stream, ws_resp) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("WS upgrade must succeed");
    assert_eq!(ws_resp.status(), reqwest::StatusCode::SWITCHING_PROTOCOLS);
    let _ = ws_stream.close(None).await;

    // 3) Admin router GET works, oversized request body returns 413.
    let health = client
        .get(format!("http://{admin_addr}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), reqwest::StatusCode::OK);

    let admin_oversized = client
        .post(format!("http://{admin_addr}/tunnels"))
        .body("x".repeat(limit + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(
        admin_oversized.status(),
        reqwest::StatusCode::PAYLOAD_TOO_LARGE
    );

    admin_join.abort();
    ws_join.abort();
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_default_4mib_accepts_over_2mib_and_rejects_4mib_plus_1() {
    assert_eq!(ws_frontend::DEFAULT_MAX_REQUEST_BODY_BYTES, 4 * 1024 * 1024);
    let (relay, tunnel_id, agent_task) = setup_relay_with_tunnel("blender").await;
    let (ws_addr, ws_join) = spawn_ws_frontend(Arc::clone(&relay.registry), None).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let proxy_url = format!("http://{ws_addr}/tunnel/{tunnel_id}/v1/call");

    let two_point_five_mib = 2 * 1024 * 1024 + 512 * 1024;
    let ok_resp = client
        .post(&proxy_url)
        .header("content-type", "application/json")
        .body(padded_json("blender", two_point_five_mib))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    let payload = padded_json("blender", ws_frontend::DEFAULT_MAX_REQUEST_BODY_BYTES + 1);
    let stream = tokio::net::TcpStream::connect(ws_addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /tunnel/{tunnel_id}/v1/call HTTP/1.1\r\nHost: {ws_addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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

    ws_join.abort();
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_chunked_streaming_over_limit_returns_413() {
    let limit = 1024;
    let (relay, tunnel_id, agent_task) = setup_relay_with_tunnel("photoshop").await;
    let (ws_addr, ws_join) = spawn_ws_frontend(Arc::clone(&relay.registry), Some(limit)).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let proxy_url = format!("http://{ws_addr}/tunnel/{tunnel_id}/v1/call");

    for bytes in [limit, limit + 1] {
        let payload = padded_json("photoshop", bytes);
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = payload
            .into_bytes()
            .chunks(128)
            .map(|c| Ok(c.to_vec()))
            .collect();
        let resp = client
            .post(&proxy_url)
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

    ws_join.abort();
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_concurrent_multi_dcc_stress_test() {
    let limit = 2048;
    let (relay, tunnel_id, agent_task) = setup_relay_with_tunnel("maya").await;
    let (ws_addr, ws_join) = spawn_ws_frontend(Arc::clone(&relay.registry), Some(limit)).await;
    let client = Arc::new(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap(),
    );
    let proxy_url = format!("http://{ws_addr}/tunnel/{tunnel_id}/v1/call");
    let dccs = ["maya", "blender", "photoshop"];

    let mut tasks = Vec::new();
    for i in 0..36usize {
        let client = Arc::clone(&client);
        let url = proxy_url.clone();
        let dcc = dccs[i % dccs.len()];
        let oversized = i % 2 == 1;
        tasks.push(tokio::spawn(async move {
            let size = if oversized { limit + 64 } else { 512 };
            let resp = client
                .post(&url)
                .header("content-type", "application/json")
                .body(padded_json(dcc, size))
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

    ws_join.abort();
    relay.shutdown();
    agent_task.abort();
}

/// A caller configuring a body limit above the protocol frame ceiling must not
/// be able to push the tunnel into `FrameTooLarge` (which stops the shared
/// writer). The router clamps the limit to a single-frame-safe value; this
/// test verifies both the clamp constant and the observable boundary.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_body_limit_above_frame_ceiling_is_clamped() {
    use dcc_mcp_tunnel_protocol::MAX_FRAME_BYTES;

    assert!(
        ws_frontend::MAX_SAFE_REQUEST_BODY_BYTES < MAX_FRAME_BYTES as usize,
        "clamped body limit must stay below the tunnel frame ceiling"
    );

    let (relay, tunnel_id, agent_task) = setup_relay_with_tunnel("maya").await;
    // Request a limit well above the 8 MiB frame ceiling; it must be clamped.
    let configured_limit = 32 * 1024 * 1024;
    let (ws_addr, ws_join) =
        spawn_ws_frontend(Arc::clone(&relay.registry), Some(configured_limit)).await;

    let oversized = ws_frontend::MAX_SAFE_REQUEST_BODY_BYTES + 1;
    let stream = tokio::net::TcpStream::connect(ws_addr).await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let header = format!(
        "POST /tunnel/{tunnel_id}/v1/call HTTP/1.1\r\nHost: {ws_addr}\r\nContent-Type: application/json\r\nContent-Length: {oversized}\r\nConnection: close\r\n\r\n"
    );
    writer.write_all(header.as_bytes()).await.unwrap();
    let write_task = tokio::spawn(async move {
        let _ = writer.write_all(&vec![b'x'; oversized]).await;
    });
    let mut resp_buf = Vec::new();
    reader.read_to_end(&mut resp_buf).await.unwrap();
    write_task.abort();
    let status_line = String::from_utf8_lossy(&resp_buf);
    assert!(
        status_line.starts_with("HTTP/1.1 413 "),
        "body above the clamped limit must be rejected with 413, got: {}",
        status_line.lines().next().unwrap_or("")
    );

    // A body within the clamp must still forward through the tunnel intact:
    // proves the clamp value itself is safe and did not disable the route.
    let within = 512 * 1024;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let ok_resp = client
        .post(&format!("http://{ws_addr}/tunnel/{tunnel_id}/v1/call"))
        .header("content-type", "application/json")
        .body(padded_json("maya", within))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);

    ws_join.abort();
    relay.shutdown();
    agent_task.abort();
}
