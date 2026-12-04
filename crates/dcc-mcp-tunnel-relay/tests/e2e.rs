//! End-to-end smoke test for the relay MVP (issue #504).
//!
//! Spins up:
//!   1. an in-process echo TCP server (the "local DCC")
//!   2. a `RelayServer` on `127.0.0.1:0` for both agent and frontend
//!   3. one `dcc-mcp-tunnel-agent` registration that bridges to the echo
//!   4. one frontend client that selects the tunnel and round-trips bytes
//!
//! Asserts that bytes round-trip end-to-end through the relay.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use dcc_mcp_tunnel_agent::{AgentConfig, run_once};
use dcc_mcp_tunnel_protocol::{TunnelClaims, auth};
use dcc_mcp_tunnel_relay::{
    OptionalBinds, RelayConfig, RelayServer, TunnelSummary, data::write_select_tunnel,
};

const SECRET: &[u8] = b"e2e-test-secret-must-exceed-32-bytes";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn spawn_echo_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = sock.read(&mut buf).await {
                    if n == 0 {
                        return;
                    }
                    if sock.write_all(&buf[..n]).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    addr
}

async fn spawn_http_backend() -> std::net::SocketAddr {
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
                let mut tmp = [0u8; 1024];
                let header_end = loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) => return,
                        Ok(n) => n,
                        Err(_) => return,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
                        break pos;
                    }
                };
                let request = String::from_utf8_lossy(&buf[..header_end]);
                let content_len: usize = request
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let mut body_received = buf.len() - (header_end + 4);
                while body_received < content_len {
                    match sock.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => body_received += n,
                    }
                }
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path == "/v1/healthz" {
                    r#"{"status":"ok"}"#
                } else {
                    r#"{"success":true,"source":"relay-http-proxy"}"#
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frontend_round_trips_through_relay_to_local_echo() {
    let echo = spawn_echo_server().await;

    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        public_host: "localhost".into(),
        base_url: "tcp://localhost:0".into(),
        stale_timeout: Duration::from_secs(60),
        max_tunnels: 0,
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();
    let agent_addr = relay.agent_addr;
    let frontend_addr = relay.frontend_addr;
    let registry = Arc::clone(&relay.registry);

    let claims = TunnelClaims {
        sub: "e2e-test".into(),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "e2e".into(),
        allowed_dcc: vec!["maya".into()],
    };
    let token = auth::issue(&claims, SECRET).unwrap();

    let mut agent_cfg = AgentConfig::new(agent_addr.to_string(), token, "maya", echo.to_string());
    agent_cfg.capabilities = vec!["scene.read".into()];
    agent_cfg.instance_id = Some("2d86aa74-9b19-49a4-a166-92b3f47ed84a".into());
    agent_cfg.capabilities_fingerprint = Some("fp-e2e".into());
    agent_cfg.adapter_version = Some("dcc_mcp_maya = 0.3.0".into());
    agent_cfg.scene = Some("shot.ma".into());
    agent_cfg.agent_version = "e2e/0.0".into();
    agent_cfg.heartbeat_interval = Duration::from_secs(5);
    let agent_task = tokio::spawn(async move { run_once(agent_cfg).await });

    // Wait for the registry to see the tunnel — much faster than polling
    // the agent task itself, and gives us the assigned tunnel id.
    let tunnel_id = wait_for_tunnel(&registry).await;

    let mut frontend = TcpStream::connect(frontend_addr).await.unwrap();
    write_select_tunnel(&mut frontend, &tunnel_id)
        .await
        .unwrap();

    let payload = b"hello-relay-mvp";
    frontend.write_all(payload).await.unwrap();

    let mut reply = vec![0u8; payload.len()];
    timeout(Duration::from_secs(3), frontend.read_exact(&mut reply))
        .await
        .expect("echo round-trip timed out")
        .expect("echo round-trip failed");
    assert_eq!(&reply[..], payload);

    drop(frontend);
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_invalid_token() {
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();
    let agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        "garbage-token",
        "maya",
        "127.0.0.1:1",
    );
    let outcome = run_once(agent_cfg).await;
    assert!(
        matches!(
            outcome,
            Err(dcc_mcp_tunnel_agent::ClientError::Rejected(ref ack))
                if !ack.ok
        ),
        "expected Rejected, got {outcome:?}"
    );
    relay.shutdown();
}

async fn wait_for_tunnel(registry: &dcc_mcp_tunnel_relay::TunnelRegistry) -> String {
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(entry) = registry.iter().next() {
                return entry.key().clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("registry never saw the tunnel")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn admin_endpoint_lists_live_tunnel() {
    let echo = spawn_echo_server().await;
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
            admin: Some("127.0.0.1:0".parse().unwrap()),
        },
    )
    .await
    .unwrap();
    let admin_addr = relay.admin_addr.expect("admin endpoint must be bound");
    let claims = TunnelClaims {
        sub: "admin-test".into(),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "e2e".into(),
        allowed_dcc: vec!["houdini".into()],
    };
    let token = auth::issue(&claims, SECRET).unwrap();
    let agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        token,
        "houdini",
        echo.to_string(),
    );
    let agent_task = tokio::spawn(async move { run_once(agent_cfg).await });
    wait_for_tunnel(&relay.registry).await;

    let body = reqwest::get(format!("http://{admin_addr}/tunnels"))
        .await
        .expect("admin /tunnels reachable")
        .json::<Vec<TunnelSummary>>()
        .await
        .expect("response is well-formed JSON");
    assert_eq!(body.len(), 1);
    assert_eq!(body[0].dcc, "houdini");
    assert_eq!(body[0].session_count, 0);
    assert!(body[0].public_url.contains("/tunnel/"));

    let health = reqwest::get(format!("http://{admin_addr}/healthz"))
        .await
        .unwrap();
    assert!(health.status().is_success());

    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_round_trips_through_relay() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let echo = spawn_echo_server().await;
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start_with(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
        OptionalBinds {
            ws_frontend: Some("127.0.0.1:0".parse().unwrap()),
            admin: None,
        },
    )
    .await
    .unwrap();
    let ws_addr = relay.ws_frontend_addr.expect("ws frontend must be bound");
    let claims = TunnelClaims {
        sub: "ws-test".into(),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "e2e".into(),
        allowed_dcc: vec!["blender".into()],
    };
    let token = auth::issue(&claims, SECRET).unwrap();
    let agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        token,
        "blender",
        echo.to_string(),
    );
    let agent_task = tokio::spawn(async move { run_once(agent_cfg).await });
    let tunnel_id = wait_for_tunnel(&relay.registry).await;

    let url = format!("ws://{ws_addr}/tunnel/{tunnel_id}");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect");
    let payload = b"hello-ws-frontend";
    ws.send(Message::Binary(payload.to_vec().into()))
        .await
        .unwrap();
    let reply = timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ws reply timed out")
        .expect("ws stream closed unexpectedly")
        .expect("ws read error");
    match reply {
        Message::Binary(bytes) => assert_eq!(&bytes[..], payload),
        other => panic!("expected binary frame, got {other:?}"),
    }
    let _ = ws.close(None).await;
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_frontend_proxies_rest_requests_through_relay() {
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
            ws_frontend: Some("127.0.0.1:0".parse().unwrap()),
            admin: None,
        },
    )
    .await
    .unwrap();
    let http_addr = relay.ws_frontend_addr.expect("http frontend must be bound");
    let claims = TunnelClaims {
        sub: "http-test".into(),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "e2e".into(),
        allowed_dcc: vec!["maya".into()],
    };
    let token = auth::issue(&claims, SECRET).unwrap();
    let agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        token,
        "maya",
        backend.to_string(),
    );
    let agent_task = tokio::spawn(async move { run_once(agent_cfg).await });
    let tunnel_id = wait_for_tunnel(&relay.registry).await;

    let response = reqwest::Client::new()
        .post(format!("http://{http_addr}/tunnel/{tunnel_id}/v1/call"))
        .json(&serde_json::json!({
            "tool_slug": "maya.test.echo",
            "arguments": {"value": 42}
        }))
        .send()
        .await
        .expect("relay http proxy reachable");
    assert!(response.status().is_success());
    let value = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(value["source"], "relay-http-proxy");

    relay.shutdown();
    agent_task.abort();
}
