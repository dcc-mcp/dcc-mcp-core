//! Control-plane handler: validates an agent registration and pumps
//! frames in both directions between the agent socket and the routing
//! [`crate::handle::TunnelHandle`].
//!
//! Wire-level shape (per accepted agent connection):
//!
//! 1. Read first frame; reject anything other than `Register`.
//! 2. Validate JWT, protocol version, DCC scope, capacity.
//! 3. Mint `tunnel_id`, build `(TunnelHandle, frame_rx)` pair, register.
//! 4. Send `RegisterAck { ok: true, tunnel_id, public_url }`.
//! 5. Split the socket; spawn a writer task draining `frame_rx`.
//! 6. Read loop: dispatch `Heartbeat` / `Data` / `CloseSession` / `Error`.
//! 7. On EOF or error, evict from the registry, drop the handle so
//!    `frame_rx` closes, and let the writer task wind down.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use uuid::Uuid;

use dcc_mcp_tunnel_protocol::{
    CloseReason, ErrorCode, Frame, RegisterAck, RegisterRequest, auth, frame::PROTOCOL_VERSION,
};

use crate::config::RelayConfig;
use crate::handle::TunnelHandle;
use crate::registry::{TunnelEntry, TunnelRegistry};
use crate::transport::{FrameIoError, read_frame, write_frame};

/// Bound on the agent's outbound queue. Picked to absorb a few jumbo
/// `Data` frames (8 MiB cap each) without unbounded growth, while still
/// applying back-pressure to over-eager frontend clients.
pub const AGENT_FRAME_QUEUE: usize = 32;

/// Bound on each per-session inbox handed back to a frontend client.
pub const SESSION_INBOX_QUEUE: usize = 32;

/// Maximum time the shared per-tunnel `read_loop` waits for a saturated
/// per-session inbox before declaring the session stalled and closing it
/// to preserve sibling sessions (head-of-line isolation).
const SESSION_INBOX_SEND_TIMEOUT: Duration = Duration::from_millis(250);

async fn run_with_optional_timeout<F, T>(
    duration: Duration,
    fut: F,
) -> Result<T, tokio::time::error::Elapsed>
where
    F: Future<Output = T>,
{
    if duration.is_zero() {
        Ok(fut.await)
    } else {
        tokio::time::timeout(duration, fut).await
    }
}

/// Drive a freshly-accepted agent connection through registration and
/// then loop on its read half until disconnect. Errors are logged, never
/// propagated — the relay treats per-tunnel failures as routine churn.
pub async fn handle_agent<S>(stream: S, registry: Arc<TunnelRegistry>, config: Arc<RelayConfig>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut reader, mut writer) = tokio::io::split(stream);

    let req =
        match run_with_optional_timeout(config.handshake_timeout, read_frame(&mut reader)).await {
            Ok(Ok(Some(Frame::Register(req)))) => req,
            Ok(Ok(Some(other))) => {
                let _ = reject(
                    &mut writer,
                    config.handshake_timeout,
                    ErrorCode::ProtocolMismatch,
                    format!("expected Register first, got {other:?}"),
                )
                .await;
                return;
            }
            Ok(Ok(None)) => {
                debug!("agent closed before sending Register");
                return;
            }
            Ok(Err(e)) => {
                warn!(error = %e, "failed to read Register frame");
                return;
            }
            Err(_) => {
                warn!("timed out waiting for agent Register frame");
                return;
            }
        };

    let accepted = match accept(&mut writer, &req, &registry, &config).await {
        Some(acc) => acc,
        None => return,
    };
    let Accepted {
        tunnel_id,
        handle,
        mut frame_rx,
    } = accepted;
    info!(%tunnel_id, dcc = %req.dcc, "tunnel registered");

    let writer_task = {
        let tunnel_id = tunnel_id.clone();
        let cancel = handle.cancel_token().clone();
        tokio::spawn(async move {
            loop {
                let maybe_frame = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        debug!(%tunnel_id, "agent writer cancelled");
                        break;
                    }
                    res = frame_rx.recv() => res,
                };
                let Some(frame) = maybe_frame else {
                    break;
                };
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        debug!(%tunnel_id, "agent writer cancelled mid-write");
                        break;
                    }
                    res = write_frame(&mut writer, &frame) => {
                        if let Err(e) = res {
                            warn!(%tunnel_id, error = %e, "agent writer failed");
                            cancel.cancel();
                            return;
                        }
                    }
                }
            }
            let _ = writer.shutdown().await;
        })
    };

    if let Err(e) = read_loop(
        &mut reader,
        &handle,
        &registry,
        &tunnel_id,
        config.stale_timeout,
    )
    .await
    {
        debug!(%tunnel_id, error = %e, "agent read loop terminated");
    }

    // Cancel tasks, drop all session inboxes, and remove the registry row
    // so both `writer_task` and any attached frontend sessions exit promptly.
    handle.cancel();
    handle.close_all_sessions();
    drop(handle);
    let removed = registry.remove(&tunnel_id);
    let _ = writer_task.await;
    if removed.is_some() {
        info!(%tunnel_id, "tunnel evicted");
    }
}

struct Accepted {
    tunnel_id: String,
    handle: Arc<TunnelHandle>,
    frame_rx: mpsc::Receiver<Frame>,
}

async fn accept<W>(
    writer: &mut W,
    req: &RegisterRequest,
    registry: &Arc<TunnelRegistry>,
    config: &Arc<RelayConfig>,
) -> Option<Accepted>
where
    W: AsyncWrite + Unpin,
{
    if req.protocol_version != PROTOCOL_VERSION {
        let _ = reject(
            writer,
            config.handshake_timeout,
            ErrorCode::ProtocolMismatch,
            format!(
                "agent protocol_version={} relay={}",
                req.protocol_version, PROTOCOL_VERSION
            ),
        )
        .await;
        return None;
    }
    let claims = match auth::validate(&req.token, &config.jwt_secret) {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e, dcc = %req.dcc, "agent token rejected");
            let _ = reject(
                writer,
                config.handshake_timeout,
                ErrorCode::AuthFailed,
                e.to_string(),
            )
            .await;
            return None;
        }
    };
    if !claims.allowed_dcc.is_empty() && !claims.allowed_dcc.iter().any(|d| d == &req.dcc) {
        let _ = reject(
            writer,
            config.handshake_timeout,
            ErrorCode::DccNotAllowed,
            format!("token only allows: {}", claims.allowed_dcc.join(", ")),
        )
        .await;
        return None;
    }
    if config.max_tunnels != 0 && registry.len() >= config.max_tunnels {
        let _ = reject(
            writer,
            config.handshake_timeout,
            ErrorCode::Internal,
            format!("relay at capacity ({} tunnels)", config.max_tunnels),
        )
        .await;
        return None;
    }
    let tunnel_id = Uuid::new_v4().simple().to_string();
    let public_url = format!("{}/tunnel/{}", config.base_url, tunnel_id);
    let (frame_tx, frame_rx) = mpsc::channel::<Frame>(AGENT_FRAME_QUEUE);
    let handle = Arc::new(TunnelHandle::new(frame_tx));
    let entry = TunnelEntry {
        tunnel_id: tunnel_id.clone(),
        dcc: req.dcc.clone(),
        capabilities: req.capabilities.clone(),
        instance_id: req.instance_id.clone(),
        capabilities_fingerprint: req.capabilities_fingerprint.clone(),
        adapter_version: req.adapter_version.clone(),
        scene: req.scene.clone(),
        public_url: public_url.clone(),
        agent_version: req.agent_version.clone(),
        registered_at: Instant::now(),
        last_heartbeat: RwLock::new(Instant::now()),
        handle: Arc::clone(&handle),
    };
    registry.insert(entry);
    let ack = Frame::RegisterAck(RegisterAck {
        ok: true,
        tunnel_id: Some(tunnel_id.clone()),
        public_url: Some(public_url),
        error_code: None,
        message: None,
    });
    match run_with_optional_timeout(config.handshake_timeout, write_frame(writer, &ack)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            warn!(error = %e, "failed to write RegisterAck");
            registry.remove(&tunnel_id);
            return None;
        }
        Err(_) => {
            warn!(%tunnel_id, "timed out writing RegisterAck");
            registry.remove(&tunnel_id);
            return None;
        }
    }
    Some(Accepted {
        tunnel_id,
        handle,
        frame_rx,
    })
}

async fn reject<W>(
    writer: &mut W,
    handshake_timeout: Duration,
    code: ErrorCode,
    message: String,
) -> Result<(), FrameIoError>
where
    W: AsyncWrite + Unpin,
{
    let frame = Frame::RegisterAck(RegisterAck {
        ok: false,
        tunnel_id: None,
        public_url: None,
        error_code: Some(code),
        message: Some(message),
    });
    match run_with_optional_timeout(handshake_timeout, write_frame(writer, &frame)).await {
        Ok(res) => res?,
        Err(_) => {
            return Err(FrameIoError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out writing rejection RegisterAck",
            )));
        }
    }
    let _ = run_with_optional_timeout(handshake_timeout, writer.shutdown()).await;
    Ok(())
}

async fn read_loop<R>(
    reader: &mut R,
    handle: &Arc<TunnelHandle>,
    registry: &Arc<TunnelRegistry>,
    tunnel_id: &str,
    stale_timeout: Duration,
) -> Result<(), FrameIoError>
where
    R: AsyncRead + Unpin,
{
    let cancel = handle.cancel_token().clone();
    loop {
        let read_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                debug!(%tunnel_id, "agent read loop cancelled");
                return Ok(());
            }
            res = run_with_optional_timeout(stale_timeout, read_frame(reader)) => match res {
                Ok(inner) => inner,
                Err(_) => {
                    debug!(%tunnel_id, "agent read loop idle timeout");
                    return Ok(());
                }
            },
        };
        let Some(frame) = read_res? else {
            return Ok(());
        };
        match frame {
            Frame::Heartbeat => {
                if let Some(entry) = registry.get(tunnel_id) {
                    entry.touch();
                }
                let _ = handle.try_send(Frame::Heartbeat);
            }
            Frame::Data {
                session_id,
                payload,
            } => {
                if let Some(entry) = registry.get(tunnel_id) {
                    entry.touch();
                }
                if let Some(inbox) = handle.session_inbox(session_id) {
                    let send_failed = match inbox.try_send(payload) {
                        Ok(()) => false,
                        Err(mpsc::error::TrySendError::Closed(_)) => true,
                        Err(mpsc::error::TrySendError::Full(payload)) => !matches!(
                            tokio::time::timeout(SESSION_INBOX_SEND_TIMEOUT, inbox.send(payload))
                                .await,
                            Ok(Ok(()))
                        ),
                    };
                    if send_failed {
                        debug!(%tunnel_id, session_id, "session inbox stalled or closed; closing session");
                        handle.close_session(session_id);
                        let _ = handle.try_send(Frame::CloseSession {
                            session_id,
                            reason: CloseReason::IdleTimeout,
                        });
                    }
                }
            }
            Frame::CloseSession { session_id, .. } => {
                if let Some(entry) = registry.get(tunnel_id) {
                    entry.touch();
                }
                handle.close_session(session_id);
            }
            Frame::Error { code, message, .. } => {
                if let Some(entry) = registry.get(tunnel_id) {
                    entry.touch();
                }
                warn!(%tunnel_id, ?code, %message, "agent reported error");
            }
            other => debug!(%tunnel_id, ?other, "unexpected frame from agent; ignoring"),
        }
    }
}
