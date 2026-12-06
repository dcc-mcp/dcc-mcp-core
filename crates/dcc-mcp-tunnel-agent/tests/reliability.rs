//! Regression and reliability tests for `dcc-mcp-tunnel-agent`.
//!
//! Covers:
//! - Connect, handshake, and idle read timeouts (`R2-Rob-34`)
//! - `max_concurrent_sessions` cap enforcement (`R2-Rob-34`)
//! - Local backend connect failure sending `CloseSession` (`R2-UC-25`)
//! - Agent-side HoL isolation when one local backend stalls (`R2-UC-25`)

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use dcc_mcp_tunnel_agent::{AgentConfig, ClientError, run_once};
use dcc_mcp_tunnel_protocol::{
    CloseReason, Frame, RegisterAck, SessionId,
    tokio_io::{read_frame, write_frame},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;

fn ack_ok(tunnel_id: &str) -> Frame {
    Frame::RegisterAck(RegisterAck {
        ok: true,
        tunnel_id: Some(tunnel_id.into()),
        public_url: Some(format!("http://relay.test/tunnel/{tunnel_id}")),
        error_code: None,
        message: None,
    })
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
                let mut buf = [0u8; 4096];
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_timeout_bounds_slow_dial() {
    // Bind and immediately drop a loopback listener so the port is unused.
    // Loopback bypasses VPN/TUN adapters: on Windows, dialing an unused
    // loopback port stalls ~2 s across SYN retries, so a 40 ms
    // connect_timeout returns Timeout("relay connect") promptly; on Unix it
    // refuses immediately with Connect(_). Both must complete well under 500 ms.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);

    let mut cfg = AgentConfig::new(closed_addr.to_string(), "tok", "maya", "127.0.0.1:1");
    cfg.connect_timeout = Duration::from_millis(40);
    let started = Instant::now();
    let res = run_once(cfg).await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "connect_timeout took too long: {elapsed:?}"
    );
    assert!(
        matches!(
            res,
            Err(ClientError::Timeout("relay connect")) | Err(ClientError::Connect(_))
        ),
        "expected connect timeout or immediate dial error, got {res:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handshake_timeout_fires_when_relay_never_sends_register_ack() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _ = read_frame(&mut sock).await;
        // Hold socket open silently without replying with RegisterAck.
        tokio::time::sleep(Duration::from_secs(2)).await;
    });

    let mut cfg = AgentConfig::new(relay_addr.to_string(), "tok", "maya", "127.0.0.1:1");
    cfg.handshake_timeout = Duration::from_millis(80);
    let res = timeout(Duration::from_secs(2), run_once(cfg))
        .await
        .expect("run_once must not hang");
    assert!(
        matches!(res, Err(ClientError::Timeout("relay handshake read"))),
        "expected handshake read timeout, got {res:?}"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_timeout_fires_when_relay_goes_silent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let frame = read_frame(&mut sock).await.unwrap().unwrap();
        assert!(matches!(frame, Frame::Register(_)));
        write_frame(&mut sock, &ack_ok("silent-tunnel"))
            .await
            .unwrap();
        // Send nothing else and hold socket open.
        tokio::time::sleep(Duration::from_secs(2)).await;
    });

    let mut cfg = AgentConfig::new(relay_addr.to_string(), "tok", "blender", "127.0.0.1:1");
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_millis(100);
    let res = timeout(Duration::from_secs(2), run_once(cfg))
        .await
        .expect("run_once must time out on idle read");
    assert!(
        matches!(res, Err(ClientError::Timeout("relay read"))),
        "expected relay read timeout, got {res:?}"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_concurrent_sessions_rejects_excess_with_close_session() {
    let echo = spawn_echo_server().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = listener.local_addr().unwrap();

    let mut cfg = AgentConfig::new(relay_addr.to_string(), "tok", "maya", echo.to_string());
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    cfg.max_concurrent_sessions = 2;

    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = listener.accept().await.unwrap();
    let reg = read_frame(&mut sock).await.unwrap().unwrap();
    assert!(matches!(reg, Frame::Register(_)));
    write_frame(&mut sock, &ack_ok("cap-tunnel")).await.unwrap();

    // Open 2 allowed sessions + 1 excess session.
    for session_id in [1_u32, 2, 3] {
        write_frame(
            &mut sock,
            &Frame::OpenSession {
                session_id,
                client_info: None,
            },
        )
        .await
        .unwrap();
    }

    // Session 3 must be rejected promptly with CloseSession { reason: Error }.
    let rejected = timeout(Duration::from_secs(2), read_frame(&mut sock))
        .await
        .expect("expected CloseSession for excess session")
        .unwrap()
        .unwrap();
    assert_eq!(
        rejected,
        Frame::CloseSession {
            session_id: 3,
            reason: CloseReason::Error,
        }
    );

    // Sessions 1 and 2 must remain usable.
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 1,
            payload: b"maya-ok".to_vec(),
        },
    )
    .await
    .unwrap();
    let reply = timeout(Duration::from_secs(2), read_frame(&mut sock))
        .await
        .expect("session 1 reply")
        .unwrap()
        .unwrap();
    assert_eq!(
        reply,
        Frame::Data {
            session_id: 1,
            payload: b"maya-ok".to_vec(),
        }
    );

    drop(sock);
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stalled_local_backend_is_isolated_without_blocking_sibling_session() {
    // Route a single agent to a local listener whose 1st accepted socket
    // stalls forever without calling `read()`, while its 2nd accepted socket
    // echoes normally.
    let mixed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mixed_addr = mixed_listener.local_addr().unwrap();
    let mixed_task = tokio::spawn(async move {
        // 1st connection: stall forever without reading.
        let (stalled_sock, _) = mixed_listener.accept().await.unwrap();
        // 2nd connection: echo normally.
        let (mut healthy_sock, _) = mixed_listener.accept().await.unwrap();
        let echo_task = tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = healthy_sock.read(&mut buf).await {
                if n == 0 || healthy_sock.write_all(&buf[..n]).await.is_err() {
                    return;
                }
            }
        });
        let _ = echo_task.await;
        drop(stalled_sock);
    });

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();

    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "photoshop",
        mixed_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("hol-agent-tunnel"))
        .await
        .unwrap();

    // Open session 1 (connects to stalled socket) then session 2 (connects to echo).
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 2,
            client_info: None,
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;

    // Flood session 1 with 128 x 64 KiB payloads (8 MiB total) so the local
    // TCP buffer + 32-slot inbox saturate. The agent must evict session 1
    // instead of freezing the demux loop.
    let big_chunk = vec![0x5A_u8; 64 * 1024];
    for _ in 0..128 {
        write_frame(
            &mut sock,
            &Frame::Data {
                session_id: 1,
                payload: big_chunk.clone(),
            },
        )
        .await
        .unwrap();
    }

    // Immediately send on sibling session 2 and verify it echoes promptly.
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 2,
            payload: b"sibling-photoshop-ping".to_vec(),
        },
    )
    .await
    .unwrap();

    let mut saw_sibling_reply = false;
    let mut saw_stalled_close = false;
    let deadline = tokio::time::sleep(Duration::from_secs(3));
    tokio::pin!(deadline);
    while !(saw_sibling_reply && saw_stalled_close) {
        tokio::select! {
            _ = &mut deadline => break,
            res = read_frame(&mut sock) => {
                match res.unwrap() {
                    Some(Frame::Data { session_id: 2, payload }) => {
                        assert_eq!(payload, b"sibling-photoshop-ping");
                        saw_sibling_reply = true;
                    }
                    Some(Frame::CloseSession { session_id: 1, .. }) => {
                        saw_stalled_close = true;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }
    }
    assert!(saw_sibling_reply, "sibling session 2 must remain unblocked");
    assert!(
        saw_stalled_close,
        "stalled session 1 must be closed with CloseSession"
    );

    drop(sock);
    mixed_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_backend_connect_failure_sends_close_session() {
    // Bind and immediately drop a listener to guarantee an unused port.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = unused.local_addr().unwrap();
    drop(unused);

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();

    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "zbrush",
        closed_port.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    cfg.connect_timeout = Duration::from_millis(120);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("closed-backend"))
        .await
        .unwrap();

    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 42 as SessionId,
            client_info: None,
        },
    )
    .await
    .unwrap();

    let close = timeout(Duration::from_secs(4), read_frame(&mut sock))
        .await
        .expect("agent should send CloseSession on local connect failure")
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            close,
            Frame::CloseSession {
                session_id: 42,
                reason: CloseReason::BackendGone | CloseReason::Error,
            }
        ),
        "expected CloseSession for session 42, got {close:?}"
    );

    drop(sock);
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rapid_open_and_close_session_error_does_not_leak_backend_sockets() {
    struct ActiveConnGuard(Arc<AtomicUsize>);
    impl Drop for ActiveConnGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    let active_conns = Arc::new(AtomicUsize::new(0));
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let active_for_srv = Arc::clone(&active_conns);
    let backend_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = backend_listener.accept().await else {
                return;
            };
            active_for_srv.fetch_add(1, Ordering::SeqCst);
            let active_guard = ActiveConnGuard(Arc::clone(&active_for_srv));
            tokio::spawn(async move {
                let _guard = active_guard;
                // Keepalive probe: only detects full socket close (RST/BrokenPipe)
                // rather than half-close FIN, so a leaked `relay_pump` keeps the
                // connection alive indefinitely.
                loop {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                    if sock.write_all(b"k").await.is_err() {
                        return;
                    }
                }
            });
        }
    });

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("rapid-close-tunnel"))
        .await
        .unwrap();

    // Send 10 OpenSession + CloseSession(Error) pairs back-to-back so many
    // CloseSession frames race ahead of `bridge_session` entering `select!`.
    for session_id in 1..=10_u32 {
        write_frame(
            &mut sock,
            &Frame::OpenSession {
                session_id,
                client_info: None,
            },
        )
        .await
        .unwrap();
        write_frame(
            &mut sock,
            &Frame::CloseSession {
                session_id,
                reason: CloseReason::Error,
            },
        )
        .await
        .unwrap();
    }

    timeout(Duration::from_secs(2), async {
        loop {
            if active_conns.load(Ordering::SeqCst) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("all backend sockets must close promptly after rapid OpenSession+CloseSession");

    assert_eq!(active_conns.load(Ordering::SeqCst), 0);

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backend_write_failure_still_sends_close_session() {
    // A local backend that accepts a connection but never reads makes the
    // relay -> backend write_all eventually stall. With a short
    // backend_write_timeout, `abort_pump` is taken and `relay_pump.abort()`
    // would skip its own CloseSession(BackendGone) cleanup. The fix must emit
    // CloseSession on this path so the relay releases the session instead of
    // leaving the remote client hanging.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        let (sock, _) = backend_listener.accept().await.unwrap();
        // Hold the socket open but never read, so the agent's writes to it
        // eventually block after the receive buffer fills.
        tokio::time::sleep(Duration::from_secs(4)).await;
        drop(sock);
    });

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();

    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    cfg.connect_timeout = Duration::from_secs(2);
    cfg.backend_write_timeout = Duration::from_millis(150);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("write-fail")).await.unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 7 as SessionId,
            client_info: None,
        },
    )
    .await
    .unwrap();

    // Push enough data toward the backend to fill its receive buffer and
    // force the write_all timeout, then read the CloseSession the agent must
    // emit even though the relay pump itself was aborted.
    let close = timeout(Duration::from_secs(5), async {
        for _ in 0..128 {
            if write_frame(
                &mut sock,
                &Frame::Data {
                    session_id: 7,
                    payload: vec![0x7F; 64 * 1024],
                },
            )
            .await
            .is_err()
            {
                break;
            }
        }
        loop {
            match read_frame(&mut sock).await {
                Ok(Some(Frame::CloseSession {
                    session_id: 7,
                    reason,
                })) => return Some(reason),
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => return None,
            }
        }
    })
    .await
    .expect("agent must send CloseSession on backend write failure")
    .expect("expected CloseSession frame");

    assert!(
        matches!(close, CloseReason::BackendGone),
        "expected CloseSession(BackendGone) for session 7, got {close:?}"
    );

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_flooding_session_mid_write_does_not_corrupt_tunnel_framing() {
    // Regression: when `CloseSession` aborts a session whose backend->relay
    // pump is back-pressured mid-frame, the shared tunnel stream must stay
    // frame-aligned so a sibling session on the same tunnel still round-trips.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        // 1st connection: flooder.
        let (mut flood_sock, _) = backend_listener.accept().await.unwrap();
        tokio::spawn(async move {
            let chunk = vec![0x4D_u8; 32 * 1024];
            for _ in 0..256 {
                if flood_sock.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        // Subsequent connections: echo.
        loop {
            let Ok((mut echo_sock, _)) = backend_listener.accept().await else {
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

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(5);
    cfg.backend_write_timeout = Duration::from_millis(200);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("framing-safe"))
        .await
        .unwrap();

    // Open session 1 (flooder), let its outbound writes back-pressure, then
    // force-close it from the relay side while frames are in flight.
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    write_frame(
        &mut sock,
        &Frame::CloseSession {
            session_id: 1,
            reason: CloseReason::IdleTimeout,
        },
    )
    .await
    .unwrap();

    // Open sibling session 2 and verify its echo arrives with valid framing.
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 2,
            client_info: None,
        },
    )
    .await
    .unwrap();
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 2,
            payload: b"sibling-after-abort".to_vec(),
        },
    )
    .await
    .unwrap();

    let echoed = timeout(Duration::from_secs(5), async {
        let mut collected = Vec::new();
        loop {
            match read_frame(&mut sock)
                .await
                .expect("tunnel framing must remain valid")
            {
                Some(Frame::Data {
                    session_id: 2,
                    payload,
                }) => {
                    collected.extend_from_slice(&payload);
                    if collected.len() >= b"sibling-after-abort".len() {
                        return collected;
                    }
                }
                Some(_) => continue,
                None => panic!("agent disconnected unexpectedly"),
            }
        }
    })
    .await
    .expect("sibling session must echo after session 1 abort");
    assert_eq!(echoed, b"sibling-after-abort");

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_write_timeout_closes_only_stalled_session_not_sibling() {
    // A short per-session `backend_write_timeout` (150 ms) must only close the
    // back-pressured session with `CloseSession(BackendGone)` when `frame_tx`
    // stalls; it must NOT tear down the shared tunnel or disrupt sibling
    // sessions during a transient (< 5 s) relay drain pause.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        // 1st connection: flooder.
        let (mut flood_sock, _) = backend_listener.accept().await.unwrap();
        tokio::spawn(async move {
            let chunk = vec![0x5A_u8; 32 * 1024];
            for _ in 0..512 {
                if flood_sock.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        // Subsequent connections: echo.
        loop {
            let Ok((mut echo_sock, _)) = backend_listener.accept().await else {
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

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(10);
    cfg.backend_write_timeout = Duration::from_millis(150);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("session-timeout-isolated"))
        .await
        .unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();

    // Pause reading long enough for TCP + `frame_tx` back-pressure to trip
    // session 1's 150 ms `backend_write_timeout`, while staying well below the
    // shared tunnel's 5 s write timeout.
    tokio::time::sleep(Duration::from_millis(400)).await;

    let close_reason = timeout(Duration::from_secs(5), async {
        loop {
            match read_frame(&mut sock)
                .await
                .expect("shared tunnel must remain valid")
            {
                Some(Frame::CloseSession {
                    session_id: 1,
                    reason,
                }) => return reason,
                Some(_) => continue,
                None => panic!("shared tunnel disconnected on single-session write timeout"),
            }
        }
    })
    .await
    .expect("timed-out session 1 must emit CloseSession");
    assert_eq!(close_reason, CloseReason::BackendGone);

    // Sibling session 2 must still work on the same shared tunnel.
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 2,
            client_info: None,
        },
    )
    .await
    .unwrap();
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 2,
            payload: b"sibling-after-session-timeout".to_vec(),
        },
    )
    .await
    .unwrap();

    let echoed = timeout(Duration::from_secs(5), async {
        let mut collected = Vec::new();
        loop {
            match read_frame(&mut sock)
                .await
                .expect("shared tunnel framing must remain valid")
            {
                Some(Frame::Data {
                    session_id: 2,
                    payload,
                }) => {
                    collected.extend_from_slice(&payload);
                    if collected.len() >= b"sibling-after-session-timeout".len() {
                        return collected;
                    }
                }
                Some(_) => continue,
                None => panic!("agent disconnected unexpectedly"),
            }
        }
    })
    .await
    .expect("sibling session must echo after session 1 write timeout");
    assert_eq!(echoed, b"sibling-after-session-timeout");

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_tunnel_write_timeout_disconnects_on_dead_relay() {
    // When the relay stops reading completely, the shared tunnel writer waits
    // for the tunnel-level write timeout (`HEARTBEAT_WRITE_TIMEOUT`, 5 s) even
    // when `backend_write_timeout` is short (150 ms), then disconnects cleanly.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        let (mut sock, _) = backend_listener.accept().await.unwrap();
        let chunk = vec![0x5A_u8; 32 * 1024];
        for _ in 0..512 {
            if sock.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(15);
    cfg.backend_write_timeout = Duration::from_millis(150);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("dead-relay-timeout"))
        .await
        .unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();

    // Stop reading from `sock` so the shared TCP connection stalls past 5 s.
    let started = Instant::now();
    let res = timeout(Duration::from_secs(8), agent_task)
        .await
        .expect("agent must time out at shared tunnel write timeout (~5 s)")
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(4),
        "shared tunnel must not abort at 150 ms backend_write_timeout; elapsed {elapsed:?}"
    );
    assert!(
        matches!(res, Err(ClientError::Timeout("relay frame write"))),
        "expected relay frame write timeout, got {res:?}"
    );

    drop(sock);
    backend_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn data_write_survives_stall_within_backend_write_timeout() {
    // Regression: a slow relay drain that recovers after > 5 s (longer than
    // `HEARTBEAT_WRITE_TIMEOUT`) but within the default 10 s
    // `backend_write_timeout` must NOT tear down the tunnel.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let backend_task = tokio::spawn(async move {
        // 1st connection: flood enough bytes to fill TCP buffers while relay pauses.
        let (mut flood_sock, _) = backend_listener.accept().await.unwrap();
        tokio::spawn(async move {
            let chunk = vec![0x33_u8; 32 * 1024];
            for _ in 0..512 {
                if flood_sock.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        // Subsequent connections: echo.
        loop {
            let Ok((mut echo_sock, _)) = backend_listener.accept().await else {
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

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "blender",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(15);
    // Default `backend_write_timeout` is 10 s (> 5.3 s stall).
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("slow-drain")).await.unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();

    // Pause reading past `HEARTBEAT_WRITE_TIMEOUT` (5 s) while staying under
    // `backend_write_timeout` (10 s).
    tokio::time::sleep(Duration::from_millis(5300)).await;

    // Now open sibling session 2 and drain frames; the tunnel must still be alive.
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 2,
            client_info: None,
        },
    )
    .await
    .unwrap();
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 2,
            payload: b"survived-slow-drain".to_vec(),
        },
    )
    .await
    .unwrap();

    let echoed = timeout(Duration::from_secs(5), async {
        let mut collected = Vec::new();
        loop {
            match read_frame(&mut sock)
                .await
                .expect("tunnel framing must remain valid after slow drain")
            {
                Some(Frame::Data {
                    session_id: 2,
                    payload,
                }) => {
                    collected.extend_from_slice(&payload);
                    if collected.len() >= b"survived-slow-drain".len() {
                        return collected;
                    }
                }
                Some(_) => continue,
                None => {
                    panic!("tunnel disconnected during slow drain within backend_write_timeout")
                }
            }
        }
    })
    .await
    .expect("sibling session must echo after slow drain recovery");
    assert_eq!(echoed, b"survived-slow-drain");

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_data_frame_honors_backend_write_timeout_without_full_queue() {
    // Regression test for #3064: even when `frame_tx` has free capacity, a
    // `Data` frame whose actual write toward the relay stalls past
    // `backend_write_timeout` (150 ms) while the shared connection recovers at
    // 400 ms must time out the session with `CloseSession(BackendGone)` and
    // drop the stale queued frame rather than writing it out after recovery.
    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    let (session1_accepted_tx, session1_accepted_rx) = tokio::sync::oneshot::channel::<()>();
    let (writer_blocked_tx, writer_blocked_rx) = tokio::sync::oneshot::channel::<()>();
    let (marker_sent_tx, marker_sent_rx) = tokio::sync::oneshot::channel::<()>();
    let backend_task = tokio::spawn(async move {
        // 1st connection (session 1): flood enough chunks to fill the OS TCP
        // send buffer so the shared writer task blocks inside `write_frame`.
        let (mut flood_sock, _) = backend_listener.accept().await.unwrap();
        let _ = session1_accepted_tx.send(());
        tokio::spawn(async move {
            let chunk = vec![0x5A_u8; 32 * 1024];
            let mut writer_blocked_tx = Some(writer_blocked_tx);
            loop {
                match timeout(Duration::from_millis(50), flood_sock.write_all(&chunk)).await {
                    Ok(Ok(())) => continue,
                    Ok(Err(_)) | Err(_) => {
                        if let Some(tx) = writer_blocked_tx.take() {
                            let _ = tx.send(());
                        }
                        break;
                    }
                }
            }
        });
        // 2nd connection (session 2): wait until session 1 has stalled the
        // shared writer, then send a single small marker so it enqueues into
        // `frame_tx` (with plenty of free slots) behind session 1's blocked
        // `write_frame`.
        let (mut marker_sock, _) = backend_listener.accept().await.unwrap();
        tokio::spawn(async move {
            let _ = writer_blocked_rx.await;
            let _ = marker_sock
                .write_all(b"queued-after-timeout-must-not-deliver")
                .await;
            let _ = marker_sent_tx.send(());
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        // Subsequent connections (session 3): echo.
        loop {
            let Ok((mut echo_sock, _)) = backend_listener.accept().await else {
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

    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay_listener.local_addr().unwrap();
    let mut cfg = AgentConfig::new(
        relay_addr.to_string(),
        "tok",
        "maya",
        backend_addr.to_string(),
    );
    cfg.heartbeat_interval = Duration::ZERO;
    cfg.read_timeout = Duration::from_secs(10);
    cfg.backend_write_timeout = Duration::from_millis(150);
    let agent_task = tokio::spawn(run_once(cfg));

    let (mut sock, _) = relay_listener.accept().await.unwrap();
    let _ = read_frame(&mut sock).await.unwrap().unwrap();
    write_frame(&mut sock, &ack_ok("queued-timeout-test"))
        .await
        .unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 1,
            client_info: None,
        },
    )
    .await
    .unwrap();
    session1_accepted_rx.await.unwrap();
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 2,
            client_info: None,
        },
    )
    .await
    .unwrap();

    // Wait until session 2's marker is actually sent after the writer is
    // blocked on session 1, then pause reading for 350 ms (> 150 ms
    // `backend_write_timeout`, < 5 s `HEARTBEAT_WRITE_TIMEOUT`) so session 2's
    // queued frame expires in `frame_rx` before the shared writer can pop it.
    timeout(Duration::from_secs(5), marker_sent_rx)
        .await
        .expect("session 2 marker must be sent after writer blocks")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(350)).await;

    let mut session2_saw_data = false;
    let session2_close = timeout(Duration::from_secs(5), async {
        loop {
            match read_frame(&mut sock)
                .await
                .expect("shared tunnel must remain valid")
            {
                Some(Frame::Data { session_id: 2, .. }) => {
                    session2_saw_data = true;
                }
                Some(Frame::CloseSession {
                    session_id: 2,
                    reason,
                }) => return reason,
                Some(_) => continue,
                None => panic!("shared tunnel disconnected on queued-frame write timeout"),
            }
        }
    })
    .await
    .expect("session 2 must emit CloseSession after queued-frame timeout");
    assert_eq!(session2_close, CloseReason::BackendGone);
    assert!(
        !session2_saw_data,
        "stale queued Data frame must not be written after backend_write_timeout"
    );

    // Sibling session 3 must still work on the same shared tunnel.
    write_frame(
        &mut sock,
        &Frame::OpenSession {
            session_id: 3,
            client_info: None,
        },
    )
    .await
    .unwrap();
    write_frame(
        &mut sock,
        &Frame::Data {
            session_id: 3,
            payload: b"sibling-after-queued-timeout".to_vec(),
        },
    )
    .await
    .unwrap();

    let echoed = timeout(Duration::from_secs(5), async {
        let mut collected = Vec::new();
        loop {
            match read_frame(&mut sock)
                .await
                .expect("shared tunnel framing must remain valid")
            {
                Some(Frame::Data {
                    session_id: 3,
                    payload,
                }) => {
                    collected.extend_from_slice(&payload);
                    if collected.len() >= b"sibling-after-queued-timeout".len() {
                        return collected;
                    }
                }
                Some(_) => continue,
                None => panic!("agent disconnected unexpectedly"),
            }
        }
    })
    .await
    .expect("sibling session 3 must echo after session 2 queued-frame timeout");
    assert_eq!(echoed, b"sibling-after-queued-timeout");

    drop(sock);
    backend_task.abort();
    let _ = timeout(Duration::from_secs(2), agent_task).await;
}
