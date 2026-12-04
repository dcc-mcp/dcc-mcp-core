//! `WebSocketHostRpcClient` — `HostRpcClient` over JSON-RPC 2.0 WebSocket.
//!
//! This transport is for bridge-style DCC plug-ins that cannot host
//! Python directly (e.g. Photoshop UXP, Roblox Studio, Figma).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use dcc_mcp_protocols::bridge::{
    BRIDGE_PROTOCOL_VERSION, BridgeEvent, BridgeHeartbeat, BridgeHello, BridgeHelloAck,
    BridgeMessage,
};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, broadcast, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use crate::common::{HostRpcConfig, wait_until_closed};
use crate::{HostRpcClient, HostRpcError};

/// URI scheme for plain WebSocket bridge endpoints.
pub const WS_SCHEME: &str = "ws";

/// URI scheme for TLS WebSocket bridge endpoints.
pub const WSS_SCHEME: &str = "wss";

/// JSON-RPC method the host plug-in must expose.
pub const DISPATCH_METHOD: &str = "dispatch";

/// `HostRpcClient` over JSON-RPC 2.0 WebSocket.
#[derive(Debug)]
pub struct WebSocketHostRpcClient {
    scheme: &'static str,
    state: Arc<Mutex<Option<Connection>>>,
    hello_ack: Arc<Mutex<Option<BridgeHelloAck>>>,
    events: broadcast::Sender<BridgeEvent>,
    config: HostRpcConfig,
    closed: Arc<AtomicBool>,
    close_tx: std::sync::Mutex<watch::Sender<bool>>,
}

#[derive(Debug)]
struct Connection {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

#[derive(Serialize)]
struct WireRequest<'a> {
    jsonrpc: &'static str,
    id: &'a str,
    method: &'a str,
    params: Value,
}

impl WebSocketHostRpcClient {
    /// Construct a disconnected `ws://` client with default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::with_scheme(WS_SCHEME)
    }

    /// Construct a disconnected client for a specific WebSocket scheme.
    #[must_use]
    pub fn with_scheme(scheme: &'static str) -> Self {
        Self::with_scheme_and_config(scheme, HostRpcConfig::default())
    }

    /// Construct a disconnected `ws://` client with explicit configuration.
    #[must_use]
    pub fn with_config(config: HostRpcConfig) -> Self {
        Self::with_scheme_and_config(WS_SCHEME, config)
    }

    /// Construct a disconnected client for a specific WebSocket scheme and configuration.
    #[must_use]
    pub fn with_scheme_and_config(scheme: &'static str, config: HostRpcConfig) -> Self {
        let (close_tx, _) = watch::channel(false);
        Self {
            scheme,
            state: Arc::new(Mutex::new(None)),
            hello_ack: Arc::new(Mutex::new(None)),
            events: broadcast::channel(64).0,
            config,
            closed: Arc::new(AtomicBool::new(false)),
            close_tx: std::sync::Mutex::new(close_tx),
        }
    }

    /// Override the per-call timeout.
    #[must_use]
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.config.call_timeout = timeout;
        self
    }

    /// Override the maximum WebSocket message size in bytes.
    #[must_use]
    pub fn with_max_ws_message_bytes(mut self, max_bytes: usize) -> Self {
        self.config.max_ws_message_bytes = max_bytes;
        self
    }

    /// Override the maximum WebSocket frame size in bytes.
    #[must_use]
    pub fn with_max_ws_frame_bytes(mut self, max_bytes: usize) -> Self {
        self.config.max_ws_frame_bytes = max_bytes;
        self
    }

    fn subscribe_close(&self) -> watch::Receiver<bool> {
        self.close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscribe()
    }

    /// Subscribe to asynchronous events emitted by the host plugin.
    #[must_use]
    pub fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> {
        self.events.subscribe()
    }

    /// Return the most recent server handshake acknowledgement.
    pub async fn hello_ack(&self) -> Option<BridgeHelloAck> {
        self.hello_ack.lock().await.clone()
    }

    /// Negotiate the structured plugin bridge protocol after connecting.
    pub async fn handshake(
        &self,
        mut hello: BridgeHello,
        timeout: Duration,
    ) -> Result<BridgeHelloAck, HostRpcError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(HostRpcError::transport(
                "WebSocketHostRpcClient::handshake after close",
            ));
        }
        if hello.protocol_version.is_none() {
            hello.protocol_version = Some(BRIDGE_PROTOCOL_VERSION.to_string());
        }
        let text = serde_json::to_string(&BridgeMessage::Hello(hello))
            .map_err(|e| HostRpcError::transport(format!("encode websocket hello: {e}")))?;

        let deadline = tokio::time::Instant::now() + timeout;
        let mut close_rx = self.subscribe_close();

        let mut guard = tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => return Err(HostRpcError::Cancelled {}),
            res = tokio::time::timeout_at(deadline, self.state.lock()) => {
                res.map_err(|_| HostRpcError::Timeout {})?
            }
        };
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
            return Err(HostRpcError::transport(
                "WebSocketHostRpcClient::handshake after close",
            ));
        }

        let ack = tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => {
                *guard = None;
                return Err(HostRpcError::Cancelled {});
            }
            res = tokio::time::timeout_at(deadline, async {
                let conn = guard.as_mut().ok_or_else(|| {
                    HostRpcError::transport("WebSocketHostRpcClient::handshake before connect")
                })?;
                conn.stream
                    .send(Message::Text(text.into()))
                    .await
                    .map_err(|e| HostRpcError::transport(format!("websocket hello: {e}")))?;

                loop {
                    let Some(message) = conn.stream.next().await else {
                        return Err(HostRpcError::host_died_idle());
                    };
                    let message = message.map_err(|e| {
                        HostRpcError::transport(format!("websocket handshake read: {e}"))
                    })?;
                    match message {
                        Message::Text(text) => {
                            let parsed: BridgeMessage = serde_json::from_str(&text).map_err(|e| {
                                HostRpcError::transport(format!(
                                    "websocket handshake returned invalid bridge message: {e}"
                                ))
                            })?;
                            match parsed {
                                BridgeMessage::HelloAck(ack) => break Ok(ack),
                                BridgeMessage::Event(event) => {
                                    let _ = self.events.send(event);
                                }
                                BridgeMessage::Heartbeat(BridgeHeartbeat { .. }) => {}
                                other => {
                                    break Err(HostRpcError::transport(format!(
                                        "unexpected websocket handshake message: {other:?}"
                                    )));
                                }
                            }
                        }
                        Message::Ping(payload) => {
                            conn.stream
                                .send(Message::Pong(payload))
                                .await
                                .map_err(|e| {
                                    HostRpcError::transport(format!(
                                        "websocket handshake pong: {e}"
                                    ))
                                })?;
                        }
                        Message::Close(_) => break Err(HostRpcError::host_died_idle()),
                        Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
                    }
                }
            }) => match res {
                Ok(Ok(ack)) => ack,
                Ok(Err(err)) => {
                    *guard = None;
                    return Err(err);
                }
                Err(_) => {
                    *guard = None;
                    return Err(HostRpcError::Timeout {});
                }
            }
        };

        drop(guard);
        *self.hello_ack.lock().await = Some(ack.clone());
        Ok(ack)
    }

    async fn call_inner(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        trace_context: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, HostRpcError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(HostRpcError::transport(
                "WebSocketHostRpcClient::call after close",
            ));
        }

        let mut params = json!({
            "action": action,
            "args": args,
            "request_id": request_id,
        });
        if let Some(trace_context) = trace_context {
            params["trace_context"] = trace_context;
        }
        let request = WireRequest {
            jsonrpc: "2.0",
            id: request_id,
            method: DISPATCH_METHOD,
            params,
        };
        let text = serde_json::to_string(&request)
            .map_err(|e| HostRpcError::transport(format!("encode websocket frame: {e}")))?;

        let deadline = tokio::time::Instant::now() + timeout;
        let mut close_rx = self.subscribe_close();

        let mut guard = tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => return Err(HostRpcError::Cancelled {}),
            res = tokio::time::timeout_at(deadline, self.state.lock()) => {
                res.map_err(|_| HostRpcError::Timeout {})?
            }
        };
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
            return Err(HostRpcError::transport(
                "WebSocketHostRpcClient::call after close",
            ));
        }

        tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => {
                *guard = None;
                Err(HostRpcError::Cancelled {})
            }
            res = tokio::time::timeout_at(deadline, async {
                let conn = guard.as_mut().ok_or_else(|| {
                    HostRpcError::transport("WebSocketHostRpcClient::call before connect")
                })?;

                if let Err(_e) = conn.stream.send(Message::Text(text.into())).await {
                    return Err(HostRpcError::host_died(action, Some(args.clone())));
                }

                loop {
                    let Some(message) = conn.stream.next().await else {
                        return Err(HostRpcError::host_died(action, Some(args.clone())));
                    };
                    let message = message.map_err(|e| {
                        HostRpcError::transport(format!("websocket read: {e}"))
                    })?;

                    match message {
                        Message::Text(text) => {
                            let envelope: Value = serde_json::from_str(&text).map_err(|e| {
                                HostRpcError::transport(format!(
                                    "websocket returned non-JSON text ({e}); raw: {text:?}",
                                ))
                            })?;
                            if consume_async_bridge_message(&envelope, &self.events) {
                                continue;
                            }
                            return interpret_envelope(envelope, action, request_id);
                        }
                        Message::Binary(bytes) => {
                            let envelope: Value = serde_json::from_slice(&bytes).map_err(|e| {
                                HostRpcError::transport(format!(
                                    "websocket returned non-JSON binary frame ({e})",
                                ))
                            })?;
                            if consume_async_bridge_message(&envelope, &self.events) {
                                continue;
                            }
                            return interpret_envelope(envelope, action, request_id);
                        }
                        Message::Ping(payload) => {
                            if let Err(e) = conn.stream.send(Message::Pong(payload)).await {
                                return Err(HostRpcError::transport(format!(
                                    "websocket pong: {e}"
                                )));
                            }
                        }
                        Message::Pong(_) => {}
                        Message::Close(_) => {
                            return Err(HostRpcError::host_died(action, Some(args.clone())));
                        }
                        Message::Frame(_) => {}
                    }
                }
            }) => match res {
                Ok(Ok(val)) => Ok(val),
                Ok(Err(err)) => {
                    if should_drop_connection(&err) {
                        *guard = None;
                    }
                    Err(err)
                }
                Err(_elapsed) => {
                    *guard = None;
                    Err(HostRpcError::Timeout {})
                }
            }
        }
    }
}

impl Default for WebSocketHostRpcClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HostRpcClient for WebSocketHostRpcClient {
    fn uri_scheme(&self) -> &'static str {
        self.scheme
    }

    async fn connect(&mut self, endpoint: &str, timeout: Duration) -> Result<(), HostRpcError> {
        parse_endpoint(endpoint, self.scheme)?;
        let ws_config = WebSocketConfig::default()
            .max_message_size(Some(self.config.max_ws_message_bytes))
            .max_frame_size(Some(self.config.max_ws_frame_bytes));
        let (stream, _) = tokio::time::timeout(
            timeout,
            connect_async_with_config(endpoint, Some(ws_config), true),
        )
        .await
        .map_err(|_| HostRpcError::Timeout {})?
        .map_err(|e| HostRpcError::transport(format!("websocket connect {endpoint}: {e}")))?;

        self.closed.store(false, Ordering::SeqCst);
        self.close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_replace(false);
        *self.hello_ack.lock().await = None;
        *self.state.lock().await = Some(Connection { stream });
        Ok(())
    }

    async fn call(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
    ) -> Result<Value, HostRpcError> {
        self.call_inner(action, args, request_id, None, self.config.call_timeout)
            .await
    }

    async fn call_with_timeout(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, HostRpcError> {
        self.call_inner(action, args, request_id, None, timeout)
            .await
    }

    async fn call_with_trace_context(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        trace_context: Option<Value>,
    ) -> Result<Value, HostRpcError> {
        self.call_inner(
            action,
            args,
            request_id,
            trace_context,
            self.config.call_timeout,
        )
        .await
    }

    fn is_alive(&self) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        match self.state.try_lock() {
            Ok(guard) => guard.is_some(),
            Err(_) => true,
        }
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self
            .close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(true);
        let conn = if let Ok(mut guard) = self.state.try_lock() {
            guard.take()
        } else {
            None
        };
        if let Some(mut conn) = conn {
            let _ = tokio::time::timeout(Duration::from_millis(250), conn.stream.close(None)).await;
        }
    }
}

fn should_drop_connection(err: &HostRpcError) -> bool {
    match err {
        HostRpcError::HostDied { .. } | HostRpcError::Timeout {} | HostRpcError::Cancelled {} => {
            true
        }
        HostRpcError::TransportError { message } => {
            message.starts_with("websocket read:") || message.starts_with("websocket pong:")
        }
        HostRpcError::BackendError { .. } => false,
    }
}

/// Validate a WebSocket endpoint URI enough for actionable diagnostics.
pub fn parse_endpoint(endpoint: &str, expected_scheme: &str) -> Result<(), HostRpcError> {
    let prefix = format!("{expected_scheme}://");
    if !endpoint
        .to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
    {
        return Err(HostRpcError::transport(format!(
            "expected {expected_scheme}:// URI, got {endpoint:?}"
        )));
    }
    let rest = &endpoint[prefix.len()..];
    if rest.is_empty() {
        return Err(HostRpcError::transport(format!(
            "websocket URI missing host — got {endpoint:?}"
        )));
    }
    Ok(())
}

fn interpret_envelope(
    envelope: Value,
    action: &str,
    request_id: &str,
) -> Result<Value, HostRpcError> {
    let expected_id = Value::String(request_id.to_string());
    if envelope.get("id") != Some(&expected_id) {
        return Err(HostRpcError::transport(format!(
            "websocket transport desync for {action}: expected response id {request_id:?}, got {}",
            envelope
                .get("id")
                .map_or_else(|| "<missing>".to_string(), Value::to_string),
        )));
    }
    if let Some(result) = envelope.get("result").cloned() {
        return Ok(result);
    }
    if let Some(error) = envelope.get("error").cloned() {
        return Err(HostRpcError::backend(json!({
            "action": action,
            "error": error,
        })));
    }
    Err(HostRpcError::transport(format!(
        "websocket returned envelope without `result` or `error` for {action}: {envelope}",
    )))
}

fn consume_async_bridge_message(envelope: &Value, events: &broadcast::Sender<BridgeEvent>) -> bool {
    match envelope.get("type").and_then(Value::as_str) {
        Some("event") => {
            if let Ok(BridgeMessage::Event(event)) =
                serde_json::from_value::<BridgeMessage>(envelope.clone())
            {
                let _ = events.send(event);
            }
            true
        }
        Some("heartbeat") | Some("ready") | Some("hello_ack") => true,
        _ => false,
    }
}

#[cfg(test)]
#[path = "websocket_tests.rs"]
mod tests;
