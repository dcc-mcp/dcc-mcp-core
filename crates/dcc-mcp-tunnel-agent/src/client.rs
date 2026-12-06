//! Long-running agent loop: connect → register → multiplex sessions.
//!
//! One agent process owns one [`AgentClient`]. The current MVP runs a
//! single registration attempt; the [`crate::ReconnectPolicy`] field on
//! [`crate::AgentConfig`] is wired through but the back-off loop itself
//! lands in PR 5 of #504. Tests drive [`run_once`] directly so they can
//! assert on the registration outcome without retry timing noise.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dashmap::DashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, info, warn};

use dcc_mcp_tunnel_protocol::{
    CloseReason, Frame, RegisterAck, RegisterRequest, SessionId, frame::PROTOCOL_VERSION,
};

use crate::AgentConfig;
use crate::transport::{FrameIoError, read_frame, write_frame};

const AGENT_FRAME_QUEUE: usize = 32;
const SESSION_INBOX_QUEUE: usize = 32;
const READ_CHUNK: usize = 32 * 1024;
const SESSION_INBOX_SEND_TIMEOUT: Duration = Duration::from_millis(250);
const HEARTBEAT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct TeardownGuard {
    tunnel_abort_tx: watch::Sender<bool>,
    sessions: Arc<DashMap<SessionId, SessionEntry>>,
}

impl Drop for TeardownGuard {
    fn drop(&mut self) {
        let _ = self.tunnel_abort_tx.send(true);
        self.sessions.clear();
    }
}

struct ActiveSessionGuard(Arc<AtomicUsize>);

impl ActiveSessionGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        if limit == 0 {
            counter.fetch_add(1, Ordering::Relaxed);
            return Some(Self(Arc::clone(counter)));
        }
        let mut cur = counter.load(Ordering::Acquire);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Self(Arc::clone(counter))),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for ActiveSessionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

struct SessionEntry {
    tx: mpsc::Sender<Vec<u8>>,
    force_abort_tx: watch::Sender<bool>,
}

async fn wait_aborted(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    if rx.wait_for(|&aborted| aborted).await.is_err() && !*rx.borrow() {
        // Senders dropped while still `false` (e.g. `CloseReason::ClientGone`
        // half-close removes the dispatch entry while keeping `bridge_session`
        // alive to stream the backend response).
        std::future::pending::<()>().await;
    }
}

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

struct OutboundFrame {
    frame: Frame,
    written_tx: Option<oneshot::Sender<()>>,
}

impl OutboundFrame {
    fn plain(frame: Frame) -> Self {
        Self {
            frame,
            written_tx: None,
        }
    }
}

fn spawn_close_session(
    frame_tx: mpsc::Sender<OutboundFrame>,
    session_id: SessionId,
    reason: CloseReason,
) {
    tokio::spawn(async move {
        let _ = tokio::time::timeout(
            HEARTBEAT_WRITE_TIMEOUT,
            frame_tx.send(OutboundFrame::plain(Frame::CloseSession {
                session_id,
                reason,
            })),
        )
        .await;
    });
}

/// Outcome of a single registration attempt — surfaced to tests + the
/// future reconnect loop.
#[derive(Debug)]
pub struct Registered {
    /// Tunnel id minted by the relay.
    pub tunnel_id: String,
    /// Public URL the relay told us to advertise.
    pub public_url: Option<String>,
}

/// Run one full session: dial relay → register → multiplex → return on
/// disconnect. Errors are surfaced to the caller so the reconnect loop
/// can decide whether to retry.
pub async fn run_once(config: AgentConfig) -> Result<Registered, ClientError> {
    let stream = run_with_optional_timeout(
        config.connect_timeout,
        TcpStream::connect(&config.relay_url),
    )
    .await
    .map_err(|_| ClientError::Timeout("relay connect"))?
    .map_err(ClientError::Connect)?;
    let (mut reader, mut writer) = tokio::io::split(stream);

    let req = RegisterRequest {
        protocol_version: PROTOCOL_VERSION,
        token: config.token.clone(),
        dcc: config.dcc.clone(),
        capabilities: config.capabilities.clone(),
        agent_version: config.agent_version.clone(),
        instance_id: config.instance_id.clone(),
        capabilities_fingerprint: config.capabilities_fingerprint.clone(),
        adapter_version: config.adapter_version.clone(),
        scene: config.scene.clone(),
    };
    run_with_optional_timeout(
        config.handshake_timeout,
        write_frame(&mut writer, &Frame::Register(req)),
    )
    .await
    .map_err(|_| ClientError::Timeout("relay handshake write"))??;

    let ack = match run_with_optional_timeout(config.handshake_timeout, read_frame(&mut reader))
        .await
        .map_err(|_| ClientError::Timeout("relay handshake read"))??
    {
        Some(Frame::RegisterAck(ack)) => ack,
        other => {
            return Err(ClientError::HandshakeProtocol(format!(
                "expected RegisterAck, got {other:?}"
            )));
        }
    };
    if !ack.ok {
        return Err(ClientError::Rejected(ack));
    }
    let tunnel_id = ack
        .tunnel_id
        .clone()
        .ok_or_else(|| ClientError::HandshakeProtocol("ack ok=true but tunnel_id None".into()))?;
    info!(%tunnel_id, "agent registered with relay");

    // Per-session inbound channels — populated when the relay sends
    // `OpenSession`; drained by the per-session bridging task.
    let sessions: Arc<DashMap<SessionId, SessionEntry>> = Arc::new(DashMap::new());
    let active_sessions = Arc::new(AtomicUsize::new(0));

    let (tunnel_abort_tx, mut tunnel_abort_rx) = watch::channel(false);
    let _teardown_guard = TeardownGuard {
        tunnel_abort_tx: tunnel_abort_tx.clone(),
        sessions: Arc::clone(&sessions),
    };

    let (frame_tx, mut frame_rx) = mpsc::channel::<OutboundFrame>(AGENT_FRAME_QUEUE);
    let (writer_err_tx, mut writer_err_rx) = oneshot::channel::<ClientError>();
    let _writer_guard = {
        let mut writer_abort_rx = tunnel_abort_rx.clone();
        let writer_abort_tx = tunnel_abort_tx.clone();
        let tunnel_data_write_timeout = if config.backend_write_timeout.is_zero() {
            Duration::ZERO
        } else {
            // Keep `backend_write_timeout` as a per-session budget in `relay_pump`;
            // the shared tunnel writer must tolerate at least `HEARTBEAT_WRITE_TIMEOUT`
            // so a short per-session timeout never tears down sibling sessions on
            // transient back-pressure, while still honoring larger values (e.g. 10 s).
            HEARTBEAT_WRITE_TIMEOUT.max(config.backend_write_timeout)
        };
        let handle = tokio::spawn(async move {
            let mut writer_err_tx = Some(writer_err_tx);
            loop {
                let maybe_frame = tokio::select! {
                    biased;
                    _ = wait_aborted(&mut writer_abort_rx) => break,
                    res = frame_rx.recv() => res,
                };
                let Some(outbound) = maybe_frame else {
                    break;
                };
                if outbound
                    .written_tx
                    .as_ref()
                    .is_some_and(|tx| tx.is_closed())
                {
                    // The session's `backend_write_timeout` already expired while
                    // this frame was queued; drop it instead of writing stale
                    // session data after the session was closed.
                    continue;
                }
                let frame_write_timeout = match &outbound.frame {
                    Frame::Data { .. } => tunnel_data_write_timeout,
                    _ => HEARTBEAT_WRITE_TIMEOUT,
                };
                let write_res = tokio::select! {
                    biased;
                    _ = wait_aborted(&mut writer_abort_rx) => break,
                    res = run_with_optional_timeout(
                        frame_write_timeout,
                        write_frame(&mut writer, &outbound.frame),
                    ) => res,
                };
                match write_res {
                    Ok(Ok(())) => {
                        if let Some(tx) = outbound.written_tx {
                            let _ = tx.send(());
                        }
                    }
                    Ok(Err(e)) => {
                        debug!(error = %e, "relay frame write failed");
                        if let Some(tx) = writer_err_tx.take() {
                            let _ = tx.send(ClientError::Transport(e));
                        }
                        let _ = writer_abort_tx.send(true);
                        break;
                    }
                    Err(_) => {
                        warn!("relay frame write timed out");
                        if let Some(tx) = writer_err_tx.take() {
                            let _ = tx.send(ClientError::Timeout("relay frame write"));
                        }
                        let _ = writer_abort_tx.send(true);
                        break;
                    }
                }
            }
            let _ = writer.shutdown().await;
        });
        AbortOnDrop(handle)
    };

    let (hb_err_tx, mut hb_err_rx) = oneshot::channel::<ClientError>();
    let _heartbeat_guard = if !config.heartbeat_interval.is_zero() {
        let hb_frame_tx = frame_tx.clone();
        let hb_abort_tx = tunnel_abort_tx.clone();
        let interval = config.heartbeat_interval;
        let handle = tokio::spawn(async move {
            let mut hb_err_tx = Some(hb_err_tx);
            let start = tokio::time::Instant::now() + interval;
            let mut ticker = tokio::time::interval_at(start, interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let send_res = tokio::time::timeout(
                    HEARTBEAT_WRITE_TIMEOUT,
                    hb_frame_tx.send(OutboundFrame::plain(Frame::Heartbeat)),
                )
                .await;
                match send_res {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => {
                        debug!("heartbeat enqueue failed: writer closed");
                        let _ = hb_abort_tx.send(true);
                        break;
                    }
                    Err(_) => {
                        warn!("heartbeat write timed out");
                        if let Some(tx) = hb_err_tx.take() {
                            let _ = tx.send(ClientError::Timeout("relay heartbeat write"));
                        }
                        let _ = hb_abort_tx.send(true);
                        break;
                    }
                }
            }
        });
        Some(AbortOnDrop(handle))
    } else {
        drop(hb_err_tx);
        None
    };

    let local_target = config.local_target.clone();
    let sessions_for_dispatch = Arc::clone(&sessions);

    loop {
        let maybe_frame = tokio::select! {
            biased;
            _ = wait_aborted(&mut tunnel_abort_rx) => {
                let err = hb_err_rx
                    .try_recv()
                    .ok()
                    .or_else(|| writer_err_rx.try_recv().ok())
                    .unwrap_or(ClientError::Timeout("relay heartbeat write"));
                return Err(err);
            }
            res = run_with_optional_timeout(config.read_timeout, read_frame(&mut reader)) => {
                res.map_err(|_| ClientError::Timeout("relay read"))??
            }
        };
        let Some(frame) = maybe_frame else {
            break;
        };
        match frame {
            Frame::OpenSession { session_id, .. } => {
                let Some(active_guard) = ActiveSessionGuard::try_acquire(
                    &active_sessions,
                    config.max_concurrent_sessions,
                ) else {
                    warn!(
                        session_id,
                        limit = config.max_concurrent_sessions,
                        "concurrent session limit reached; rejecting session"
                    );
                    spawn_close_session(frame_tx.clone(), session_id, CloseReason::Error);
                    continue;
                };
                let (tx, rx) = mpsc::channel::<Vec<u8>>(SESSION_INBOX_QUEUE);
                let (force_abort_tx, force_abort_rx) = watch::channel(false);
                sessions_for_dispatch.insert(session_id, SessionEntry { tx, force_abort_tx });
                let local_target = local_target.clone();
                let session_frame_tx = frame_tx.clone();
                let sessions = Arc::clone(&sessions_for_dispatch);
                let tunnel_abort_rx = tunnel_abort_rx.clone();
                let timeouts = SessionTimeouts {
                    connect: config.connect_timeout,
                    backend_write: config.backend_write_timeout,
                };
                tokio::spawn(async move {
                    let _active_guard = active_guard;
                    if let Err(e) = bridge_session(
                        session_id,
                        &local_target,
                        timeouts,
                        rx,
                        session_frame_tx,
                        force_abort_rx,
                        tunnel_abort_rx,
                    )
                    .await
                    {
                        debug!(session_id, error = %e, "session bridge ended");
                    }
                    sessions.remove(&session_id);
                });
            }
            Frame::Data {
                session_id,
                payload,
            } => {
                let maybe_tx = sessions_for_dispatch.get(&session_id).map(|s| s.tx.clone());
                if let Some(tx) = maybe_tx {
                    let send_failed = match tx.try_send(payload) {
                        Ok(()) => false,
                        Err(mpsc::error::TrySendError::Closed(_)) => true,
                        Err(mpsc::error::TrySendError::Full(payload)) => !matches!(
                            tokio::time::timeout(SESSION_INBOX_SEND_TIMEOUT, tx.send(payload))
                                .await,
                            Ok(Ok(()))
                        ),
                    };
                    if send_failed {
                        debug!(
                            session_id,
                            "local session inbox stalled or closed; closing session"
                        );
                        if let Some((_, entry)) = sessions_for_dispatch.remove(&session_id) {
                            let _ = entry.force_abort_tx.send(true);
                        }
                        spawn_close_session(frame_tx.clone(), session_id, CloseReason::Error);
                    }
                }
            }
            Frame::CloseSession { session_id, reason } => {
                if let Some((_, entry)) = sessions_for_dispatch.remove(&session_id)
                    && reason != CloseReason::ClientGone
                {
                    let _ = entry.force_abort_tx.send(true);
                }
            }
            Frame::Heartbeat => {}
            Frame::Error { code, message, .. } => warn!(?code, %message, "relay reported error"),
            other => debug!(?other, "unexpected frame from relay; ignoring"),
        }
    }
    Ok(Registered {
        tunnel_id,
        public_url: ack.public_url,
    })
}

/// Per-session timeout budgets, grouped to keep `bridge_session` readable.
struct SessionTimeouts {
    connect: Duration,
    backend_write: Duration,
}

async fn bridge_session(
    session_id: SessionId,
    local_target: &str,
    timeouts: SessionTimeouts,
    mut inbox: mpsc::Receiver<Vec<u8>>,
    frame_tx: mpsc::Sender<OutboundFrame>,
    mut force_abort: watch::Receiver<bool>,
    mut tunnel_abort: watch::Receiver<bool>,
) -> Result<(), ClientError> {
    let connect_res = tokio::select! {
        biased;
        _ = wait_aborted(&mut tunnel_abort) => {
            return Ok(());
        }
        _ = wait_aborted(&mut force_abort) => {
            return Ok(());
        }
        res = run_with_optional_timeout(timeouts.connect, TcpStream::connect(local_target)) => res,
    };
    let backend = match connect_res {
        Ok(Ok(stream)) => stream,
        Ok(Err(err)) => {
            spawn_close_session(frame_tx, session_id, CloseReason::BackendGone);
            return Err(ClientError::Connect(err));
        }
        Err(_) => {
            spawn_close_session(frame_tx, session_id, CloseReason::Error);
            return Err(ClientError::Timeout("local backend connect"));
        }
    };
    let (mut backend_reader, mut backend_writer) = tokio::io::split(backend);

    // backend → relay: read local bytes, wrap in Data frames.
    // Sending through `frame_tx` (instead of locking the TCP writer directly)
    // keeps per-session cancellation (`relay_pump.abort()` or `backend_write`
    // timeout) cancel-safe so a partial frame can never corrupt the shared
    // multiplexed tunnel stream.
    let frame_tx_for_relay = frame_tx.clone();
    let mut pump_force_abort = force_abort.clone();
    let mut pump_tunnel_abort = tunnel_abort.clone();
    let relay_pump = tokio::spawn(async move {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            let read_res = tokio::select! {
                biased;
                _ = wait_aborted(&mut pump_tunnel_abort) => return,
                _ = wait_aborted(&mut pump_force_abort) => return,
                res = backend_reader.read(&mut buf) => res,
            };
            match read_res {
                Ok(0) => break,
                Ok(n) => {
                    let payload = buf[..n].to_vec();
                    let frame = Frame::Data {
                        session_id,
                        payload,
                    };
                    let send_ok = if timeouts.backend_write.is_zero() {
                        tokio::select! {
                            biased;
                            _ = wait_aborted(&mut pump_tunnel_abort) => return,
                            _ = wait_aborted(&mut pump_force_abort) => return,
                            res = frame_tx_for_relay.send(OutboundFrame::plain(frame)) => res.is_ok(),
                        }
                    } else {
                        let (written_tx, written_rx) = oneshot::channel();
                        tokio::select! {
                            biased;
                            _ = wait_aborted(&mut pump_tunnel_abort) => return,
                            _ = wait_aborted(&mut pump_force_abort) => return,
                            res = tokio::time::timeout(timeouts.backend_write, async {
                                frame_tx_for_relay
                                    .send(OutboundFrame {
                                        frame,
                                        written_tx: Some(written_tx),
                                    })
                                    .await
                                    .map_err(|_| ())?;
                                written_rx.await.map_err(|_| ())
                            }) => matches!(res, Ok(Ok(()))),
                        }
                    };
                    if !send_ok {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tokio::time::timeout(
            HEARTBEAT_WRITE_TIMEOUT,
            frame_tx_for_relay.send(OutboundFrame::plain(Frame::CloseSession {
                session_id,
                reason: CloseReason::BackendGone,
            })),
        )
        .await;
    });

    // relay → backend: drain the per-session inbox.
    let mut abort_pump = false;
    loop {
        let next_bytes = tokio::select! {
            biased;
            _ = wait_aborted(&mut tunnel_abort) => {
                abort_pump = true;
                break;
            }
            _ = wait_aborted(&mut force_abort) => {
                abort_pump = true;
                break;
            }
            msg = inbox.recv() => msg,
        };
        let Some(bytes) = next_bytes else {
            break;
        };
        let write_res = tokio::select! {
            biased;
            _ = wait_aborted(&mut tunnel_abort) => {
                abort_pump = true;
                break;
            }
            _ = wait_aborted(&mut force_abort) => {
                abort_pump = true;
                break;
            }
            res = run_with_optional_timeout(timeouts.backend_write, backend_writer.write_all(&bytes)) => res,
        };
        if !matches!(write_res, Ok(Ok(()))) {
            abort_pump = true;
            break;
        }
    }
    if abort_pump {
        relay_pump.abort();
        // The relay leg is still healthy here: the local backend stalled or
        // failed to accept bytes. `relay_pump` was aborted, so its own
        // `CloseSession(BackendGone)` cleanup never runs. Send it here so the
        // relay releases the frontend session inbox instead of leaving the
        // remote client hanging indefinitely (or degraded to a 502).
        let _ = tokio::time::timeout(
            HEARTBEAT_WRITE_TIMEOUT,
            frame_tx.send(OutboundFrame::plain(Frame::CloseSession {
                session_id,
                reason: CloseReason::BackendGone,
            })),
        )
        .await;
        drop(backend_writer);
    } else {
        let _ = run_with_optional_timeout(timeouts.backend_write, backend_writer.shutdown()).await;
    }
    let _ = relay_pump.await;
    Ok(())
}

/// Errors surfaced by [`run_once`].
#[must_use]
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// TCP dial to the relay or local backend failed.
    #[error("connect: {0}")]
    Connect(std::io::Error),

    /// Frame I/O failure with the relay.
    #[error("transport: {0}")]
    Transport(#[from] FrameIoError),

    /// Handshake violated the wire protocol.
    #[error("handshake protocol: {0}")]
    HandshakeProtocol(String),

    /// Relay sent `RegisterAck { ok: false, .. }`.
    #[error("relay rejected registration: {0:?}")]
    Rejected(RegisterAck),

    /// A network connect, handshake, or idle read operation timed out.
    #[error("timeout during {0}")]
    Timeout(&'static str),
}
