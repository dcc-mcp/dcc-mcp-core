//! `QtServerClient` — `HostRpcClient` over the universal Qt-event-loop
//! JSON-line dispatcher.
//!
//! This is the second concrete impl of [`HostRpcClient`] (the first is
//! [`CommandPortClient`](crate::commandport::CommandPortClient)).
//! Architecturally the same role — speak to a single DCC instance —
//! but using a wire format that scales to **multi-client** concurrency
//! and **structured errors** in a way Maya's line-oriented
//! `commandPort` cannot.
//!
//! # Cancellation
//!
//! [`HostRpcClient::close`] uses an `AtomicBool` + `watch` channel so it never
//! blocks on `state.lock().await`; any stalled `call()` immediately drops its
//! connection and returns [`HostRpcError::Cancelled`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex, watch};

use crate::common::{BoundedReadError, HostRpcConfig, read_bounded_line, wait_until_closed};
use crate::{HostRpcClient, HostRpcError};

/// The URI scheme this impl handles. Pinned as a constant so the
/// scheme registry and tests both reference the same string.
pub const URI_SCHEME: &str = "qtserver";

/// JSON wire method that the adapter Python is expected to register
/// on the Qt dispatcher's registry.
pub const DISPATCH_METHOD: &str = "dispatch";

/// Upper bound on late responses skipped within one call.
const MAX_STALE_RESPONSES: usize = 64;

fn is_stale_response(envelope: &Value, request_id: &str) -> bool {
    matches!(envelope.get("id"), Some(Value::String(id)) if id != request_id)
}

/// Universal in-DCC dispatcher Python source.
pub const DISPATCHER_PY: &str = include_str!("../../../python/dcc_mcp_core/host/qt_dispatcher.py");

/// Bootstrap installer source.
pub const BOOTSTRAP_PY: &str = include_str!("../python/dcc_qt_dispatcher_bootstrap.py");

/// `HostRpcClient` over the universal Qt-event-loop JSON-line wire.
///
/// Instantiate via [`QtServerClient::new`] (or [`QtServerClient::with_config`]),
/// then call [`HostRpcClient::connect`] to dial the TCP socket.
#[derive(Debug)]
pub struct QtServerClient {
    state: Arc<Mutex<Option<Connection>>>,
    reconnect_target: Arc<std::sync::Mutex<Option<ReconnectTarget>>>,
    config: HostRpcConfig,
    closed: Arc<AtomicBool>,
    close_tx: std::sync::Mutex<watch::Sender<bool>>,
}

#[derive(Debug)]
struct Connection {
    writer: OwnedWriteHalf,
    reader: BufReader<OwnedReadHalf>,
}

#[derive(Clone, Debug)]
struct ReconnectTarget {
    endpoint: String,
    connect_timeout: Duration,
}

async fn open_connection(endpoint: &str, timeout: Duration) -> Result<Connection, HostRpcError> {
    let (host, port) = parse_endpoint(endpoint)?;
    let stream = tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| HostRpcError::Timeout {})?
        .map_err(|e| HostRpcError::transport(format!("qtserver connect {endpoint}: {e}")))?;
    let _ = stream.set_nodelay(true);
    let (read_half, write_half) = stream.into_split();
    Ok(Connection {
        writer: write_half,
        reader: BufReader::new(read_half),
    })
}

impl QtServerClient {
    /// Construct a disconnected client with default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(HostRpcConfig::default())
    }

    /// Construct a disconnected client with explicit transport limits and timeouts.
    #[must_use]
    pub fn with_config(config: HostRpcConfig) -> Self {
        let (close_tx, _) = watch::channel(false);
        Self {
            state: Arc::new(Mutex::new(None)),
            reconnect_target: Arc::new(std::sync::Mutex::new(None)),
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

    /// Override the maximum accepted line length in bytes.
    #[must_use]
    pub fn with_max_line_bytes(mut self, max_bytes: usize) -> Self {
        self.config.max_line_bytes = max_bytes;
        self
    }

    fn subscribe_close(&self) -> watch::Receiver<bool> {
        self.close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscribe()
    }

    async fn call_inner(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, HostRpcError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(HostRpcError::transport("QtServerClient::call after close"));
        }

        let request = WireRequest {
            id: request_id,
            method: DISPATCH_METHOD,
            params: json!({
                "action": action,
                "args": args,
                "request_id": request_id,
            }),
        };
        let mut wire_line = serde_json::to_vec(&request)
            .map_err(|e| HostRpcError::transport(format!("encode wire frame: {e}")))?;
        wire_line.push(b'\n');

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
            return Err(HostRpcError::transport("QtServerClient::call after close"));
        }

        if guard.is_none() {
            let target = self
                .reconnect_target
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let Some(target) = target else {
                return Err(HostRpcError::transport(
                    "QtServerClient::call before connect",
                ));
            };
            let conn = tokio::select! {
                biased;
                _ = wait_until_closed(&mut close_rx) => return Err(HostRpcError::Cancelled {}),
                res = tokio::time::timeout_at(
                    deadline,
                    open_connection(&target.endpoint, target.connect_timeout),
                ) => match res {
                    Ok(Ok(conn)) => conn,
                    Ok(Err(err)) => return Err(err),
                    Err(_) => return Err(HostRpcError::Timeout {}),
                }
            };
            if self.closed.load(Ordering::SeqCst) {
                return Err(HostRpcError::Cancelled {});
            }
            *guard = Some(conn);
        }

        let max_line_bytes = self.config.max_line_bytes;

        tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => {
                *guard = None;
                Err(HostRpcError::Cancelled {})
            }
            res = tokio::time::timeout_at(deadline, async {
                let conn = guard
                    .as_mut()
                    .ok_or_else(|| HostRpcError::transport("QtServerClient::call before connect"))?;

                if let Err(e) = conn.writer.write_all(&wire_line).await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "qtserver write",
                        action,
                        args.clone(),
                    ));
                }
                if let Err(e) = conn.writer.flush().await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "qtserver flush",
                        action,
                        args.clone(),
                    ));
                }

                let mut skipped = 0usize;
                loop {
                    match read_bounded_line(&mut conn.reader, max_line_bytes).await {
                        Ok(None) => {
                            break Err(HostRpcError::host_died(action, Some(args.clone())));
                        }
                        Ok(Some(buf)) => {
                            let line = buf.trim_end_matches(['\r', '\n']);
                            if line.is_empty() {
                                break Err(HostRpcError::transport(
                                    "qtserver returned an empty line — protocol violation",
                                ));
                            }
                            let envelope: Value = serde_json::from_str(line).map_err(|e| {
                                HostRpcError::transport(format!(
                                    "qtserver returned non-JSON line ({e}); raw: {line:?}",
                                ))
                            })?;
                            if is_stale_response(&envelope, request_id)
                                && skipped < MAX_STALE_RESPONSES
                            {
                                skipped += 1;
                                let stale_id = envelope
                                    .get("id")
                                    .map(ToString::to_string)
                                    .unwrap_or_default();
                                tracing::warn!(
                                    action,
                                    request_id,
                                    stale_id = %stale_id,
                                    "qtserver: skipped a late response to an abandoned request",
                                );
                                continue;
                            }
                            break interpret_envelope(envelope, action, request_id);
                        }
                        Err(BoundedReadError::LineTooLong { limit }) => {
                            break Err(HostRpcError::transport(format!(
                                "qtserver response line exceeded max_line_bytes={limit}"
                            )));
                        }
                        Err(BoundedReadError::InvalidUtf8(e)) => {
                            break Err(HostRpcError::transport(format!(
                                "qtserver response was not valid UTF-8: {e}"
                            )));
                        }
                        Err(BoundedReadError::Io(e)) => {
                            break Err(io_error_to_host_rpc_inner(
                                e,
                                "qtserver read",
                                action,
                                args.clone(),
                            ));
                        }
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

impl Default for QtServerClient {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize)]
struct WireRequest<'a> {
    id: &'a str,
    method: &'a str,
    params: Value,
}

#[async_trait]
impl HostRpcClient for QtServerClient {
    fn uri_scheme(&self) -> &'static str {
        URI_SCHEME
    }

    async fn connect(&mut self, endpoint: &str, timeout: Duration) -> Result<(), HostRpcError> {
        let conn = open_connection(endpoint, timeout).await?;
        self.closed.store(false, Ordering::SeqCst);
        self.close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_replace(false);
        *self.state.lock().await = Some(conn);
        *self
            .reconnect_target
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(ReconnectTarget {
            endpoint: endpoint.to_string(),
            connect_timeout: timeout,
        });
        Ok(())
    }

    async fn call(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
    ) -> Result<Value, HostRpcError> {
        self.call_inner(action, args, request_id, self.config.call_timeout)
            .await
    }

    async fn call_with_timeout(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, HostRpcError> {
        self.call_inner(action, args, request_id, timeout).await
    }

    fn is_alive(&self) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        match self.state.try_lock() {
            Ok(guard) => {
                if guard.is_some() {
                    return true;
                }
                self.reconnect_target
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some()
            }
            Err(_) => true,
        }
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        *self
            .reconnect_target
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let _ = self
            .close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(true);
        if let Ok(mut guard) = self.state.try_lock() {
            drop(guard.take());
        }
    }
}

fn should_drop_connection(err: &HostRpcError) -> bool {
    match err {
        HostRpcError::HostDied { .. } | HostRpcError::Timeout {} | HostRpcError::Cancelled {} => {
            true
        }
        HostRpcError::TransportError { message } => {
            message.contains("max_line_bytes") || message.contains("not valid UTF-8")
        }
        HostRpcError::BackendError { .. } => false,
    }
}

fn io_error_to_host_rpc_inner(
    error: std::io::Error,
    op: &str,
    action: &str,
    args: Value,
) -> HostRpcError {
    use std::io::ErrorKind;
    let is_terminal = matches!(
        error.kind(),
        ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            | ErrorKind::UnexpectedEof,
    );
    if is_terminal {
        return HostRpcError::host_died(action, Some(args));
    }
    HostRpcError::transport(format!("{op}: {error}"))
}

fn interpret_envelope(
    envelope: Value,
    action: &str,
    request_id: &str,
) -> Result<Value, HostRpcError> {
    let expected_id = Value::String(request_id.to_string());
    if envelope.get("id") != Some(&expected_id) {
        return Err(HostRpcError::transport(format!(
            "qtserver transport desync for {action}: expected response id {request_id:?}, got {}",
            envelope
                .get("id")
                .map_or_else(|| "<missing>".to_string(), Value::to_string),
        )));
    }
    if let Some(result) = envelope.get("result").cloned() {
        return Ok(result);
    }
    if let Some(error_obj) = envelope.get("error") {
        let code = error_obj
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("dispatcher-error");
        let message = error_obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("(no message)");
        return Err(HostRpcError::transport(format!(
            "qtserver dispatcher error during {action}: [{code}] {message}",
        )));
    }
    Err(HostRpcError::transport(format!(
        "qtserver returned envelope without `result` or `error` for {action}: {envelope}",
    )))
}

/// Parse a `qtserver://host:port` URI into its TCP target.
pub fn parse_endpoint(endpoint: &str) -> Result<(String, u16), HostRpcError> {
    let prefix = "qtserver://";
    let rest = endpoint
        .get(..prefix.len())
        .filter(|candidate| candidate.eq_ignore_ascii_case(prefix))
        .map(|_| &endpoint[prefix.len()..])
        .ok_or_else(|| {
            HostRpcError::transport(format!("expected qtserver:// URI, got {endpoint:?}"))
        })?;
    let (host, port_str) = rest.rsplit_once(':').ok_or_else(|| {
        HostRpcError::transport(format!("qtserver URI missing :port — got {endpoint:?}"))
    })?;
    if host.is_empty() {
        return Err(HostRpcError::transport(format!(
            "qtserver URI has empty host — got {endpoint:?}"
        )));
    }
    let port: u16 = port_str.parse().map_err(|_| {
        HostRpcError::transport(format!("qtserver URI port is not a u16 — got {endpoint:?}"))
    })?;
    if port == 0 {
        return Err(HostRpcError::transport(format!(
            "qtserver URI port must be non-zero — got {endpoint:?}"
        )));
    }
    Ok((host.to_string(), port))
}

/// Build the **single-line** `commandPort` bootstrap payload that
/// installs the qtserver dispatcher into the host process.
#[must_use]
pub fn build_bootstrap_command_line(requested_port: u16) -> String {
    let combined = format!(
        "_DISPATCHER_SOURCE = {dispatcher:?}\n\
         _REQUESTED_PORT = {requested}\n\
         {bootstrap}",
        dispatcher = DISPATCHER_PY,
        requested = requested_port,
        bootstrap = BOOTSTRAP_PY,
    );
    format!(
        "__import__('builtins').exec(__import__('builtins').compile({combined:?}, \
         '<dcc-mcp-qt-bootstrap>', 'exec'))",
    )
}

/// Build the **single-line** `commandPort` follow-up payload that
/// asks the just-installed dispatcher to start its `QTcpServer` and
/// reports the bound endpoint as a JSON string.
#[must_use]
pub fn build_start_command_line(requested_port: u16) -> String {
    format!(
        "__import__('json').dumps(\
         __import__('_dcc_qt_dispatcher').start_qt_server(port={requested_port}))",
    )
}

/// Parse the JSON dict reply produced by [`build_start_command_line`].
pub fn parse_start_reply(reply: &str) -> Result<String, HostRpcError> {
    let trimmed = reply.trim();
    let unquoted = if (trimmed.starts_with('"') && trimmed.ends_with('"'))
        || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let parsed: Value = serde_json::from_str(unquoted).map_err(|e| {
        HostRpcError::transport(format!(
            "qtserver start reply was not JSON ({e}); raw: {reply:?}",
        ))
    })?;
    let host = parsed
        .get("host")
        .and_then(Value::as_str)
        .ok_or_else(|| HostRpcError::transport(format!("start reply missing `host`: {parsed}")))?;
    let port = parsed
        .get("port")
        .and_then(Value::as_u64)
        .ok_or_else(|| HostRpcError::transport(format!("start reply missing `port`: {parsed}")))?;
    if port == 0 || port > u64::from(u16::MAX) {
        return Err(HostRpcError::transport(format!(
            "start reply `port` out of u16 range: {port}"
        )));
    }
    Ok(format!("{URI_SCHEME}://{host}:{port}"))
}

#[cfg(test)]
#[path = "qtserver_tests.rs"]
mod tests;
