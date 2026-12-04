use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;

async fn spawn_fake_ws_server(response: Value) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let request = ws.next().await.unwrap().unwrap();
        let text = request.into_text().unwrap();
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(body["jsonrpc"], "2.0");
        assert_eq!(body["method"], DISPATCH_METHOD);
        assert_eq!(body["params"]["action"], "photoshop_layers__list");
        ws.send(Message::Text(response.to_string().into()))
            .await
            .unwrap();
    });
    format!("ws://{addr}")
}

#[tokio::test]
async fn websocket_dispatch_roundtrip_returns_result() {
    let endpoint = spawn_fake_ws_server(json!({
        "jsonrpc": "2.0",
        "id": "req-1",
        "result": {"success": true, "layers": []}
    }))
    .await;
    let mut client = WebSocketHostRpcClient::new();
    client
        .connect(&endpoint, Duration::from_secs(2))
        .await
        .unwrap();

    let result = client
        .call("photoshop_layers__list", json!({}), "req-1")
        .await
        .unwrap();
    assert_eq!(result["success"], true);
    assert_eq!(result["layers"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn websocket_jsonrpc_error_maps_to_backend_error() {
    let endpoint = spawn_fake_ws_server(json!({
        "jsonrpc": "2.0",
        "id": "req-1",
        "error": {"code": -32000, "message": "Photoshop failed"}
    }))
    .await;
    let mut client = WebSocketHostRpcClient::new();
    client
        .connect(&endpoint, Duration::from_secs(2))
        .await
        .unwrap();

    let err = client
        .call("photoshop_layers__list", json!({}), "req-1")
        .await
        .unwrap_err();
    match err {
        HostRpcError::BackendError { envelope } => {
            assert_eq!(envelope["action"], "photoshop_layers__list");
            assert_eq!(envelope["error"]["message"], "Photoshop failed");
        }
        other => panic!("expected BackendError, got {other:?}"),
    }
}

#[tokio::test]
async fn websocket_v1_handshake_stores_instance_metadata() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let request = ws.next().await.unwrap().unwrap();
        let message: BridgeMessage = serde_json::from_str(&request.into_text().unwrap()).unwrap();
        assert!(matches!(message, BridgeMessage::Hello(_)));
        ws.send(Message::Text(
            serde_json::to_string(&BridgeMessage::HelloAck(BridgeHelloAck {
                protocol_version: Some(BRIDGE_PROTOCOL_VERSION.to_string()),
                server: "roblox-studio-mcp".to_string(),
                version: "0.1.0".to_string(),
                session_id: "session-1".to_string(),
                instance_id: Some("studio-1".to_string()),
                peer_id: Some("plugin".to_string()),
                capabilities: serde_json::Map::new(),
                ready: true,
                metadata: serde_json::Map::new(),
            }))
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    });

    let mut client = WebSocketHostRpcClient::new();
    client
        .connect(&format!("ws://{addr}"), Duration::from_secs(2))
        .await
        .unwrap();
    let ack = client
        .handshake(
            BridgeHello {
                protocol_version: None,
                client: "roblox-studio-plugin".to_string(),
                version: "0.1.0".to_string(),
                dcc_version: Some("0.632".to_string()),
                instance_id: Some("studio-1".to_string()),
                peer_id: Some("plugin".to_string()),
                host_name: Some("Roblox Studio".to_string()),
                host_version: Some("0.632".to_string()),
                document: Some("place-1".to_string()),
                project: Some("experience-1".to_string()),
                data_model: Some("DataModel".to_string()),
                capabilities: serde_json::Map::new(),
                metadata: serde_json::Map::new(),
            },
            Duration::from_secs(2),
        )
        .await
        .unwrap();
    assert_eq!(ack.instance_id.as_deref(), Some("studio-1"));
    assert!(client.hello_ack().await.unwrap().ready);
}

#[tokio::test]
async fn websocket_dispatch_skips_event_frames() {
    let endpoint = {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = accept_async(stream).await.unwrap();
            let _ = ws.next().await.unwrap().unwrap();
            ws.send(Message::Text(
                serde_json::to_string(&BridgeMessage::Event(BridgeEvent {
                    event: "studio.changed".to_string(),
                    data: Some(json!({"place": "place-1"})),
                }))
                .unwrap()
                .into(),
            ))
            .await
            .unwrap();
            ws.send(Message::Text(
                json!({
                    "jsonrpc": "2.0",
                    "id": "req-1",
                    "result": {"success": true}
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
        });
        format!("ws://{addr}")
    };

    let mut client = WebSocketHostRpcClient::new();
    client
        .connect(&endpoint, Duration::from_secs(2))
        .await
        .unwrap();
    let mut events = client.subscribe_events();
    let result = client
        .call("roblox.get_studio_state", json!({}), "req-1")
        .await
        .unwrap();
    assert_eq!(result["success"], true);
    let event = events.recv().await.unwrap();
    assert_eq!(event.event, "studio.changed");
}

#[test]
fn websocket_response_without_id_is_a_transport_desync() {
    let error = interpret_envelope(
        json!({"jsonrpc": "2.0", "result": {"success": true}}),
        "photoshop_layers__list",
        "req-current",
    )
    .unwrap_err();

    match error {
        HostRpcError::TransportError { message } => {
            assert!(message.contains("transport desync"), "{message}");
            assert!(message.contains("req-current"), "{message}");
        }
        other => panic!("expected TransportError, got {other:?}"),
    }
}

#[test]
fn parse_endpoint_accepts_ws_and_rejects_wrong_scheme() {
    parse_endpoint("ws://127.0.0.1:9001", WS_SCHEME).unwrap();
    let err = parse_endpoint("http://127.0.0.1:9001", WS_SCHEME).unwrap_err();
    assert!(matches!(err, HostRpcError::TransportError { .. }));
}

#[tokio::test]
async fn websocket_call_times_out_on_silent_peer_and_event_flood() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let _ = ws.next().await.unwrap().unwrap();
        loop {
            let ev = serde_json::to_string(&BridgeMessage::Event(BridgeEvent {
                event: "photoshop.progress".to_string(),
                data: Some(json!({"pct": 50})),
            }))
            .unwrap();
            if ws.send(Message::Text(ev.into())).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    let mut client = WebSocketHostRpcClient::new().with_call_timeout(Duration::from_millis(120));
    client
        .connect(&format!("ws://{addr}"), Duration::from_secs(2))
        .await
        .unwrap();

    let started = std::time::Instant::now();
    let err = client
        .call("photoshop_export__psd", json!({}), "req-flood")
        .await
        .expect_err("endless event flood must time out");
    assert!(matches!(err, HostRpcError::Timeout {}), "got {err:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!client.is_alive(), "timeout must drop stale WS connection");
}

#[tokio::test]
async fn websocket_rejects_oversized_frame_and_message() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let _ = ws.next().await.unwrap().unwrap();
        let big = "a".repeat(2048);
        let _ = ws
            .send(Message::Text(
                json!({
                    "jsonrpc": "2.0",
                    "id": "req-big",
                    "result": {"payload": big}
                })
                .to_string()
                .into(),
            ))
            .await;
    });

    let mut client = WebSocketHostRpcClient::new()
        .with_max_ws_message_bytes(1024)
        .with_max_ws_frame_bytes(512);
    client
        .connect(&format!("ws://{addr}"), Duration::from_secs(2))
        .await
        .unwrap();

    let err = client
        .call("figma_canvas__export", json!({}), "req-big")
        .await
        .expect_err("oversized WS frame/message must fail");
    assert!(
        matches!(err, HostRpcError::TransportError { .. }),
        "unexpected error: {err:?}"
    );
    assert!(!client.is_alive());
}

#[tokio::test]
async fn websocket_close_aborts_stalled_call_without_deadlock() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (req_tx, req_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let _ = ws.next().await.unwrap().unwrap();
        let _ = req_tx.send(());
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let mut client = WebSocketHostRpcClient::new().with_call_timeout(Duration::from_secs(30));
    client
        .connect(&format!("ws://{addr}"), Duration::from_secs(2))
        .await
        .unwrap();

    let client = Arc::new(client);
    let calling = Arc::clone(&client);
    let call_task = tokio::spawn(async move {
        calling
            .call("photoshop_layers__flatten", json!({}), "req-stall")
            .await
    });

    req_rx.await.unwrap();

    tokio::time::timeout(Duration::from_millis(200), client.close())
        .await
        .expect("close() must return immediately while call() is stalled");
    assert!(!client.is_alive());

    let call_res = tokio::time::timeout(Duration::from_millis(200), call_task)
        .await
        .expect("stalled call must abort promptly")
        .expect("join ok");
    assert!(
        matches!(call_res, Err(HostRpcError::Cancelled {})),
        "got {call_res:?}"
    );

    let post_close = client
        .call("photoshop_layers__list", json!({}), "req-after")
        .await
        .expect_err("call after close must fail");
    assert!(matches!(post_close, HostRpcError::TransportError { .. }));
}

#[tokio::test]
async fn websocket_handshake_oversized_frame_drops_connection() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();
        let _ = ws.next().await.unwrap().unwrap();
        let big = "x".repeat(2048);
        let _ = ws.send(Message::Text(big.into())).await;
    });

    let mut client = WebSocketHostRpcClient::new()
        .with_max_ws_message_bytes(512)
        .with_max_ws_frame_bytes(512);
    client
        .connect(&format!("ws://{addr}"), Duration::from_secs(2))
        .await
        .unwrap();
    assert!(client.is_alive());

    let err = client
        .handshake(
            BridgeHello {
                protocol_version: None,
                client: "photoshop-uxp".to_string(),
                version: "1.0.0".to_string(),
                dcc_version: None,
                instance_id: Some("ps-1".to_string()),
                peer_id: Some("plugin".to_string()),
                host_name: Some("Adobe Photoshop".to_string()),
                host_version: None,
                document: None,
                project: None,
                data_model: None,
                capabilities: serde_json::Map::new(),
                metadata: serde_json::Map::new(),
            },
            Duration::from_secs(2),
        )
        .await
        .expect_err("oversized handshake frame must fail");
    assert!(
        matches!(err, HostRpcError::TransportError { .. }),
        "expected TransportError, got {err:?}"
    );
    assert!(
        !client.is_alive(),
        "failed handshake must drop broken WebSocket connection from state"
    );
}
