//! Reliability, HoL isolation, eviction, Slowloris timeout, connection cap,
//! and HTTP chunking / RAII cleanup tests for `dcc-mcp-tunnel-relay`.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dcc_mcp_tunnel_agent::{AgentConfig, run_once};
use dcc_mcp_tunnel_protocol::{
    Frame, RegisterRequest, TunnelClaims, auth,
    codec::MAX_FRAME_BYTES,
    frame::PROTOCOL_VERSION,
    tokio_io::{read_frame, write_frame},
};
use dcc_mcp_tunnel_relay::{OptionalBinds, RelayConfig, RelayServer, data::write_select_tunnel};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const SECRET: &[u8] = b"relay-reliability-test-secret-over-32-bytes";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn mint_token(dccs: &[&str]) -> String {
    let claims = TunnelClaims {
        sub: "reliability-test".into(),
        iat: now_secs(),
        exp: now_secs() + 600,
        iss: "reliability".into(),
        allowed_dcc: dccs.iter().map(|s| (*s).to_string()).collect(),
    };
    auth::issue(&claims, SECRET).unwrap()
}

async fn wait_for_tunnel_for_dcc(
    registry: &dcc_mcp_tunnel_relay::TunnelRegistry,
    dcc: &str,
) -> String {
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(entry) = registry.iter_by_dcc(dcc).next() {
                return entry.key().clone();
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("registry never saw tunnel for {dcc}"))
}

async fn spawn_echo_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                while let Ok(n) = sock.read(&mut buf).await {
                    if n == 0 || sock.write_all(&buf[..n]).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn long_lived_idle_tunnel_survives_past_stale_timeout_via_heartbeat() {
    let echo = spawn_echo_server().await;
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        stale_timeout: Duration::from_millis(250),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    let mut agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["maya"]),
        "maya",
        echo.to_string(),
    );
    // Heartbeat faster than relay stale_timeout, and read_timeout shorter than
    // total sleep so we verify the relay's Heartbeat echo keeps read_timeout happy.
    agent_cfg.heartbeat_interval = Duration::from_millis(60);
    agent_cfg.read_timeout = Duration::from_millis(200);
    let agent_task = tokio::spawn(run_once(agent_cfg));

    let tunnel_id = wait_for_tunnel_for_dcc(&relay.registry, "maya").await;

    // Sleep > 2.5x stale_timeout and > 3x agent read_timeout while completely idle.
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert!(
        relay.registry.get(&tunnel_id).is_some(),
        "idle tunnel with active heartbeats must survive past stale_timeout"
    );

    // Verify data plane still round-trips through the surviving tunnel.
    let mut frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut frontend, &tunnel_id)
        .await
        .unwrap();
    frontend.write_all(b"maya-still-alive").await.unwrap();
    let mut reply = [0u8; 16];
    timeout(Duration::from_secs(2), frontend.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&reply, b"maya-still-alive");

    drop(frontend);
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn active_data_traffic_keeps_tunnel_alive_without_heartbeats() {
    let echo = spawn_echo_server().await;
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        stale_timeout: Duration::from_millis(240),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    let mut agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["blender"]),
        "blender",
        echo.to_string(),
    );
    // Disable heartbeats completely; only inbound Frame::Data from the echo
    // backend refreshes `entry.touch()`.
    agent_cfg.heartbeat_interval = Duration::ZERO;
    agent_cfg.read_timeout = Duration::ZERO;
    let agent_task = tokio::spawn(run_once(agent_cfg));

    let tunnel_id = wait_for_tunnel_for_dcc(&relay.registry, "blender").await;
    let mut frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut frontend, &tunnel_id)
        .await
        .unwrap();

    for step in 0..8_u8 {
        tokio::time::sleep(Duration::from_millis(75)).await;
        let msg = [b'B', step];
        frontend.write_all(&msg).await.unwrap();
        let mut reply = [0u8; 2];
        timeout(Duration::from_secs(2), frontend.read_exact(&mut reply))
            .await
            .expect("active traffic tunnel must stay alive")
            .unwrap();
        assert_eq!(reply, msg);
    }
    assert!(relay.registry.get(&tunnel_id).is_some());

    drop(frontend);
    relay.shutdown();
    agent_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relay_hol_isolation_stalled_session_does_not_block_sibling_maya_or_blender() {
    // Maya backend: 1st accepted socket is a noisy flooder (sends 8 MiB to
    // saturate a non-reading frontend), 2nd accepted socket is a normal echo.
    let maya_backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let maya_addr = maya_backend.local_addr().unwrap();
    let maya_backend_task = tokio::spawn(async move {
        let (mut flood_sock, _) = maya_backend.accept().await.unwrap();
        tokio::spawn(async move {
            let chunk = vec![0x4D_u8; 32 * 1024];
            for _ in 0..256 {
                if flood_sock.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        loop {
            let Ok((mut echo_sock, _)) = maya_backend.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = echo_sock.read(&mut buf).await {
                    if n == 0 || echo_sock.write_all(&buf[..n]).await.is_err() {
                        return;
                    }
                }
            });
        }
    });

    let blender_addr = spawn_echo_server().await;

    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        stale_timeout: Duration::from_secs(30),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    let maya_agent = tokio::spawn(run_once(AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["maya"]),
        "maya",
        maya_addr.to_string(),
    )));
    let blender_agent = tokio::spawn(run_once(AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["blender"]),
        "blender",
        blender_addr.to_string(),
    )));

    let maya_id = wait_for_tunnel_for_dcc(&relay.registry, "maya").await;
    let blender_id = wait_for_tunnel_for_dcc(&relay.registry, "blender").await;

    // Open stalled Maya session 1 (never reads from `stalled_frontend`).
    let mut stalled_frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut stalled_frontend, &maya_id)
        .await
        .unwrap();

    // Give the flooder a moment to saturate the session inbox.
    tokio::time::sleep(Duration::from_millis(150)).await;

    // Sibling session on the SAME Maya tunnel AND a Blender tunnel session must
    // both round-trip cleanly. Keep this timeout generous: under parallel CI
    // load the echo backend and all pipeline hops compete for scheduler time
    // (the 8 MiB flooder starts alongside the sibling), so a 5s wall-clock
    // budget can expire even when no head-of-line blocking occurred. The
    // round-trip assertion below is the actual isolation contract; this bound
    // only catches a genuine hang and stays below the 30s stale-session
    // timeout used by this test.
    let mut maya_sibling = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut maya_sibling, &maya_id)
        .await
        .unwrap();
    maya_sibling.write_all(b"maya-sibling-ok").await.unwrap();
    let mut maya_reply = [0u8; 15];
    timeout(
        Duration::from_secs(15),
        maya_sibling.read_exact(&mut maya_reply),
    )
    .await
    .expect("sibling Maya session must not be blocked by stalled session")
    .unwrap();
    assert_eq!(&maya_reply, b"maya-sibling-ok");

    let mut blender_client = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut blender_client, &blender_id)
        .await
        .unwrap();
    blender_client.write_all(b"blender-ok").await.unwrap();
    let mut blender_reply = [0u8; 10];
    timeout(
        Duration::from_secs(2),
        blender_client.read_exact(&mut blender_reply),
    )
    .await
    .expect("Blender session must remain responsive")
    .unwrap();
    assert_eq!(&blender_reply, b"blender-ok");

    drop(stalled_frontend);
    drop(maya_sibling);
    drop(blender_client);
    maya_backend_task.abort();
    maya_agent.abort();
    blender_agent.abort();
    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_proxy_chunks_large_payload_above_max_frame_bytes_and_cleans_up_on_error() {
    // HTTP backend reads full Content-Length body and responds with total bytes
    // received; if path == "/hang", it accepts the request and holds open.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 64 * 1024];
                let header_end = loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos;
                    }
                };
                let head_str = String::from_utf8_lossy(&buf[..header_end]);
                let path = head_str
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if path == "/hang" {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    return;
                }
                let content_len: usize = head_str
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
                let resp_body = format!(r#"{{"bytes":{body_received}}}"#);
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

    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        max_http_request_body_bytes: (MAX_FRAME_BYTES as usize) + 2 * 1024 * 1024,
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
    let http_addr = relay.ws_frontend_addr.unwrap();

    let agent_task = tokio::spawn(run_once(AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["houdini"]),
        "houdini",
        backend_addr.to_string(),
    )));
    let tunnel_id = wait_for_tunnel_for_dcc(&relay.registry, "houdini").await;

    // 1. Send > MAX_FRAME_BYTES (9 MiB > 8 MiB) via HTTP proxy.
    let large_len = (MAX_FRAME_BYTES as usize) + 1024 * 1024;
    let payload = vec![0xCD_u8; large_len];
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{http_addr}/tunnel/{tunnel_id}/v1/upload"))
        .body(payload)
        .send()
        .await
        .expect("large HTTP request should succeed via 32 KiB chunking");
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let json: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(json["bytes"], large_len);

    // 2. Verify RAII SessionGuard cleans up session_count when client cancels
    //    while waiting for headers from `/hang`.
    let hang_req = client
        .get(format!("http://{http_addr}/tunnel/{tunnel_id}/hang"))
        .timeout(Duration::from_millis(120))
        .send()
        .await;
    assert!(hang_req.is_err(), "hanging request should time out");

    timeout(Duration::from_secs(2), async {
        loop {
            let count = relay
                .registry
                .get(&tunnel_id)
                .map(|e| e.handle.session_count())
                .unwrap_or(0);
            if count == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("RAII SessionGuard must reset session_count to 0 after cancellation");

    backend_task.abort();
    agent_task.abort();
    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn half_open_stalled_agent_with_open_session_is_evicted_and_cancelled() {
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        stale_timeout: Duration::from_millis(150),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    // Connect a raw stalled agent: complete Register, then go completely silent.
    let mut stalled_agent = TcpStream::connect(relay.agent_addr).await.unwrap();
    write_frame(
        &mut stalled_agent,
        &Frame::Register(RegisterRequest {
            protocol_version: PROTOCOL_VERSION,
            token: mint_token(&["maya"]),
            dcc: "maya".into(),
            capabilities: vec![],
            agent_version: "stalled/0.1".into(),
            instance_id: None,
            capabilities_fingerprint: None,
            adapter_version: None,
            scene: None,
        }),
    )
    .await
    .unwrap();
    let ack = match read_frame(&mut stalled_agent).await.unwrap().unwrap() {
        Frame::RegisterAck(ack) => ack,
        other => panic!("expected RegisterAck, got {other:?}"),
    };
    assert!(ack.ok);
    let tunnel_id = ack.tunnel_id.unwrap();

    // Attach a frontend session so session_count == 1 while agent is half-open.
    let mut frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut frontend, &tunnel_id)
        .await
        .unwrap();
    timeout(Duration::from_secs(2), async {
        loop {
            if relay
                .registry
                .get(&tunnel_id)
                .is_some_and(|e| e.handle.session_count() == 1)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("session should be registered");

    // Wait for background eviction sweeper to evict the half-open tunnel even
    // though session_count == 1, and verify both frontend and stalled agent
    // sockets observe teardown promptly.
    timeout(Duration::from_secs(2), async {
        loop {
            if relay.registry.get(&tunnel_id).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("stalled half-open tunnel must be evicted even with open sessions");

    let mut buf = [0u8; 64];
    let frontend_eof = timeout(Duration::from_secs(2), frontend.read(&mut buf))
        .await
        .expect("frontend read must wake up on eviction");
    assert!(
        matches!(frontend_eof, Ok(0) | Err(_)),
        "expected EOF/error on evicted frontend session, got {frontend_eof:?}"
    );

    // The agent's OpenSession frame may arrive first on `stalled_agent` before
    // writer shutdown EOF, so drain until EOF.
    let agent_closed = timeout(Duration::from_secs(2), async {
        loop {
            match stalled_agent.read(&mut buf).await {
                Ok(0) | Err(_) => return true,
                Ok(_) => continue,
            }
        }
    })
    .await
    .expect("relay writer/reader must cancel and close stalled agent socket");
    assert!(agent_closed);

    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slowloris_handshake_times_out_on_control_and_data_listeners() {
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        handshake_timeout: Duration::from_millis(120),
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    // 1. Slowloris on agent listener (sends 1 byte of frame length, stalls).
    let mut slow_agent = TcpStream::connect(relay.agent_addr).await.unwrap();
    slow_agent.write_all(&[0x00]).await.unwrap();
    let mut buf = [0u8; 16];
    let agent_res = timeout(Duration::from_secs(2), slow_agent.read(&mut buf))
        .await
        .expect("slowloris agent socket must be closed by handshake_timeout");
    assert!(matches!(agent_res, Ok(0) | Err(_)));

    // 2. Slowloris on frontend listener (sends 1 byte of tunnel_id len, stalls).
    let mut slow_frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    slow_frontend.write_all(&[0x00]).await.unwrap();
    let frontend_res = timeout(Duration::from_secs(2), slow_frontend.read(&mut buf))
        .await
        .expect("slowloris frontend socket must be closed by handshake_timeout");
    assert!(matches!(frontend_res, Ok(0) | Err(_)));

    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn semaphore_connection_cap_drops_excess_connections() {
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        handshake_timeout: Duration::from_secs(5),
        max_connections: 2,
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    // Hold both available connection permits.
    let held1 = TcpStream::connect(relay.agent_addr).await.unwrap();
    let held2 = TcpStream::connect(relay.frontend_addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 3rd connection exceeds max_connections = 2 and must be dropped immediately.
    let mut excess = TcpStream::connect(relay.frontend_addr).await.unwrap();
    let mut buf = [0u8; 16];
    let excess_res = timeout(Duration::from_secs(1), excess.read(&mut buf))
        .await
        .expect("excess connection should close immediately when semaphore is full");
    assert!(
        matches!(excess_res, Ok(0) | Err(_)),
        "expected EOF/reset on excess connection, got {excess_res:?}"
    );

    // Free one permit and verify a new connection is accepted (and stays open
    // waiting for handshake rather than closing immediately).
    drop(held2);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut allowed = TcpStream::connect(relay.frontend_addr).await.unwrap();
    let stay_open = timeout(Duration::from_millis(120), allowed.read(&mut buf)).await;
    assert!(
        stay_open.is_err(),
        "new connection after freeing permit should remain open during handshake"
    );

    drop(held1);
    drop(allowed);
    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_frontend_chunks_large_binary_message_above_max_frame_bytes() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let echo = spawn_echo_server().await;
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        max_http_request_body_bytes: (MAX_FRAME_BYTES as usize) + 2 * 1024 * 1024,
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
    let ws_addr = relay.ws_frontend_addr.unwrap();

    let agent_task = tokio::spawn(run_once(AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["unreal"]),
        "unreal",
        echo.to_string(),
    )));
    let tunnel_id = wait_for_tunnel_for_dcc(&relay.registry, "unreal").await;

    let url = format!("ws://{ws_addr}/tunnel/{tunnel_id}");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(url).await.unwrap();

    let large_len = (MAX_FRAME_BYTES as usize) + 512 * 1024;
    let payload: Vec<u8> = (0..large_len).map(|i| (i % 251) as u8).collect();
    ws.send(Message::Binary(payload.clone().into()))
        .await
        .unwrap();

    let mut received = Vec::with_capacity(large_len);
    timeout(Duration::from_secs(5), async {
        while received.len() < large_len {
            match ws.next().await {
                Some(Ok(Message::Binary(chunk))) => received.extend_from_slice(&chunk),
                other => panic!("unexpected ws message: {other:?}"),
            }
        }
    })
    .await
    .expect("large WS binary echo must complete");

    assert_eq!(received, payload);
    let _ = ws.close(None).await;
    agent_task.abort();
    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_half_close_respects_agent_max_concurrent_sessions() {
    struct ConnCountGuard(Arc<AtomicUsize>);
    impl Drop for ConnCountGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    let active_conns = Arc::new(AtomicUsize::new(0));
    let peak_conns = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    let active_for_srv = Arc::clone(&active_conns);
    let peak_for_srv = Arc::clone(&peak_conns);
    let backend_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let cur = active_for_srv.fetch_add(1, Ordering::SeqCst) + 1;
            peak_for_srv.fetch_max(cur, Ordering::SeqCst);
            let guard = ConnCountGuard(Arc::clone(&active_for_srv));
            tokio::spawn(async move {
                let _guard = guard;
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = match sock.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        max_http_request_body_bytes: (MAX_FRAME_BYTES as usize) + 2 * 1024 * 1024,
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
    let http_addr = relay.ws_frontend_addr.unwrap();

    let mut agent_cfg = AgentConfig::new(
        relay.agent_addr.to_string(),
        mint_token(&["maya"]),
        "maya",
        backend_addr.to_string(),
    );
    agent_cfg.max_concurrent_sessions = 2;
    let agent_task = tokio::spawn(run_once(agent_cfg));
    let tunnel_id = wait_for_tunnel_for_dcc(&relay.registry, "maya").await;

    let client = reqwest::Client::new();
    let mut tasks = Vec::with_capacity(8);
    for idx in 0..8_usize {
        if idx > 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let client = client.clone();
        let url = format!("http://{http_addr}/tunnel/{tunnel_id}/slow/{idx}");
        tasks.push(tokio::spawn(async move {
            client.get(url).send().await.unwrap().status()
        }));
    }

    let mut ok_count = 0_usize;
    let mut rejected_count = 0_usize;
    for t in tasks {
        match t.await.unwrap() {
            reqwest::StatusCode::OK => ok_count += 1,
            reqwest::StatusCode::BAD_GATEWAY => rejected_count += 1,
            other => panic!("unexpected HTTP status: {other}"),
        }
    }

    let peak = peak_conns.load(Ordering::SeqCst);
    assert!(
        peak <= 2,
        "peak concurrent backend connections {peak} exceeded max_concurrent_sessions=2"
    );
    assert!(
        ok_count >= 2,
        "expected at least 2 requests to succeed, got {ok_count}"
    );
    assert_eq!(ok_count + rejected_count, 8);

    timeout(Duration::from_secs(2), async {
        loop {
            if active_conns.load(Ordering::SeqCst) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("all backend connections should finish cleanly");

    backend_task.abort();
    agent_task.abort();
    relay.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn evicted_frontend_releases_connection_permit() {
    // A stalled agent plus an attached frontend session hold both permits
    // (max_connections = 2). When the stale tunnel is torn down, the
    // frontend read loop must observe the cancellation token and return its
    // permit instead of pinning it forever with a blocking read.
    let cfg = RelayConfig {
        jwt_secret: SECRET.to_vec(),
        stale_timeout: Duration::from_millis(300),
        max_connections: 2,
        ..RelayConfig::default()
    };
    let relay = RelayServer::start(
        cfg,
        "127.0.0.1:0".parse().unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();

    // Stalled agent: complete Register then go silent.
    let mut stalled_agent = TcpStream::connect(relay.agent_addr).await.unwrap();
    write_frame(
        &mut stalled_agent,
        &Frame::Register(RegisterRequest {
            protocol_version: PROTOCOL_VERSION,
            token: mint_token(&["maya"]),
            dcc: "maya".into(),
            capabilities: vec![],
            agent_version: "stalled/0.1".into(),
            instance_id: None,
            capabilities_fingerprint: None,
            adapter_version: None,
            scene: None,
        }),
    )
    .await
    .unwrap();
    let ack = match read_frame(&mut stalled_agent).await.unwrap().unwrap() {
        Frame::RegisterAck(ack) => ack,
        other => panic!("expected RegisterAck, got {other:?}"),
    };
    assert!(ack.ok);
    let tunnel_id = ack.tunnel_id.unwrap();

    // Frontend session occupies the second permit.
    let mut frontend = TcpStream::connect(relay.frontend_addr).await.unwrap();
    write_select_tunnel(&mut frontend, &tunnel_id)
        .await
        .unwrap();
    timeout(Duration::from_secs(2), async {
        loop {
            if relay
                .registry
                .get(&tunnel_id)
                .is_some_and(|e| e.handle.session_count() == 1)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("session should be registered");

    // Third connection must be rejected while both permits are held.
    let mut excess = TcpStream::connect(relay.frontend_addr).await.unwrap();
    let mut buf = [0u8; 16];
    let excess_res = timeout(Duration::from_secs(1), excess.read(&mut buf))
        .await
        .expect("excess connection should close while semaphore is full");
    assert!(matches!(excess_res, Ok(0) | Err(_)));
    drop(excess);

    // Wait for the tunnel to be torn down (idle read timeout or sweeper).
    timeout(Duration::from_secs(3), async {
        loop {
            if relay.registry.get(&tunnel_id).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("stalled tunnel must be evicted");

    // The frontend permit must be released: a new connection now stays open
    // waiting for its handshake instead of being dropped immediately.
    let mut allowed = TcpStream::connect(relay.frontend_addr).await.unwrap();
    let stay_open = timeout(Duration::from_millis(150), allowed.read(&mut buf)).await;
    assert!(
        stay_open.is_err(),
        "connection permit must be released after frontend teardown"
    );

    drop(frontend);
    drop(stalled_agent);
    drop(allowed);
    relay.shutdown();
}
