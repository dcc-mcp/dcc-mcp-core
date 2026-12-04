use super::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

// ── parse_endpoint ───────────────────────────────────────────────────

#[test]
fn parse_endpoint_happy_path() {
    let (host, port) = parse_endpoint("qtserver://127.0.0.1:18765").unwrap();
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 18765);
}

#[test]
fn parse_endpoint_accepts_case_insensitive_scheme() {
    let (host, port) = parse_endpoint("QtServer://127.0.0.1:18765").unwrap();
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 18765);
}

#[test]
fn parse_endpoint_rejects_wrong_scheme() {
    for bad in [
        "commandport://127.0.0.1:1234",
        "http://127.0.0.1:1234",
        "qtserver:/127.0.0.1:1234",
    ] {
        assert!(
            matches!(
                parse_endpoint(bad),
                Err(HostRpcError::TransportError { .. })
            ),
            "wrong scheme should reject: {bad}",
        );
    }
}

#[test]
fn parse_endpoint_rejects_missing_port() {
    assert!(matches!(
        parse_endpoint("qtserver://127.0.0.1"),
        Err(HostRpcError::TransportError { .. }),
    ));
}

#[test]
fn parse_endpoint_rejects_zero_port() {
    assert!(matches!(
        parse_endpoint("qtserver://127.0.0.1:0"),
        Err(HostRpcError::TransportError { .. }),
    ));
}

#[test]
fn parse_endpoint_rejects_oversized_port() {
    assert!(matches!(
        parse_endpoint("qtserver://127.0.0.1:70000"),
        Err(HostRpcError::TransportError { .. }),
    ));
}

#[test]
fn parse_endpoint_rejects_empty_host() {
    assert!(matches!(
        parse_endpoint("qtserver://:18765"),
        Err(HostRpcError::TransportError { .. }),
    ));
}

// ── interpret_envelope ───────────────────────────────────────────────

#[test]
fn interpret_envelope_extracts_result() {
    let env = json!({"id": "req-1", "result": {"value": 42}});
    let value = interpret_envelope(env, "any", "req-1").unwrap();
    assert_eq!(value, json!({"value": 42}));
}

#[test]
fn interpret_envelope_keeps_domain_error_inside_result() {
    let domain_result = json!({
        "success": false,
        "error": "RuntimeError",
        "_meta": {
            "dcc.error": {
                "type": "RuntimeError",
                "message": "host stopped",
            },
        },
    });
    let env = json!({"id": "req-domain-error", "result": domain_result.clone()});

    let value = interpret_envelope(env, "maya_scene__create_sphere", "req-domain-error").unwrap();

    assert_eq!(value, domain_result);
}

#[test]
fn interpret_envelope_maps_dispatcher_error_to_transport_error() {
    let env = json!({
        "id": "req-2",
        "error": {"code": "handler-exception", "message": "BoomError: blew up"},
    });
    let err = interpret_envelope(env, "maya_scene__crash", "req-2").unwrap_err();
    match err {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("handler-exception"), "{message}");
            assert!(message.contains("BoomError"), "{message}");
            assert!(message.contains("maya_scene__crash"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

#[test]
fn interpret_envelope_rejects_malformed_envelope() {
    let env = json!({"id": "req-3"});
    let err = interpret_envelope(env, "any", "req-3").unwrap_err();
    assert!(matches!(err, HostRpcError::TransportError { .. }));
}

#[test]
fn interpret_envelope_rejects_a_stale_response_id() {
    let env = json!({"id": "previous-call", "result": {"value": 42}});
    let err = interpret_envelope(env, "maya_scene__create_sphere", "current-call").unwrap_err();
    match err {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("transport desync"), "{message}");
            assert!(message.contains("current-call"), "{message}");
            assert!(message.contains("previous-call"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

// ── connect / call roundtrip against a fake Qt server ────────────────

type Handler = Box<dyn Fn(Value) -> Value + Send + Sync>;

async fn spawn_fake_qt_server(handlers: std::collections::HashMap<&'static str, Handler>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let handlers = Arc::new(handlers);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let handlers = Arc::clone(&handlers);
            tokio::spawn(async move {
                let (read_half, mut write_half) = stream.split();
                let mut reader = BufReader::new(read_half);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {}
                    }
                    let request: Value = match serde_json::from_str(line.trim_end()) {
                        Ok(v) => v,
                        Err(_) => return,
                    };
                    let id = request.get("id").cloned().unwrap_or(Value::Null);
                    let method = request
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let params = request.get("params").cloned().unwrap_or(Value::Null);
                    let envelope = if let Some(handler) = handlers.get(method.as_str()) {
                        let result = handler(params);
                        json!({"id": id, "result": result})
                    } else {
                        json!({
                            "id": id,
                            "error": {
                                "code": "unknown-method",
                                "message": format!("unknown method {method:?}"),
                            },
                        })
                    };
                    let mut out = serde_json::to_vec(&envelope).expect("serialise envelope");
                    out.push(b'\n');
                    if write_half.write_all(&out).await.is_err() {
                        return;
                    }
                    let _ = write_half.flush().await;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn connect_and_call_dispatch_roundtrip() {
    let mut handlers = std::collections::HashMap::<&'static str, Handler>::new();
    handlers.insert(
        "dispatch",
        Box::new(|params: Value| {
            json!({
                "echo_action": params.get("action").cloned(),
                "echo_args": params.get("args").cloned(),
                "echo_request_id": params.get("request_id").cloned(),
            })
        }),
    );
    let port = spawn_fake_qt_server(handlers).await;

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let result = client
        .call("maya_scene__list", json!({"limit": 10}), "req-1")
        .await
        .expect("call");
    assert_eq!(
        result.get("echo_action"),
        Some(&Value::String("maya_scene__list".into()))
    );
    assert_eq!(result.get("echo_args"), Some(&json!({"limit": 10})));
    assert_eq!(
        result.get("echo_request_id"),
        Some(&Value::String("req-1".into()))
    );
}

#[tokio::test]
async fn call_surfaces_dispatcher_error_as_transport_error() {
    let handlers = std::collections::HashMap::<&'static str, Handler>::new();
    let port = spawn_fake_qt_server(handlers).await;

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let err = client
        .call("maya_anything", json!({}), "req-2")
        .await
        .expect_err("must surface unknown-method as transport error");
    match err {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("unknown-method"), "{message}");
            assert!(message.contains("maya_anything"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

#[tokio::test]
async fn call_skips_late_response_of_an_abandoned_call() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let request: Value = serde_json::from_str(line.trim_end()).expect("request json");
            let delay = request
                .pointer("/params/args/delay_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let action = request
                .pointer("/params/action")
                .cloned()
                .unwrap_or(Value::Null);
            let mut reply = serde_json::to_vec(&json!({
                "id": request.get("id").cloned().unwrap_or(Value::Null),
                "result": {"action": action},
            }))
            .expect("encode");
            reply.push(b'\n');
            if write_half.write_all(&reply).await.is_err() {
                return;
            }
        }
    });

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let abandoned = tokio::time::timeout(
        Duration::from_millis(50),
        client.call(
            "photoshop_slow_export",
            json!({"delay_ms": 300}),
            "req-slow",
        ),
    )
    .await;
    assert!(
        abandoned.is_err(),
        "slow call must time out on the caller side"
    );

    for (action, id) in [
        ("maya_scene__info", "req-next"),
        ("zbrush_tool__list", "req-after"),
    ] {
        let result = client
            .call(action, json!({}), id)
            .await
            .unwrap_or_else(|e| panic!("{id} must get its own response, got {e:?}"));
        assert_eq!(result, json!({"action": action}));
    }
}

#[tokio::test]
async fn call_times_out_and_releases_lock_when_peer_goes_silent_after_a_stale_response() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        if reader.read_line(&mut line).await.is_err() {
            return;
        }
        line.clear();
        if reader.read_line(&mut line).await.is_err() {
            return;
        }
        let _ = write_half
            .write_all(
                br#"{"jsonrpc":"2.0","id":"req-slow","result":{"marker":"ALPHA"}}
"#,
            )
            .await;
        let _ = write_half.flush().await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    });

    let mut client = QtServerClient::new().with_call_timeout(Duration::from_millis(250));
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let abandoned = tokio::time::timeout(
        Duration::from_millis(40),
        client.call("photoshop_slow_export", json!({}), "req-slow"),
    )
    .await;
    assert!(abandoned.is_err());

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        client.call("maya_scene__info", json!({}), "req-fast"),
    )
    .await
    .expect("call must finish within the read deadline, not hang");
    assert!(
        matches!(result, Err(HostRpcError::Timeout { .. })),
        "expected a timeout after stale-then-silence, got {result:?}"
    );

    tokio::time::timeout(Duration::from_secs(1), client.close())
        .await
        .expect("close() must return promptly");
}

#[tokio::test]
async fn call_reconnects_after_read_timeout_and_the_next_call_succeeds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let mut connection_index = 0u32;
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            connection_index += 1;
            let index = connection_index;
            tokio::spawn(async move {
                let (read_half, mut write_half) = stream.split();
                let mut reader = BufReader::new(read_half);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {}
                    }
                    if index == 1 {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        return;
                    }
                    let request: Value =
                        serde_json::from_str(line.trim_end()).expect("request json");
                    let id = request.get("id").cloned().unwrap_or(Value::Null);
                    let action = request
                        .pointer("/params/action")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let mut reply = serde_json::to_vec(&json!({
                        "id": id,
                        "result": {"action": action},
                    }))
                    .expect("encode");
                    reply.push(b'\n');
                    if write_half.write_all(&reply).await.is_err() {
                        return;
                    }
                    let _ = write_half.flush().await;
                }
            });
        }
    });

    let mut client = QtServerClient::new().with_call_timeout(Duration::from_millis(250));
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let first = client
        .call("maya_scene__slow", json!({}), "req-timeout")
        .await;
    assert!(matches!(first, Err(HostRpcError::Timeout { .. })));

    assert!(
        client.is_alive(),
        "invalidated-but-recoverable connection must not look permanently dead"
    );

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        client.call("maya_scene__info", json!({}), "req-after-timeout"),
    )
    .await
    .expect("second call must finish, not hang")
    .expect("second call must succeed after the reconnect");
    assert_eq!(result, json!({"action": "maya_scene__info"}));
}

#[tokio::test]
async fn host_died_when_peer_closes_during_call() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        drop(stream);
    });

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    tokio::time::sleep(Duration::from_millis(50)).await;

    let err = client
        .call("any_action", json!({}), "req-3")
        .await
        .expect_err("call must fail when peer is gone");
    assert!(
        matches!(err, HostRpcError::HostDied { .. }),
        "expected HostDied, got {err:?}",
    );
}

#[tokio::test]
async fn close_clears_reconnect_target_and_aborts_stalled_call_without_deadlock() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let (req_tx, req_rx) = tokio::sync::oneshot::channel::<()>();

    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, _write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let _ = req_tx.send(());
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let mut client = QtServerClient::new().with_call_timeout(Duration::from_secs(30));
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");

    let client = Arc::new(client);
    let calling = Arc::clone(&client);
    let call_task = tokio::spawn(async move {
        calling
            .call("maya_scene__info", json!({}), "req-close-race")
            .await
    });

    req_rx.await.unwrap();

    tokio::time::timeout(Duration::from_millis(200), client.close())
        .await
        .expect("close() must return promptly while call() is stalled");
    assert!(!client.is_alive());
    assert!(client.reconnect_target.lock().unwrap().is_none());

    let call_result = tokio::time::timeout(Duration::from_millis(200), call_task)
        .await
        .expect("stalled call must abort promptly")
        .expect("call task join");
    assert!(
        matches!(call_result, Err(HostRpcError::Cancelled {})),
        "stalled call must abort with Cancelled, got {call_result:?}"
    );

    let post_close = client
        .call("maya_scene__after", json!({}), "req-after-close")
        .await
        .expect_err("call after close must fail without reconnecting");
    assert!(matches!(post_close, HostRpcError::TransportError { .. }));
    assert!(client.reconnect_target.lock().unwrap().is_none());
}

#[tokio::test]
async fn close_drops_socket_and_blocks_further_calls() {
    let mut handlers = std::collections::HashMap::<&'static str, Handler>::new();
    handlers.insert("dispatch", Box::new(|_| json!({"ok": true})));
    let port = spawn_fake_qt_server(handlers).await;

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(5),
        )
        .await
        .expect("connect");
    client.close().await;
    assert!(!client.is_alive());

    let err = client
        .call("anything", json!({}), "req-after-close")
        .await
        .expect_err("call after close must fail");
    assert!(matches!(err, HostRpcError::TransportError { .. }));
}

#[tokio::test]
async fn connect_timeout_is_honoured() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    drop(listener);

    let mut client = QtServerClient::new();
    let result = client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_millis(100),
        )
        .await;
    assert!(
        matches!(
            result,
            Err(HostRpcError::TransportError { .. }) | Err(HostRpcError::Timeout { .. }),
        ),
        "expected transport-error or timeout, got {result:?}",
    );
}

#[tokio::test]
async fn qtserver_call_with_timeout_is_configurable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, _write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        let _ = reader.read_line(&mut line).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let mut client = QtServerClient::new();
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let started = std::time::Instant::now();
    let err = client
        .call_with_timeout(
            "houdini_scene__cook",
            json!({}),
            "req-per-call-timeout",
            Duration::from_millis(100),
        )
        .await
        .expect_err("call_with_timeout must time out");
    assert!(matches!(err, HostRpcError::Timeout {}));
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(client.state.lock().await.is_none());
}

#[tokio::test]
async fn qtserver_rejects_oversized_line_without_oom() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let flood = vec![b'z'; 2048];
        let _ = write_half.write_all(&flood).await;
        let _ = write_half.flush().await;
    });

    let mut client = QtServerClient::new().with_max_line_bytes(1024);
    client
        .connect(
            &format!("qtserver://127.0.0.1:{port}"),
            Duration::from_secs(2),
        )
        .await
        .expect("connect");

    let err = client
        .call("blender_mesh__export", json!({}), "req-oversized")
        .await
        .expect_err("oversized line must fail");
    assert!(
        matches!(err, HostRpcError::TransportError { ref message } if message.contains("max_line_bytes=1024")),
        "unexpected error: {err:?}"
    );
    assert!(client.state.lock().await.is_none());
}

#[test]
fn bootstrap_command_line_inlines_dispatcher_and_bootstrap_sources() {
    let line = build_bootstrap_command_line(0);
    assert!(line.contains("__import__('builtins').exec"));
    assert!(line.contains("compile"));
    assert!(line.contains("QtCommandServer"));
    assert!(line.contains("_install_result"));
    assert!(line.contains("_REQUESTED_PORT = 0"));
}

#[test]
fn bootstrap_command_line_propagates_requested_port() {
    let line = build_bootstrap_command_line(12345);
    assert!(line.contains("_REQUESTED_PORT = 12345"));
}

#[test]
fn start_command_line_targets_dispatcher_module() {
    let line = build_start_command_line(0);
    assert!(line.contains("_dcc_qt_dispatcher"));
    assert!(line.contains("start_qt_server"));
    assert!(line.contains("port=0"));
    assert!(line.contains("__import__('json').dumps"));
}

#[test]
fn parse_start_reply_unquotes_and_extracts_endpoint() {
    let reply = "'{\"host\": \"127.0.0.1\", \"port\": 18765, \"qt_binding\": \"PySide6\"}'";
    let uri = parse_start_reply(reply).unwrap();
    assert_eq!(uri, "qtserver://127.0.0.1:18765");
}

#[test]
fn parse_start_reply_accepts_raw_json() {
    let reply = "{\"host\": \"127.0.0.1\", \"port\": 9999}";
    let uri = parse_start_reply(reply).unwrap();
    assert_eq!(uri, "qtserver://127.0.0.1:9999");
}

#[test]
fn parse_start_reply_rejects_missing_fields() {
    for bad in [
        "{\"port\": 1234}",
        "{\"host\": \"localhost\"}",
        "{\"host\": \"x\", \"port\": 0}",
        "{\"host\": \"x\", \"port\": 70000}",
        "not json",
    ] {
        assert!(
            parse_start_reply(bad).is_err(),
            "should reject reply {bad:?}",
        );
    }
}
