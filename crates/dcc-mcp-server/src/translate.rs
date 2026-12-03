//! `translate` subcommand — bridge any stdio MCP server to HTTP/SSE/Streamable-HTTP.
//!
//! ## Usage
//!
//! ```bash
//! # Bridge a single stdio server and register it with the local gateway:
//! dcc-mcp-server translate \
//!     --stdio "uvx mcp-server-git" \
//!     --app-type git \
//!     --expose-streamable-http \
//!     --port 0
//!
//! # Multi-protocol expose:
//! dcc-mcp-server translate \
//!     --stdio "npx @modelcontextprotocol/server-filesystem /tmp" \
//!     --expose-streamable-http \
//!     --expose-sse \
//!     --port 8003
//!
//! # Run without the gateway:
//! dcc-mcp-server translate \
//!     --stdio "uvx mcp-server-filesystem /workspace" \
//!     --no-register \
//!     --port 4444
//! ```
//!
//! ## Architecture
//!
//! ```text
//! HTTP Client
//!    │  POST/GET /mcp  (Streamable HTTP)
//!    │  GET  /sse      (legacy SSE)
//!    ▼
//! axum HTTP server  (this module)
//!    │  tokio channel
//!    ▼
//! StdioBridgeActor  ──stdin──►  child process (stdio MCP server)
//!    ▲                ◄stdout──
//!    │  response routing (request id map)
//!    └─ pending_requests HashMap
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

mod command;
use command::parse_command;

use anyhow::Context as _;
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use clap::Args;
use dcc_mcp_jsonrpc::{JsonRpcMessage, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse};
#[cfg(feature = "gateway-auto")]
use dcc_mcp_transport::discovery::types::ServiceEntry;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, mpsc, oneshot};
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::{debug, error, info, warn};

#[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
fn should_start_gateway_daemon_guardian(args: &TranslateArgs) -> bool {
    !args.no_register && args.gateway_port > 0
}

#[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
fn translate_gateway_runtime_mode(args: &TranslateArgs) -> &'static str {
    if args.no_register {
        "not_registered"
    } else if args.gateway_port == 0 {
        "not_configured"
    } else {
        "daemon-backed"
    }
}

#[cfg(all(feature = "gateway-auto", not(feature = "gateway-daemon")))]
fn translate_gateway_runtime_mode(args: &TranslateArgs) -> &'static str {
    if args.no_register {
        "not_registered"
    } else if args.gateway_port == 0 {
        "not_configured"
    } else {
        "daemon-unavailable"
    }
}

#[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
fn translate_gateway_guardian_enabled(args: &TranslateArgs) -> bool {
    should_start_gateway_daemon_guardian(args)
}

#[cfg(all(feature = "gateway-auto", not(feature = "gateway-daemon")))]
fn translate_gateway_guardian_enabled(_args: &TranslateArgs) -> bool {
    false
}

#[cfg(feature = "gateway-auto")]
fn stamp_translate_gateway_runtime_metadata(entry: &mut ServiceEntry, args: &TranslateArgs) {
    let runtime_mode = translate_gateway_runtime_mode(args);
    let guardian_enabled = translate_gateway_guardian_enabled(args);
    entry.metadata.insert(
        dcc_mcp_transport::discovery::types::SERVER_BINARY_VERSION_METADATA_KEY.to_string(),
        env!("CARGO_PKG_VERSION").to_string(),
    );
    entry.metadata.insert(
        dcc_mcp_transport::discovery::types::INSTANCE_TYPE_METADATA_KEY.to_string(),
        "standalone".to_string(),
    );
    entry.metadata.insert(
        crate::GATEWAY_RUNTIME_MODE_METADATA_KEY.to_string(),
        runtime_mode.to_string(),
    );
    entry.metadata.insert(
        crate::GATEWAY_GUARDIAN_ENABLED_METADATA_KEY.to_string(),
        guardian_enabled.to_string(),
    );
    entry.metadata.insert(
        crate::GATEWAY_RECOVERY_DRIVER_METADATA_KEY.to_string(),
        crate::gateway_recovery_driver(runtime_mode, guardian_enabled).to_string(),
    );
    entry.metadata.insert(
        crate::REGISTRATION_REFRESH_MODE_METADATA_KEY.to_string(),
        crate::REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT.to_string(),
    );
}

#[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
fn gateway_runner_port(args: &TranslateArgs) -> u16 {
    if should_start_gateway_daemon_guardian(args) {
        0
    } else {
        args.gateway_port
    }
}

#[cfg(all(feature = "gateway-auto", not(feature = "gateway-daemon")))]
fn gateway_runner_port(args: &TranslateArgs) -> u16 {
    args.gateway_port
}

#[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
fn build_translate_gateway_daemon_options(
    args: &TranslateArgs,
    server_name: &str,
    registry_dir_path: Option<&PathBuf>,
    gateway_host: &str,
) -> anyhow::Result<dcc_mcp_sidecar::gateway_daemon::EnsureGatewayOptions> {
    Ok(dcc_mcp_sidecar::gateway_daemon::EnsureGatewayOptions {
        host: gateway_host.to_string(),
        port: args.gateway_port,
        name: Some(format!("gateway-for-{server_name}")),
        registry_dir: crate::resolve_registry_dir(registry_dir_path)?,
        remote_host: args.gateway_remote_host.clone(),
        remote_port: args.gateway_remote_port,
        crate_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        adapter_version: None,
        adapter_dcc: None,
        gateway_idle_timeout_secs: std::env::var("DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(dcc_mcp_sidecar::gateway_daemon::AUTO_ENSURE_GATEWAY_IDLE_TIMEOUT_SECS),
    })
}

// ── CLI Args ──────────────────────────────────────────────────────────────────

/// Bridge any stdio MCP server to HTTP/SSE/Streamable-HTTP.
#[derive(Debug, Args)]
pub struct TranslateArgs {
    /// Command to launch the stdio MCP server; quote paths containing spaces.
    #[arg(long, value_name = "CMD")]
    pub stdio: String,

    /// Application type label for gateway registration (e.g. "git", "filesystem").
    #[arg(long, default_value = "external")]
    pub app_type: String,

    /// Expose MCP Streamable HTTP endpoint at /mcp (POST + SSE upgrade).
    #[arg(long, default_value = "true", action = clap::ArgAction::Set)]
    pub expose_streamable_http: bool,

    /// Also expose legacy SSE endpoint at /sse.
    #[arg(long, default_value = "false", action = clap::ArgAction::Set)]
    pub expose_sse: bool,

    /// HTTP port to bind. 0 = OS-assigned.
    #[arg(long, default_value = "0")]
    pub port: u16,

    /// Host address to bind the HTTP server on.
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Skip registration with the local FileRegistry / gateway.
    #[arg(long, default_value = "false")]
    pub no_register: bool,

    /// Restart the child process on exit. Set to false to disable.
    #[arg(long, default_value = "true", action = clap::ArgAction::Set)]
    pub restart_on_exit: bool,

    /// Maximum number of restart attempts (0 = unlimited).
    #[arg(long, default_value = "10")]
    pub max_restarts: u32,

    /// Gateway port for registration competition. 0 disables gateway/admin.
    #[arg(long, env = "DCC_MCP_GATEWAY_PORT", default_value = "9765")]
    pub gateway_port: u16,

    /// Gateway host/interface to bind. Defaults to the HTTP `--host`.
    #[arg(long, env = "DCC_MCP_GATEWAY_HOST")]
    pub gateway_host: Option<String>,

    /// Remote/LAN gateway host/interface to bind.
    #[arg(long, env = "DCC_MCP_GATEWAY_REMOTE_HOST", default_value = "127.0.0.1")]
    pub gateway_remote_host: String,

    /// Remote/LAN gateway port. 0 disables the remote listener.
    #[arg(long, env = "DCC_MCP_GATEWAY_REMOTE_PORT", default_value = "59765")]
    pub gateway_remote_port: u16,

    /// Disable the Admin UI on the elected gateway.
    #[arg(long, env = "DCC_MCP_NO_ADMIN", default_value = "false")]
    pub no_admin: bool,

    /// URL prefix for the Admin UI.
    #[arg(long, env = "DCC_MCP_ADMIN_PATH", default_value = "/admin")]
    pub admin_path: String,

    /// Directory for the shared FileRegistry.
    #[arg(long, env = "DCC_MCP_REGISTRY_DIR")]
    pub registry_dir: Option<String>,

    /// Stale timeout in seconds for the registry.
    #[arg(long, env = "DCC_MCP_STALE_TIMEOUT", default_value = "30")]
    pub stale_timeout_secs: u64,

    /// Heartbeat interval in seconds.
    #[arg(long, env = "DCC_MCP_HEARTBEAT_INTERVAL", default_value = "5")]
    pub heartbeat_secs: u64,

    /// Seconds to wait for graceful shutdown.
    #[arg(long, default_value = "10")]
    pub shutdown_timeout_secs: u64,

    /// Seconds to wait for a stdio child's response before failing the call
    /// closed. 0 waits indefinitely.
    #[arg(
        long,
        env = "DCC_MCP_BRIDGE_TIMEOUT_SECS",
        default_value_t = DEFAULT_BRIDGE_TIMEOUT_SECS
    )]
    pub bridge_timeout_secs: u64,

    /// Server name advertised in gateway registration.
    #[arg(long, env = "DCC_MCP_SERVER_NAME")]
    pub server_name: Option<String>,

    /// Path to a PID file (written while the bridge is running).
    #[arg(long, value_name = "PATH")]
    pub pid_file: Option<PathBuf>,

    /// Overwrite an existing PID file even if it points at a live process.
    #[arg(long, default_value = "false")]
    pub force: bool,

    /// Maximum HTTP request body size in bytes accepted by `/mcp` and `/sse`.
    #[arg(
        long,
        env = "MCP_MAX_REQUEST_BODY_BYTES",
        default_value_t = DEFAULT_MAX_REQUEST_BODY_BYTES
    )]
    pub max_request_body_bytes: usize,
}

// ── Response correlation ──────────────────────────────────────────────────────

/// Default maximum HTTP request body size accepted by the translate bridge (4 MiB).
pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Upper bound, in seconds, on how long a caller waits for a child response
/// before failing closed.
///
/// Long tool calls are the norm for the DCC hosts this bridge wraps — a Blender
/// bake or a Maya export runs for minutes — so the bound is deliberately
/// generous and matches the gateway's own terminal-state wait
/// (`gateway_wait_terminal_timeout_ms`, 600s). It exists only so a child that
/// never answers cannot pin an HTTP request open forever; it is not a tool-call
/// budget. `--bridge-timeout-secs 0` removes the bound entirely.
pub const DEFAULT_BRIDGE_TIMEOUT_SECS: u64 = 600;

/// Build the wait bound for bridge calls. `0` means "wait indefinitely".
fn bridge_timeout(secs: u64) -> Option<Duration> {
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Normalise a JSON-RPC id into the string key used for response correlation.
///
/// Returns `None` for absent or non-scalar ids, which cannot be correlated.
fn request_id_key(id: Option<&Value>) -> Option<String> {
    match id {
        Some(Value::Number(n)) => Some(number_id_key(n)),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Render a numeric JSON-RPC id canonically.
///
/// `2`, `2.0` and `2e0` all name the same request id, but `serde_json` keeps
/// the literal spelling a peer used, so `Number::to_string()` yields `"2.0"`
/// for a float. A child that round-trips an integer id through a float would
/// then fail to match the `"2"` the request was filed under and look desynced
/// while behaving correctly. Integers and exactly-integral floats therefore
/// render without a fractional part.
fn number_id_key(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    match n.as_f64() {
        // Exactly-integral floats normalise to their integer spelling. The 2^53
        // bound keeps the cast lossless; anything wider keeps the original
        // spelling and simply will not correlate.
        Some(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => {
            (f as i64).to_string()
        }
        _ => n.to_string(),
    }
}

/// The error handed back when a call's response channel is dropped without a
/// response: the child exited, or the bridge actor shut down, before answering.
/// Either way the call has no usable result.
fn response_channel_dropped(expected_id: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "transport desync: no response for request id {expected_id:?}; the bridge dropped the channel"
    )
}

/// Build the JSON-RPC error response handed back when a request cannot be
/// forwarded to the child at all.
fn unforwardable_request(id: Option<Value>, message: impl Into<String>) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: None,
        error: Some(dcc_mcp_jsonrpc::JsonRpcError {
            code: -32600,
            message: message.into(),
            data: None,
        }),
    }
}

// ── Bridge message types ──────────────────────────────────────────────────────

/// A request sent from an HTTP handler to the stdio bridge actor.
struct BridgeRequest {
    /// The JSON-RPC request to forward.
    message: JsonRpcMessage,
    /// If this is a request (not a notification), the response goes here.
    response_tx: Option<oneshot::Sender<JsonRpcResponse>>,
    /// Identifies the caller that filed this request. Only that caller may
    /// withdraw the pending entry, so a call that gives up (timeout) cannot
    /// delete a newer request that reused the same JSON-RPC id.
    owner: u64,
}

/// An in-flight request: its response sender plus the caller that filed it.
struct PendingRequest {
    owner: u64,
    tx: oneshot::Sender<JsonRpcResponse>,
}

/// In-flight requests, keyed by their normalised JSON-RPC id.
///
/// Shared between the bridge handle (which files requests and withdraws them on
/// timeout) and the actor (which owns the map across child restarts and routes
/// responses to it).
type PendingMap = Arc<Mutex<HashMap<String, PendingRequest>>>;

// ── Stdio bridge actor ────────────────────────────────────────────────────────

/// Manages the child stdio MCP server process and routes requests/responses.
struct StdioBridgeInner {
    /// Channel to send requests to the actor loop.
    tx: mpsc::Sender<BridgeRequest>,
    /// Upper bound on how long `call` waits for the child's response.
    /// `None` means wait indefinitely.
    response_timeout: Option<Duration>,
    /// Hands out the ownership tokens recorded in [`PendingRequest::owner`].
    next_owner: AtomicU64,
    /// In-flight requests, shared with the bridge actor.
    pending: PendingMap,
}

impl StdioBridgeInner {
    /// Claim the ownership token for one request.
    fn claim_owner(&self) -> u64 {
        self.next_owner.fetch_add(1, Ordering::Relaxed)
    }

    /// Withdraw the pending entry for `id`, but only if this caller still owns
    /// it.
    ///
    /// A call that gives up must not evict a newer request that reused the same
    /// id: evicting it would leave that request to wait out its own timeout
    /// with no entry left to route its response to.
    async fn release(&self, id: &str, owner: u64) {
        let mut map = self.pending.lock().await;
        if map.get(id).is_some_and(|entry| entry.owner == owner) {
            map.remove(id);
        }
    }
}

/// Shared, clone-able handle to the stdio bridge.
#[derive(Clone)]
struct StdioBridge {
    inner: Arc<StdioBridgeInner>,
}

impl StdioBridge {
    /// Send a JSON-RPC request and wait for the response.
    ///
    /// The response is only returned when the child echoes the id we sent. A
    /// child that answers under a different id would otherwise have its payload
    /// delivered to an unrelated caller, so a mismatch fails closed.
    async fn call(&self, req: JsonRpcRequest) -> anyhow::Result<JsonRpcResponse> {
        let expected_id = request_id_key(req.id.as_ref()).ok_or_else(|| {
            anyhow::anyhow!("request is missing an id; cannot correlate response")
        })?;
        let owner = self.inner.claim_owner();
        let (resp_tx, resp_rx) = oneshot::channel();
        self.inner
            .tx
            .send(BridgeRequest {
                message: JsonRpcMessage::Request(req),
                response_tx: Some(resp_tx),
                owner,
            })
            .await
            .map_err(|_| anyhow::anyhow!("bridge actor has shut down"))?;
        // Wait no longer than the configured bound: a child that never answers
        // must not pin the HTTP request open forever. `Ok(Err(_))` means the
        // sender was dropped, which only happens when the child (or the whole
        // actor) went away without answering.
        let response = match self.inner.response_timeout {
            Some(limit) => match tokio::time::timeout(limit, resp_rx).await {
                Ok(outcome) => outcome.map_err(|_| response_channel_dropped(&expected_id)),
                Err(_) => {
                    // Give up on this call and stop owning the id, so the next
                    // request that reuses it is not rejected as a duplicate.
                    self.inner.release(&expected_id, owner).await;
                    Err(anyhow::anyhow!(
                        "bridge timed out after {limit:?} waiting for response id {expected_id:?}"
                    ))
                }
            },
            None => resp_rx
                .await
                .map_err(|_| response_channel_dropped(&expected_id)),
        }?;
        // Defence in depth: responses are routed by id, so a payload can only
        // reach the caller that filed that id. Re-check before returning so a
        // future refactor of the routing cannot silently break that invariant.
        let delivered_id = request_id_key(response.id.as_ref());
        if delivered_id.as_deref() != Some(expected_id.as_str()) {
            anyhow::bail!(
                "transport desync: expected JSON-RPC response id {expected_id:?}, got {}",
                delivered_id.unwrap_or_else(|| "<missing>".to_string()),
            );
        }
        Ok(response)
    }

    /// Send a JSON-RPC notification (fire and forget).
    async fn notify(&self, notif: JsonRpcNotification) -> anyhow::Result<()> {
        self.inner
            .tx
            .send(BridgeRequest {
                message: JsonRpcMessage::Notification(notif),
                response_tx: None,
                // Notifications are never filed as pending, so the token is
                // claimed only to keep the request shape uniform.
                owner: self.inner.claim_owner(),
            })
            .await
            .map_err(|_| anyhow::anyhow!("bridge actor has shut down"))?;
        Ok(())
    }
}

/// Spawn the child stdio MCP server and return it.
fn spawn_child(cmd: &str) -> anyhow::Result<Child> {
    let (program, args) = parse_command(cmd)?;
    #[cfg(windows)]
    let mut command = if {
        let program_lower = program.to_ascii_lowercase();
        program_lower.ends_with(".bat") || program_lower.ends_with(".cmd")
    } {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(&program).args(&args);
        command
    } else {
        let mut command = Command::new(&program);
        command.args(&args);
        command
    };

    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new(&program);
        command.args(&args);
        command
    };

    let child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .with_context(|| format!("failed to spawn stdio MCP server: {cmd}"))?;
    info!("Spawned stdio MCP server: {} {:?}", program, args);
    Ok(child)
}

/// Actor loop: read lines from child stdout and route responses back to callers.
///
/// `pending` is owned by [`StdioBridgeInner`] and handed in here so the actor
/// keeps the same in-flight map across child restarts.
async fn run_bridge_actor(
    cmd: String,
    mut rx: mpsc::Receiver<BridgeRequest>,
    restart_on_exit: bool,
    max_restarts: u32,
    pending: PendingMap,
) {
    let mut restart_count = 0u32;
    let mut backoff = Duration::from_millis(200);

    'outer: loop {
        let child = match spawn_child(&cmd) {
            Ok(c) => c,
            Err(e) => {
                error!("Failed to spawn stdio MCP server: {e}");
                if !restart_on_exit {
                    break;
                }
                if max_restarts > 0 && restart_count >= max_restarts {
                    error!("Max restarts ({max_restarts}) exceeded; bridge actor shutting down");
                    break;
                }
                restart_count += 1;
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
                continue;
            }
        };

        // Reset backoff on successful spawn
        backoff = Duration::from_millis(200);

        let mut stdin: ChildStdin = child.stdin.expect("stdin must be piped");
        let stdout = child.stdout.expect("stdout must be piped");
        let mut reader = BufReader::new(stdout).lines();

        // In-flight request map: request id → the caller waiting on it.
        // Restarting the child does not answer the calls that were in flight,
        // so the map is cleared on exit (below) rather than recreated here.
        let pending_clone = pending.clone();

        // Spawn a task to read lines from child stdout and route responses
        let mut read_task = tokio::spawn(async move {
            while let Ok(Some(line)) = reader.next_line().await {
                debug!(line = %line, "stdio<");
                match serde_json::from_str::<JsonRpcMessage>(&line) {
                    Ok(JsonRpcMessage::Response(resp)) => {
                        // Only deliver to the caller that sent this exact id.
                        let id_key = request_id_key(resp.id.as_ref());
                        let mut map = pending_clone.lock().await;
                        if let Some(entry) = id_key.as_ref().and_then(|key| map.remove(key)) {
                            let _ = entry.tx.send(resp);
                        } else {
                            // The child answered an id nobody is waiting on, so
                            // this payload belongs to no call the bridge can
                            // name: the id was either already answered or was
                            // never issued. Drop it and keep reading.
                            //
                            // Nothing else here is safe. Failing the in-flight
                            // calls instead looks stricter but manufactures a
                            // desync: the child's own responses then arrive one
                            // behind the freshly filed requests, so every later
                            // call trips the same check and a healthy child is
                            // desynced for good. Ending the read loop strands
                            // every later call (each stalling for the full
                            // timeout) and throws away the child's session
                            // state on restart. The invariant that matters —
                            // never deliver another call's payload — is held by
                            // the id-keyed routing above and re-checked in
                            // `StdioBridge::call`, so dropping costs nothing.
                            warn!(
                                response_id = ?id_key,
                                outstanding = map.len(),
                                "stdio response id matches no pending request; dropping it"
                            );
                        }
                    }
                    Ok(JsonRpcMessage::Notification(notif)) => {
                        debug!(method = %notif.method, "stdio notification from child");
                    }
                    Ok(JsonRpcMessage::Request(_)) => {
                        // Server-initiated requests (elicitation, logging) — ignore for now
                    }
                    Err(e) => {
                        warn!("Failed to parse stdio line as JSON-RPC: {e} | line={line}");
                    }
                }
            }
        });

        // Process requests from HTTP handlers
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(bridge_req) = msg else {
                        // Channel closed — shut down. No request can reach the
                        // child any more, so nothing can answer what is left.
                        read_task.abort();
                        pending.lock().await.clear();
                        break 'outer;
                    };
                    let owner = bridge_req.owner;
                    match bridge_req.message {
                        JsonRpcMessage::Request(req) => {
                            let Some(id_key) = request_id_key(req.id.as_ref()) else {
                                warn!("Request missing id; cannot route response");
                                continue;
                            };
                            if let Some(resp_tx) = bridge_req.response_tx {
                                // A caller whose wait bound expired while the
                                // actor was backpressured in `stdin.write_all`
                                // has already dropped its receiver: `release()`
                                // was a no-op because this request had not been
                                // filed yet. Filing it now would leave an entry
                                // nobody is waiting on -- blocking the id
                                // against a fresh call and, if that call reuses
                                // the id, letting this abandoned call's late
                                // response be delivered to the wrong caller.
                                // Drop the request instead, and do not forward
                                // it so the child never produces an orphan
                                // response for an abandoned call.
                                if resp_tx.is_closed() {
                                    warn!(
                                        request_id = %id_key,
                                        "caller gave up before the request was filed; dropping it"
                                    );
                                    continue;
                                }
                                let mut map = pending.lock().await;
                                if map.contains_key(&id_key) {
                                    // Two live calls want the same id. Filing
                                    // the newer one would evict the older
                                    // sender, which kills that caller with a
                                    // "dropped the channel" error and lets the
                                    // child's single response answer whichever
                                    // call it pleases. Reject the newer request
                                    // instead, and do not forward it: an
                                    // unrequested response is worse than a
                                    // refused request.
                                    warn!(
                                        request_id = %id_key,
                                        "duplicate JSON-RPC request id while an earlier call is still in flight; rejecting it"
                                    );
                                    drop(map);
                                    let _ = resp_tx.send(unforwardable_request(
                                        req.id.clone(),
                                        format!(
                                            "duplicate request id {id_key:?}: an earlier request with this id is still in flight"
                                        ),
                                    ));
                                    continue;
                                }
                                map.insert(id_key, PendingRequest { owner, tx: resp_tx });
                            }
                            let line = match serde_json::to_string(&req) {
                                Ok(s) => format!("{s}\n"),
                                Err(e) => {
                                    error!("Failed to serialize request: {e}");
                                    continue;
                                }
                            };
                            debug!(line = %line.trim(), "stdio>");
                            if let Err(e) = stdin.write_all(line.as_bytes()).await {
                                error!("Failed to write to child stdin: {e}");
                                read_task.abort();
                                // This child is gone and its reader is
                                // aborted, so nothing in flight can be
                                // answered any more — not just the request
                                // that failed to write. Dropping the senders
                                // fails every call now; leaving them would
                                // strand each one for the full response
                                // bound, and hold its id against the
                                // duplicate check the whole time.
                                pending.lock().await.clear();
                                break;
                            }
                        }
                        JsonRpcMessage::Notification(notif) => {
                            let line = match serde_json::to_string(&notif) {
                                Ok(s) => format!("{s}\n"),
                                Err(e) => {
                                    error!("Failed to serialize notification: {e}");
                                    continue;
                                }
                            };
                            debug!(line = %line.trim(), "stdio>");
                            let _ = stdin.write_all(line.as_bytes()).await;
                        }
                        JsonRpcMessage::Response(_) => {
                            warn!("HTTP side sent a Response frame to bridge — ignoring");
                        }
                    }
                }
                result = &mut read_task => {
                    // Child process exited (stdout closed)
                    let _ = result; // ignore JoinHandle result
                    info!("stdio MCP server exited");
                    // This child can no longer answer anything, so every call
                    // in flight fails now instead of waiting out the response
                    // bound. Dropping the senders is what fails them.
                    pending.lock().await.clear();
                    break;
                }
            }
        }

        if !restart_on_exit {
            info!("restart_on_exit=false; bridge actor shutting down");
            break;
        }
        if max_restarts > 0 && restart_count >= max_restarts {
            error!("Max restarts ({max_restarts}) exceeded; bridge actor shutting down");
            break;
        }
        restart_count += 1;
        warn!("stdio MCP server exited; restarting (attempt {restart_count}) after {backoff:?}");
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

// ── Axum app state ────────────────────────────────────────────────────────────

#[derive(Clone)]
struct BridgeState {
    bridge: StdioBridge,
    expose_sse: bool,
}

// ── HTTP handlers ─────────────────────────────────────────────────────────────

/// POST /mcp — receive a JSON-RPC request, forward to stdio, return response.
/// For streaming clients, this returns a JSON body (simplified Streamable HTTP).
async fn handle_mcp_post(
    State(state): State<BridgeState>,
    _headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // MCP JSON-RPC: messages without an "id" field are notifications (fire-and-forget).
    // We must check this before attempting untagged deserialization because serde
    // may parse a notification as a Request with id=None.
    let is_notification = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("id").cloned())
        .is_none();

    if is_notification {
        if let Ok(notif) = serde_json::from_slice::<JsonRpcNotification>(&body) {
            let _ = state.bridge.notify(notif).await;
        }
        return Response::builder()
            .status(StatusCode::ACCEPTED)
            .body(Body::empty())
            .unwrap();
    }

    let msg: JsonRpcMessage = match serde_json::from_slice(&body) {
        Ok(m) => m,
        Err(e) => {
            let err_body = serde_json::json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {"code": -32700, "message": format!("Parse error: {e}")}
            });
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&err_body).unwrap()))
                .unwrap();
        }
    };

    match msg {
        JsonRpcMessage::Request(req) => match state.bridge.call(req).await {
            Ok(resp) => {
                let body = serde_json::to_vec(&resp).unwrap_or_default();
                Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap()
            }
            Err(e) => {
                let err_body = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {"code": -32603, "message": format!("Bridge error: {e}")}
                });
                Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&err_body).unwrap()))
                    .unwrap()
            }
        },
        JsonRpcMessage::Notification(notif) => {
            let _ = state.bridge.notify(notif).await;
            Response::builder()
                .status(StatusCode::ACCEPTED)
                .body(Body::empty())
                .unwrap()
        }
        JsonRpcMessage::Response(_) => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("Unexpected response frame"))
            .unwrap(),
    }
}

/// GET /sse — legacy SSE endpoint. Opens an SSE stream; messages from the
/// stdio server are forwarded as SSE events.
///
/// For the legacy SSE transport the client sends a separate POST to `/sse`
/// with the JSON-RPC request and we forward that through the bridge.
async fn handle_sse_post(
    State(state): State<BridgeState>,
    _headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // Reuse streamable HTTP POST logic for legacy SSE POST.
    handle_mcp_post(State(state), _headers, body).await
}

/// GET /health — liveness probe.
async fn handle_health() -> impl axum::response::IntoResponse {
    axum::Json(serde_json::json!({"ok": true, "transport": "stdio-bridge"}))
}

/// GET /mcp — Streamable HTTP GET (SSE upgrade for server-initiated messages).
/// Currently returns a minimal SSE stream that sends a keepalive ping.
async fn handle_mcp_get(
    State(_state): State<BridgeState>,
    _query: Query<HashMap<String, String>>,
) -> Response {
    use tokio_stream::wrappers::ReceiverStream;

    let (tx, rx) = mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(16);

    // Send a keepalive every 15s so the client doesn't time out.
    tokio::spawn(async move {
        loop {
            let ping = b"event: ping\ndata: {}\n\n";
            if tx
                .send(Ok(axum::body::Bytes::from_static(ping)))
                .await
                .is_err()
            {
                break;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });

    let stream = ReceiverStream::new(rx);
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap()
}

// ── Build the axum router ─────────────────────────────────────────────────────

#[cfg(test)]
fn build_router(state: BridgeState) -> Router {
    build_router_with_body_limit(state, DEFAULT_MAX_REQUEST_BODY_BYTES)
}

fn build_router_with_body_limit(state: BridgeState, max_request_body_bytes: usize) -> Router {
    let mut router = Router::new()
        .route("/mcp", post(handle_mcp_post))
        .route("/mcp", get(handle_mcp_get))
        .route("/health", get(handle_health));

    if state.expose_sse {
        router = router.route("/sse", post(handle_sse_post));
    }

    router
        .with_state(state)
        .layer(DefaultBodyLimit::disable())
        .layer(RequestBodyLimitLayer::new(max_request_body_bytes))
        .layer(CorsLayer::permissive())
}

// ── Entry point ───────────────────────────────────────────────────────────────

/// Run the translate bridge. Does not return until a shutdown signal is received.
pub async fn run(args: TranslateArgs) -> anyhow::Result<()> {
    // `server_name` is forwarded into the gateway registration entry,
    // so slim builds without `gateway-auto` never read it.
    #[cfg(feature = "gateway-auto")]
    let server_name = args
        .server_name
        .clone()
        .unwrap_or_else(|| format!("translate-{}", args.app_type));

    // ── Start stdio bridge actor ──────────────────────────────────────────
    let (tx, rx) = mpsc::channel::<BridgeRequest>(128);
    let cmd_clone = args.stdio.clone();
    let restart = args.restart_on_exit;
    let max_restarts = args.max_restarts;
    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    let actor_pending = pending.clone();
    tokio::spawn(async move {
        run_bridge_actor(cmd_clone, rx, restart, max_restarts, actor_pending).await;
    });

    let bridge = StdioBridge {
        inner: Arc::new(StdioBridgeInner {
            tx,
            response_timeout: bridge_timeout(args.bridge_timeout_secs),
            next_owner: AtomicU64::new(0),
            pending,
        }),
    };

    // ── Start axum HTTP server ────────────────────────────────────────────
    let state = BridgeState {
        bridge,
        expose_sse: args.expose_sse,
    };
    let router = build_router_with_body_limit(state, args.max_request_body_bytes);

    let bind_addr: std::net::SocketAddr = format!("{}:{}", args.host, args.port)
        .parse()
        .context("Invalid --host / --port")?;
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .context("Failed to bind HTTP listener")?;
    let bound_addr = listener.local_addr()?;
    let bound_port = bound_addr.port();

    info!(
        "translate bridge listening on http://{}:{}/mcp  (app_type={})",
        args.host, bound_port, args.app_type
    );
    if args.expose_sse {
        info!(
            "Legacy SSE endpoint: http://{}:{}/sse",
            args.host, bound_port
        );
    }

    #[cfg(feature = "gateway-auto")]
    let registry_dir_path: Option<PathBuf> = args.registry_dir.as_deref().map(PathBuf::from);

    #[cfg(feature = "gateway-auto")]
    let gateway_host = args
        .gateway_host
        .clone()
        .unwrap_or_else(|| args.host.clone());

    #[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
    let translate_gateway_daemon_options = if should_start_gateway_daemon_guardian(&args) {
        Some(build_translate_gateway_daemon_options(
            &args,
            &server_name,
            registry_dir_path.as_ref(),
            &gateway_host,
        )?)
    } else {
        None
    };

    #[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
    if let Some(opts) = translate_gateway_daemon_options.as_ref() {
        dcc_mcp_sidecar::gateway_daemon::ensure_gateway_running(opts)
            .await
            .map_err(|err| anyhow::anyhow!("ensuring standalone gateway is running: {err}"))?;
        info!(
            port = args.gateway_port,
            "standalone gateway ensured; translate bridge will register as a backend"
        );
    }

    // ── Gateway registration ──────────────────────────────────────────────
    #[cfg(feature = "gateway-auto")]
    let gw_handle_opt = if !args.no_register {
        use dcc_mcp_gateway::{GatewayConfig, GatewayRunner};

        let gateway_cfg = GatewayConfig {
            host: gateway_host,
            gateway_port: gateway_runner_port(&args),
            remote_host: Some(args.gateway_remote_host.clone()),
            remote_gateway_port: args.gateway_remote_port,
            stale_timeout_secs: args.stale_timeout_secs,
            heartbeat_secs: args.heartbeat_secs,
            server_name: server_name.clone(),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            registry_dir: registry_dir_path,
            adapter_dcc: Some(args.app_type.clone()),
            admin_enabled: !args.no_admin,
            admin_path: args.admin_path.clone(),
            ..GatewayConfig::default()
        };

        let runner = GatewayRunner::new(gateway_cfg)
            .map_err(|e| anyhow::anyhow!("Failed to create GatewayRunner: {e}"))?;

        let mut entry = ServiceEntry::new(&args.app_type, &args.host, bound_port);
        entry
            .metadata
            .insert("server_name".to_string(), server_name.clone());
        entry.metadata.insert(
            "mcp_url".to_string(),
            format!("http://{}:{}/mcp", args.host, bound_port),
        );
        entry
            .metadata
            .insert("bridge_type".to_string(), "stdio".to_string());
        entry
            .metadata
            .insert("stdio_command".to_string(), args.stdio.clone());
        stamp_translate_gateway_runtime_metadata(&mut entry, &args);

        let handle = runner
            .start(entry, None)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to start gateway runner: {e}"))?;

        let is_gw = handle.is_gateway;
        if is_gw {
            info!(
                "This translate bridge instance won the gateway port {}",
                args.gateway_port
            );
        } else if cfg!(feature = "gateway-daemon") && args.gateway_port > 0 {
            info!(
                "Registered translate bridge behind daemon gateway at port {}",
                args.gateway_port
            );
        } else {
            info!(
                "Registered translate bridge with gateway at port {}",
                args.gateway_port
            );
        }

        Some(handle)
    } else {
        info!("--no-register: skipping gateway registration");
        None
    };

    #[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
    let gateway_guardian_handle = translate_gateway_daemon_options.clone().map(|opts| {
        dcc_mcp_sidecar::gateway_daemon::spawn_gateway_guardian(
            opts,
            dcc_mcp_sidecar::gateway_daemon::GatewayGuardianSettings::from_env(),
        )
    });

    // Slim builds without `gateway-auto` always behave as `--no-register`:
    // there is no GatewayRunner compiled in. The local HTTP/SSE/Streamable
    // bridge still works; only registration with a gateway is dropped.
    #[cfg(not(feature = "gateway-auto"))]
    let gw_handle_opt: Option<()> = {
        if !args.no_register {
            info!(
                "translate compiled without the `gateway-auto` feature; \
                 skipping gateway registration (--no-register behaviour)"
            );
        } else {
            info!("--no-register: skipping gateway registration");
        }
        None
    };

    // ── PID file ──────────────────────────────────────────────────────────
    let _pid_guard = args
        .pid_file
        .as_deref()
        .map(|path| crate::acquire_pid_file(path, args.force))
        .transpose()?;

    // ── Serve ─────────────────────────────────────────────────────────────
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let serve_handle = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let mut rx = shutdown_rx;
                let _ = rx.changed().await;
            })
            .await
            .expect("HTTP server error");
    });

    // Wait for OS shutdown signal
    let reason = crate::select_shutdown_signal().await?;
    info!(
        reason,
        "Shutdown signal received; stopping translate bridge"
    );

    #[cfg(all(feature = "gateway-auto", feature = "gateway-daemon"))]
    if let Some(handle) = gateway_guardian_handle {
        handle.abort();
    }

    // Drop gateway handle (stops heartbeat). In slim builds this is
    // `Option<()>` and the drop is a no-op; `let _ =` keeps the variable
    // alive until this point without tripping `dropping_copy_types`.
    let _ = gw_handle_opt;

    // Signal HTTP server to stop
    let _ = shutdown_tx.send(true);

    let deadline = Duration::from_secs(args.shutdown_timeout_secs);
    match tokio::time::timeout(deadline, serve_handle).await {
        Ok(_) => info!("Translate bridge shutdown complete"),
        Err(_) => error!(?deadline, "Translate bridge shutdown exceeded deadline"),
    }

    Ok(())
}

#[cfg(all(test, feature = "gateway-auto", feature = "gateway-daemon"))]
mod tests {
    use super::*;

    fn translate_args() -> TranslateArgs {
        TranslateArgs {
            stdio: "echo".to_string(),
            app_type: "external".to_string(),
            expose_streamable_http: true,
            expose_sse: false,
            port: 0,
            host: "127.0.0.1".to_string(),
            no_register: false,
            restart_on_exit: true,
            max_restarts: 10,
            gateway_port: 9765,
            gateway_host: None,
            gateway_remote_host: "127.0.0.1".to_string(),
            gateway_remote_port: 59765,
            no_admin: false,
            admin_path: "/admin".to_string(),
            registry_dir: None,
            stale_timeout_secs: 30,
            heartbeat_secs: 5,
            shutdown_timeout_secs: 10,
            bridge_timeout_secs: DEFAULT_BRIDGE_TIMEOUT_SECS,
            server_name: None,
            pid_file: None,
            force: false,
            max_request_body_bytes: DEFAULT_MAX_REQUEST_BODY_BYTES,
        }
    }

    #[test]
    fn translate_uses_daemon_backed_registration_by_default() {
        let args = translate_args();

        assert!(should_start_gateway_daemon_guardian(&args));
        assert_eq!(
            gateway_runner_port(&args),
            0,
            "daemon-backed translate must register only and avoid embedded gateway election"
        );
    }

    #[test]
    fn translate_daemon_guardian_respects_opt_outs() {
        let mut args = translate_args();
        args.no_register = true;
        assert!(!should_start_gateway_daemon_guardian(&args));
        assert_eq!(gateway_runner_port(&args), 9765);

        args.no_register = false;
        args.gateway_port = 0;
        assert!(!should_start_gateway_daemon_guardian(&args));
        assert_eq!(gateway_runner_port(&args), 0);
    }

    #[test]
    fn translate_gateway_daemon_options_use_shared_registry_and_name() {
        let mut args = translate_args();
        args.registry_dir = Some("C:/dcc-mcp/registry".to_string());

        let registry_dir_path = args.registry_dir.as_deref().map(PathBuf::from);
        let opts = build_translate_gateway_daemon_options(
            &args,
            "translate-filesystem",
            registry_dir_path.as_ref(),
            "127.0.0.1",
        )
        .unwrap();

        assert_eq!(opts.host, "127.0.0.1");
        assert_eq!(opts.port, 9765);
        assert_eq!(
            opts.name.as_deref(),
            Some("gateway-for-translate-filesystem")
        );
        assert_eq!(opts.registry_dir, PathBuf::from("C:/dcc-mcp/registry"));
        assert_eq!(opts.remote_host, "127.0.0.1");
        assert_eq!(opts.remote_port, 59765);
    }

    #[test]
    fn translate_registration_metadata_reports_gateway_guardian_mode() {
        let mut args = translate_args();
        let mut entry = ServiceEntry::new("external", "127.0.0.1", 18812);

        stamp_translate_gateway_runtime_metadata(&mut entry, &args);

        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_RUNTIME_MODE_METADATA_KEY)
                .map(String::as_str),
            Some("daemon-backed")
        );
        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_GUARDIAN_ENABLED_METADATA_KEY)
                .map(String::as_str),
            Some("true")
        );
        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_RECOVERY_DRIVER_METADATA_KEY)
                .map(String::as_str),
            Some(crate::GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN)
        );
        assert_eq!(
            entry
                .metadata
                .get(crate::REGISTRATION_REFRESH_MODE_METADATA_KEY)
                .map(String::as_str),
            Some(crate::REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT)
        );
        assert_eq!(
            entry
                .metadata
                .get(dcc_mcp_transport::discovery::types::SERVER_BINARY_VERSION_METADATA_KEY)
                .map(String::as_str),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            entry
                .metadata
                .get(dcc_mcp_transport::discovery::types::INSTANCE_TYPE_METADATA_KEY)
                .map(String::as_str),
            Some("standalone")
        );

        args.gateway_port = 0;
        stamp_translate_gateway_runtime_metadata(&mut entry, &args);
        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_RUNTIME_MODE_METADATA_KEY)
                .map(String::as_str),
            Some("not_configured")
        );
        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_GUARDIAN_ENABLED_METADATA_KEY)
                .map(String::as_str),
            Some("false")
        );
        assert_eq!(
            entry
                .metadata
                .get(crate::GATEWAY_RECOVERY_DRIVER_METADATA_KEY)
                .map(String::as_str),
            Some(crate::GATEWAY_RECOVERY_DRIVER_NONE)
        );
    }
}

// Response-correlation regression coverage for the bridge. It drives real
// stdio children and lives in its own file so this module stays focused on the
// implementation (and well inside the workspace's 1500-line file budget).
#[cfg(test)]
mod body_limit_tests;
#[cfg(test)]
mod correlation_tests;
