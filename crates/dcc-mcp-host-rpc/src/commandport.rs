//! `CommandPortClient` — `HostRpcClient` over Maya's `commandPort` wire.
//!
//! This is the **first real per-DCC impl** of the [`HostRpcClient`]
//! trait (RFC #998 Phase 2, follow-up to PR #1005). The sidecar binary
//! at runtime picks this impl when `--host-rpc commandport://host:port`
//! is given.
//!
//! # Wire format
//!
//! Maya's `commandPort` (opened with
//! `cmds.commandPort(name=":NNNN", sourceType="python", noreturn=False)`)
//! is a plain TCP socket. The protocol is line-oriented:
//!
//! 1. Client connects.
//! 2. Client sends a Python expression terminated by `\n`.
//! 3. Maya evaluates the expression on its main thread.
//! 4. Maya writes the result as a single `\n`-terminated line back
//!    over the same socket. Empty line means "no return value".
//!
//! We pack `(action, args, request_id)` into a single Python call:
//!
//! ```python
//! __import__('dcc_mcp_maya._sidecar', fromlist=['dispatch']).dispatch(
//!     {"action": "...", "args": {...}, "request_id": "..."}
//! )
//! ```
//!
//! # Cancellation
//!
//! `commandPort` does not support out-of-band cancellation on the remote
//! Maya main thread — `cancel()` is a no-op stub. Locally, [`HostRpcClient::close`]
//! uses a lock-free `watch` signal so any stalled `call()` aborts immediately
//! with [`HostRpcError::Cancelled`] without deadlocking `close()`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex, watch};

use crate::common::{BoundedReadError, HostRpcConfig, read_bounded_line, wait_until_closed};
use crate::{HostRpcClient, HostRpcError};

/// The URI scheme this impl handles. Pinned as a constant so the
/// scheme registry and tests both reference the same string.
pub const URI_SCHEME: &str = "commandport";

/// Python bootstrap shipped over the wire on every ``connect``.
const SIDECAR_BOOTSTRAP_PY: &str = include_str!("../python/maya_sidecar_bootstrap.py");

/// `HostRpcClient` over Maya's `commandPort`.
///
/// Instantiate via [`CommandPortClient::new`] (or [`CommandPortClient::with_config`]),
/// then call [`HostRpcClient::connect`] to dial the TCP socket.
#[derive(Debug)]
pub struct CommandPortClient {
    state: Arc<Mutex<Option<Connection>>>,
    config: HostRpcConfig,
    closed: Arc<AtomicBool>,
    close_tx: std::sync::Mutex<watch::Sender<bool>>,
}

#[derive(Debug)]
struct Connection {
    writer: OwnedWriteHalf,
    reader: BufReader<OwnedReadHalf>,
}

impl CommandPortClient {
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

    async fn send_bootstrap(&self, timeout: Duration) -> Result<(), HostRpcError> {
        let line = format!(
            "__import__('builtins').exec(__import__('builtins').compile({src:?}, \
             '<dcc-mcp-sidecar-bootstrap>', 'exec'))\n",
            src = SIDECAR_BOOTSTRAP_PY,
        );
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
            return Err(HostRpcError::Cancelled {});
        }
        let max_line_bytes = self.config.max_line_bytes;

        tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => {
                *guard = None;
                Err(HostRpcError::Cancelled {})
            }
            res = tokio::time::timeout_at(deadline, async {
                let conn = guard.as_mut().ok_or_else(|| {
                    HostRpcError::transport("CommandPortClient::send_bootstrap before connect")
                })?;

                if let Err(e) = conn.writer.write_all(line.as_bytes()).await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport bootstrap write",
                        "<bootstrap>",
                        Value::Null,
                    ));
                }
                if let Err(e) = conn.writer.flush().await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport bootstrap flush",
                        "<bootstrap>",
                        Value::Null,
                    ));
                }

                match read_bounded_line(&mut conn.reader, max_line_bytes).await {
                    Ok(None) => Err(HostRpcError::host_died("<bootstrap>", None)),
                    Ok(Some(buf)) => {
                        let trimmed = buf.trim_end_matches(['\r', '\n']);
                        if trimmed.contains("Traceback") || trimmed.contains("SyntaxError:") {
                            Err(HostRpcError::transport(format!(
                                "commandport bootstrap raised inside Maya: {trimmed}",
                            )))
                        } else {
                            Ok(())
                        }
                    }
                    Err(BoundedReadError::LineTooLong { limit }) => {
                        Err(HostRpcError::transport(format!(
                            "commandport bootstrap reply exceeded max_line_bytes={limit}"
                        )))
                    }
                    Err(BoundedReadError::InvalidUtf8(e)) => {
                        Err(HostRpcError::transport(format!(
                            "commandport bootstrap reply was not valid UTF-8: {e}"
                        )))
                    }
                    Err(BoundedReadError::Io(e)) => Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport bootstrap read",
                        "<bootstrap>",
                        Value::Null,
                    )),
                }
            }) => match res {
                Ok(Ok(())) => Ok(()),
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

    async fn call_inner(
        &self,
        action: &str,
        args: Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, HostRpcError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(HostRpcError::transport(
                "CommandPortClient::call after close",
            ));
        }

        let frame = WireFrame {
            action,
            args: &args,
            request_id,
        };
        let payload_json = serde_json::to_string(&frame)
            .map_err(|e| HostRpcError::transport(format!("encode wire frame: {e}")))?;
        let expression = format!(
            "__import__('dcc_mcp_maya._sidecar', fromlist=['dispatch']).dispatch({payload_json})\n",
        );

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
                "CommandPortClient::call after close",
            ));
        }

        let max_line_bytes = self.config.max_line_bytes;

        tokio::select! {
            biased;
            _ = wait_until_closed(&mut close_rx) => {
                *guard = None;
                Err(HostRpcError::Cancelled {})
            }
            res = tokio::time::timeout_at(deadline, async {
                let conn = guard.as_mut().ok_or_else(|| {
                    HostRpcError::transport("CommandPortClient::call before connect")
                })?;

                if let Err(e) = conn.writer.write_all(expression.as_bytes()).await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport write",
                        action,
                        args.clone(),
                    ));
                }
                if let Err(e) = conn.writer.flush().await {
                    return Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport flush",
                        action,
                        args.clone(),
                    ));
                }

                match read_bounded_line(&mut conn.reader, max_line_bytes).await {
                    Ok(None) => Err(HostRpcError::host_died(action, Some(args.clone()))),
                    Ok(Some(buf)) => {
                        let line = buf.trim_end_matches(['\r', '\n']);
                        if line.is_empty() {
                            return Err(HostRpcError::transport(format!(
                                "commandport transport desync for {action}: expected response request_id {request_id:?}, got <missing>",
                            )));
                        }
                        let response = serde_json::from_str::<Value>(line).map_err(|e| {
                            HostRpcError::transport(format!(
                                "commandport returned non-JSON line ({e}); raw: {line:?}",
                            ))
                        })?;
                        let expected_id = Value::String(request_id.to_string());
                        if response.get("request_id") != Some(&expected_id) {
                            return Err(HostRpcError::transport(format!(
                                "commandport transport desync for {action}: expected response request_id {request_id:?}, got {}",
                                response
                                    .get("request_id")
                                    .map_or_else(|| "<missing>".to_string(), Value::to_string),
                            )));
                        }
                        Ok(response)
                    }
                    Err(BoundedReadError::LineTooLong { limit }) => {
                        Err(HostRpcError::transport(format!(
                            "commandport response line exceeded max_line_bytes={limit}"
                        )))
                    }
                    Err(BoundedReadError::InvalidUtf8(e)) => {
                        Err(HostRpcError::transport(format!(
                            "commandport response was not valid UTF-8: {e}"
                        )))
                    }
                    Err(BoundedReadError::Io(e)) => Err(io_error_to_host_rpc_inner(
                        e,
                        "commandport read",
                        action,
                        args.clone(),
                    )),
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

impl Default for CommandPortClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Wire envelope sent over `commandPort`. Serialised as a JSON object
/// argument to the Python `dispatch` helper that lives inside Maya.
#[derive(Serialize)]
struct WireFrame<'a> {
    action: &'a str,
    args: &'a Value,
    request_id: &'a str,
}

#[async_trait]
impl HostRpcClient for CommandPortClient {
    fn uri_scheme(&self) -> &'static str {
        URI_SCHEME
    }

    async fn connect(&mut self, endpoint: &str, timeout: Duration) -> Result<(), HostRpcError> {
        let (host, port) = parse_endpoint(endpoint)?;
        let stream = tokio::time::timeout(timeout, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| HostRpcError::Timeout {})?
            .map_err(|e| HostRpcError::transport(format!("commandport connect {endpoint}: {e}")))?;
        let _ = stream.set_nodelay(true);
        let (read_half, write_half) = stream.into_split();

        self.closed.store(false, Ordering::SeqCst);
        self.close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_replace(false);
        *self.state.lock().await = Some(Connection {
            writer: write_half,
            reader: BufReader::new(read_half),
        });

        self.send_bootstrap(timeout).await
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

/// Parse a `commandport://host:port` URI into its TCP target.
fn parse_endpoint(endpoint: &str) -> Result<(String, u16), HostRpcError> {
    let prefix = "commandport://";
    let rest = endpoint
        .get(..prefix.len())
        .filter(|candidate| candidate.eq_ignore_ascii_case(prefix))
        .map(|_| &endpoint[prefix.len()..])
        .ok_or_else(|| {
            HostRpcError::transport(format!("expected commandport:// URI, got {endpoint:?}"))
        })?;
    let (host, port_str) = rest.rsplit_once(':').ok_or_else(|| {
        HostRpcError::transport(format!("commandport URI missing :port — got {endpoint:?}"))
    })?;
    if host.is_empty() {
        return Err(HostRpcError::transport(format!(
            "commandport URI has empty host — got {endpoint:?}"
        )));
    }
    let port: u16 = port_str.parse().map_err(|_| {
        HostRpcError::transport(format!(
            "commandport URI port is not a u16 — got {endpoint:?}"
        ))
    })?;
    if port == 0 {
        return Err(HostRpcError::transport(format!(
            "commandport URI port must be non-zero — got {endpoint:?}"
        )));
    }
    Ok((host.to_string(), port))
}

#[cfg(test)]
#[path = "commandport_tests.rs"]
mod tests;
