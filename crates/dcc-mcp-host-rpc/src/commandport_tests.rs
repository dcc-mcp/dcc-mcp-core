use super::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

// ── parse_endpoint ───────────────────────────────────────────────────

#[test]
fn parse_endpoint_happy_path() {
    let (host, port) = parse_endpoint("commandport://127.0.0.1:6042").unwrap();
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 6042);
}

#[test]
fn parse_endpoint_accepts_case_insensitive_scheme() {
    let (host, port) = parse_endpoint("CommandPort://127.0.0.1:6042").unwrap();
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 6042);
}

#[test]
fn parse_endpoint_accepts_ipv6_bracketed_form_skipped() {
    let result = parse_endpoint("commandport://::1:6042");
    assert!(
        result.is_ok(),
        "loose IPv6 parsing should currently succeed: {result:?}"
    );
}

#[test]
fn parse_endpoint_rejects_wrong_scheme() {
    for bad in ["http://127.0.0.1:6042", "127.0.0.1:6042", "tcp://x:1"] {
        let result = parse_endpoint(bad);
        assert!(
            matches!(result, Err(HostRpcError::TransportError { .. })),
            "wrong scheme should reject: {bad}",
        );
    }
}

#[test]
fn parse_endpoint_rejects_missing_port() {
    let result = parse_endpoint("commandport://127.0.0.1");
    assert!(matches!(result, Err(HostRpcError::TransportError { .. })));
}

#[test]
fn parse_endpoint_rejects_zero_port() {
    let result = parse_endpoint("commandport://127.0.0.1:0");
    assert!(matches!(result, Err(HostRpcError::TransportError { .. })));
}

#[test]
fn parse_endpoint_rejects_oversized_port() {
    let result = parse_endpoint("commandport://127.0.0.1:70000");
    assert!(matches!(result, Err(HostRpcError::TransportError { .. })));
}

#[test]
fn parse_endpoint_rejects_empty_host() {
    let result = parse_endpoint("commandport://:6042");
    assert!(matches!(result, Err(HostRpcError::TransportError { .. })));
}

// ── connect / call roundtrip against a fake commandPort ────────────

async fn spawn_fake_command_port_multi(
    responses: Vec<String>,
    keep_alive: bool,
) -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 0");
    let port = listener.local_addr().expect("local_addr").port();
    let (request_tx, request_rx) = tokio::sync::mpsc::unbounded_channel();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        for response in responses {
            let mut line = String::new();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let _ = request_tx.send(line);
            let payload = format!("{response}\n");
            if write_half.write_all(payload.as_bytes()).await.is_err() {
                return;
            }
            let _ = write_half.flush().await;
        }
        if keep_alive {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });

    (port, request_rx)
}

async fn spawn_fake_command_port(
    response: String,
    keep_alive: bool,
) -> (u16, oneshot::Receiver<String>) {
    let (port, mut requests) =
        spawn_fake_command_port_multi(vec!["None".to_string(), response], keep_alive).await;
    let (tx, rx) = oneshot::channel();

    tokio::spawn(async move {
        let _bootstrap = requests.recv().await;
        if let Some(call_line) = requests.recv().await {
            let _ = tx.send(call_line);
        }
    });

    (port, rx)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_call_close_roundtrip() {
    let (port, request_rx) = spawn_fake_command_port(
        r#"{"success":true,"request_id":"req-test-1","object_name":"pSphere1"}"#.to_string(),
        true,
    )
    .await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");
    assert!(client.is_alive(), "client should be alive after connect");

    let response = client
        .call(
            "maya_primitives__create_sphere",
            serde_json::json!({"radius": 1.0}),
            "req-test-1",
        )
        .await
        .expect("call should succeed against fake server");

    assert_eq!(response["success"], true);
    assert_eq!(response["object_name"], "pSphere1");

    let request_line = request_rx.await.expect("server observed request");
    assert!(request_line.contains("maya_primitives__create_sphere"));
    assert!(request_line.contains("dcc_mcp_maya._sidecar"));
    assert!(request_line.contains("\"radius\":1.0"));

    client.close().await;
    assert!(!client.is_alive(), "client should NOT be alive after close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_response_id_is_rejected_before_the_payload_is_delivered() {
    let (port, _request_rx) = spawn_fake_command_port(
        r#"{"success":true,"request_id":"previous-call","object_name":"pSphere1"}"#.to_string(),
        true,
    )
    .await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let error = client
        .call(
            "maya_primitives__create_sphere",
            serde_json::json!({"radius": 1.0}),
            "current-call",
        )
        .await
        .expect_err("a stale commandPort response must fail closed");

    match error {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("transport desync"), "{message}");
            assert!(message.contains("current-call"), "{message}");
            assert!(message.contains("previous-call"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_then_fast_off_by_one_responses_never_cross_request_boundaries() {
    let (port, _requests) = spawn_fake_command_port_multi(
        vec![
            "None".to_string(),
            r#"{"success":true,"request_id":"previous-call","value":"stale"}"#.to_string(),
            r#"{"success":true,"request_id":"slow-call","value":"slow-result"}"#.to_string(),
        ],
        true,
    )
    .await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let slow_error = client
        .call(
            "maya_scripting__execute_python",
            serde_json::json!({"code": "slow()"}),
            "slow-call",
        )
        .await
        .expect_err("the stale response before a slow result must be rejected");
    let fast_error = client
        .call(
            "maya_scene__get_session_info",
            serde_json::json!({}),
            "fast-call",
        )
        .await
        .expect_err("the slow result must not be delivered to the following fast call");

    for error in [slow_error, fast_error] {
        match error {
            HostRpcError::TransportError { message } => {
                assert!(message.contains("transport desync"), "{message}");
            }
            other => panic!("expected TransportError, got {other:?}"),
        }
    }
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_died_when_connection_closes_during_call() {
    let (port, mut requests) = spawn_fake_command_port_multi(vec!["None".to_string()], false).await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let _bootstrap = requests.recv().await;

    let result = client
        .call(
            "maya_render__playblast",
            serde_json::json!({"width": 1280}),
            "req-host-died",
        )
        .await;

    match result {
        Err(HostRpcError::HostDied {
            last_call_slug,
            last_call_args,
        }) => {
            assert_eq!(last_call_slug.as_deref(), Some("maya_render__playblast"));
            assert_eq!(last_call_args.unwrap()["width"], 1280);
        }
        other => panic!("expected HostDied, got {other:?}"),
    }

    assert!(!client.is_alive());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_response_line_is_a_transport_desync() {
    let (port, _request_rx) = spawn_fake_command_port(String::new(), true).await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");
    let error = client
        .call(
            "maya_scene__set_unit",
            serde_json::json!({"unit": "cm"}),
            "req-null",
        )
        .await
        .expect_err("an uncorrelated empty response must fail closed");
    match error {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("transport desync"), "{message}");
            assert!(message.contains("req-null"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_json_response_surfaces_transport_error() {
    let (port, _request_rx) =
        spawn_fake_command_port("not even close to json".to_string(), true).await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");
    let result = client
        .call("noop", serde_json::Value::Null, "req-bad-json")
        .await;
    match result {
        Err(HostRpcError::TransportError { message }) => {
            assert!(
                message.contains("non-JSON"),
                "transport error should mention non-JSON; got: {message}",
            );
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_times_out_when_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    drop(listener);

    let mut client = CommandPortClient::new();
    let result = client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_millis(250),
        )
        .await;
    assert!(
        matches!(
            result,
            Err(HostRpcError::TransportError { .. }) | Err(HostRpcError::Timeout { .. })
        ),
        "unreachable port should produce TransportError or Timeout, got {result:?}",
    );
}

#[tokio::test]
async fn call_before_connect_is_transport_error() {
    let client = CommandPortClient::new();
    let result = client.call("noop", serde_json::Value::Null, "req").await;
    match result {
        Err(HostRpcError::TransportError { message }) => {
            assert!(message.contains("before connect"));
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

#[test]
fn uri_scheme_is_stable() {
    assert_eq!(URI_SCHEME, "commandport");
    assert_eq!(CommandPortClient::new().uri_scheme(), "commandport");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_ships_bootstrap_as_first_wire_line() {
    let (port, mut requests) = spawn_fake_command_port_multi(vec!["None".to_string()], true).await;

    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect (with bootstrap)");

    let bootstrap_line = requests
        .recv()
        .await
        .expect("bootstrap line should be observed by the server");

    assert!(bootstrap_line.contains("__import__('builtins').exec"));
    assert!(bootstrap_line.contains("<dcc-mcp-sidecar-bootstrap>"));
    assert!(bootstrap_line.contains("dcc_mcp_maya._sidecar"));
    assert!(bootstrap_line.contains("dcc_mcp_maya.sidecar._dispatcher"));

    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_surfaces_bootstrap_traceback_as_transport_error() {
    let (port, _requests) = spawn_fake_command_port_multi(
        vec!["Traceback (most recent call last): SyntaxError: bogus".to_string()],
        true,
    )
    .await;

    let mut client = CommandPortClient::new();
    let result = client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await;

    match result {
        Err(HostRpcError::TransportError { message }) => {
            assert!(message.contains("bootstrap raised"), "{message}");
            assert!(message.contains("Traceback") || message.contains("SyntaxError"));
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bootstrap_payload_is_python_string_literal_safe() {
    let (port, mut requests) = spawn_fake_command_port_multi(vec!["None".to_string()], true).await;
    let mut client = CommandPortClient::new();
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");
    let bootstrap_line = requests.recv().await.expect("bootstrap line");

    let body = bootstrap_line.trim_end_matches('\n');
    assert_eq!(body.matches('\n').count(), 0);
    assert!(body.contains('"'));
    client.close().await;
}

#[test]
fn embedded_bootstrap_source_pins_known_contract() {
    assert!(SIDECAR_BOOTSTRAP_PY.contains("dcc_mcp_maya._sidecar"));
    assert!(SIDECAR_BOOTSTRAP_PY.contains("dcc_mcp_maya.sidecar._dispatcher"));
    assert!(SIDECAR_BOOTSTRAP_PY.contains("_BOOTSTRAP_VERSION"));
    assert!(SIDECAR_BOOTSTRAP_PY.contains("types.ModuleType"));
    assert!(SIDECAR_BOOTSTRAP_PY.contains("sys.modules"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_call_times_out_when_peer_stalls() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let (req_tx, req_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        write_half.write_all(b"None\n").await.unwrap();
        write_half.flush().await.unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let _ = req_tx.send(());
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let mut client = CommandPortClient::new().with_call_timeout(Duration::from_millis(120));
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let started = std::time::Instant::now();
    let err = client
        .call("maya_scene__stall", serde_json::json!({}), "req-stall")
        .await
        .expect_err("stalled call must time out");
    req_rx.await.unwrap();
    assert!(matches!(err, HostRpcError::Timeout {}), "got {err:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!client.is_alive(), "timeout must drop stale connection");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_rejects_oversized_line_without_oom() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        write_half.write_all(b"None\n").await.unwrap();
        write_half.flush().await.unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let flood = vec![b'a'; 2048];
        let _ = write_half.write_all(&flood).await;
        let _ = write_half.flush().await;
    });

    let mut client = CommandPortClient::new().with_max_line_bytes(1024);
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let err = client
        .call("maya_scene__huge", serde_json::json!({}), "req-huge")
        .await
        .expect_err("oversized line must fail");
    assert!(
        matches!(err, HostRpcError::TransportError { ref message } if message.contains("max_line_bytes=1024")),
        "unexpected error: {err:?}"
    );
    assert!(!client.is_alive());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_rejects_oversized_bootstrap_line() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let mut flood = vec![b'x'; 2048];
        flood.push(b'\n');
        let _ = write_half.write_all(&flood).await;
        let _ = write_half.flush().await;
    });

    let mut client = CommandPortClient::new().with_max_line_bytes(1024);
    let err = client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect_err("oversized bootstrap reply must fail");
    assert!(
        matches!(err, HostRpcError::TransportError { ref message } if message.contains("max_line_bytes=1024")),
        "unexpected error: {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_close_aborts_stalled_call_without_deadlock() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let (req_tx, req_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        write_half.write_all(b"None\n").await.unwrap();
        write_half.flush().await.unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let _ = req_tx.send(());
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let mut client = CommandPortClient::new().with_call_timeout(Duration::from_secs(30));
    client
        .connect(
            &format!("commandport://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let client = Arc::new(client);
    let calling = Arc::clone(&client);
    let call_task = tokio::spawn(async move {
        calling
            .call("maya_scene__hang", serde_json::json!({}), "req-hang")
            .await
    });

    req_rx.await.unwrap();

    tokio::time::timeout(Duration::from_millis(200), client.close())
        .await
        .expect("close() must return immediately without waiting on stalled call");
    assert!(!client.is_alive());

    let call_res = tokio::time::timeout(Duration::from_millis(200), call_task)
        .await
        .expect("in-flight call must abort promptly")
        .expect("join ok");
    assert!(
        matches!(call_res, Err(HostRpcError::Cancelled {})),
        "got {call_res:?}"
    );

    let post_close = client
        .call("maya_scene__after", serde_json::json!({}), "req-after")
        .await;
    assert!(matches!(
        post_close,
        Err(HostRpcError::TransportError { .. })
    ));
}
