//! DCC-Link wire frame and ipckit adapters.
//!
//! This module introduces an explicit DCC-Link frame format:
//! `[u32 len][u8 version tag][u8 type][u64 seq][msgpack body]`.
//! It provides:
//! - `DccLinkFrame` encode/decode helpers
//! - `IpcChannelAdapter` over split local-socket halves
//! - `GracefulIpcChannelAdapter` with watch-based shutdown wakeup & reentrancy dispatch
//! - `SocketServerAdapter` over `ipckit::SocketServer`

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[cfg(not(unix))]
use ipckit::AsyncLocalSocketStream;
use ipckit::{
    AsyncLocalSocketListener, ReentrantDispatch, ShutdownState, SocketServer, SocketServerConfig,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::error::{TransportError, TransportResult};

/// Current DCC-Link wire protocol version.
pub const DCC_LINK_PROTOCOL_VERSION: u8 = 1;

/// Version assigned to frames written before an explicit version byte existed.
pub const DCC_LINK_LEGACY_VERSION: u8 = 0;

const VERSION_TAG_FLAG: u8 = 0x80;

/// DCC-Link message type tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DccLinkType {
    Call = 1,
    Reply = 2,
    Err = 3,
    Progress = 4,
    Cancel = 5,
    Push = 6,
    Ping = 7,
    Pong = 8,
}

impl TryFrom<u8> for DccLinkType {
    type Error = TransportError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Call),
            2 => Ok(Self::Reply),
            3 => Ok(Self::Err),
            4 => Ok(Self::Progress),
            5 => Ok(Self::Cancel),
            6 => Ok(Self::Push),
            7 => Ok(Self::Ping),
            8 => Ok(Self::Pong),
            other => Err(TransportError::Serialization(format!(
                "unknown DccLinkType: {other}"
            ))),
        }
    }
}

/// A DCC-Link frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DccLinkFrame {
    pub version: u8,
    pub msg_type: DccLinkType,
    pub seq: u64,
    pub body: Vec<u8>,
}

impl DccLinkFrame {
    const LEGACY_HEADER_LEN: usize = 1 + 8;
    const VERSIONED_HEADER_LEN: usize = 1 + 1 + 8;

    /// Construct a frame using the current wire protocol version.
    pub fn new(msg_type: DccLinkType, seq: u64, body: Vec<u8>) -> Self {
        Self {
            version: DCC_LINK_PROTOCOL_VERSION,
            msg_type,
            seq,
            body,
        }
    }

    /// Construct a legacy frame for the read-first rolling-upgrade phase.
    pub fn legacy(msg_type: DccLinkType, seq: u64, body: Vec<u8>) -> Self {
        Self {
            version: DCC_LINK_LEGACY_VERSION,
            msg_type,
            seq,
            body,
        }
    }

    /// Encode a versioned frame, or the legacy format when `version == 0`.
    pub fn encode(&self) -> TransportResult<Vec<u8>> {
        let header_len = match self.version {
            DCC_LINK_LEGACY_VERSION => Self::LEGACY_HEADER_LEN,
            DCC_LINK_PROTOCOL_VERSION => Self::VERSIONED_HEADER_LEN,
            received => {
                return Err(TransportError::UnsupportedDccLinkVersion {
                    received,
                    supported: DCC_LINK_PROTOCOL_VERSION,
                });
            }
        };
        let payload_len = header_len + self.body.len();
        let len_u32 = u32::try_from(payload_len).map_err(|_| TransportError::FrameTooLarge {
            size: payload_len,
            max_size: u32::MAX as usize,
        })?;

        let mut out = Vec::with_capacity(4 + payload_len);
        out.extend_from_slice(&len_u32.to_be_bytes());
        if self.version != DCC_LINK_LEGACY_VERSION {
            out.push(VERSION_TAG_FLAG | self.version);
        }
        out.push(self.msg_type as u8);
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.extend_from_slice(&self.body);
        Ok(out)
    }

    /// Decode from a full frame buffer including the 4-byte length prefix.
    pub fn decode(frame: &[u8]) -> TransportResult<Self> {
        if frame.len() < 4 + Self::LEGACY_HEADER_LEN {
            return Err(TransportError::Serialization(
                "dcc-link frame too short".to_string(),
            ));
        }

        let declared_len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        let actual_len = frame.len().saturating_sub(4);
        if declared_len != actual_len {
            return Err(TransportError::Serialization(format!(
                "dcc-link frame length mismatch: declared={declared_len}, actual={actual_len}"
            )));
        }

        let (version, type_offset, seq_offset, body_offset) = if frame[4] & VERSION_TAG_FLAG != 0 {
            let version = frame[4] & !VERSION_TAG_FLAG;
            if version != DCC_LINK_PROTOCOL_VERSION {
                return Err(TransportError::UnsupportedDccLinkVersion {
                    received: version,
                    supported: DCC_LINK_PROTOCOL_VERSION,
                });
            }
            if frame.len() < 4 + Self::VERSIONED_HEADER_LEN {
                return Err(TransportError::Serialization(
                    "dcc-link versioned frame too short".to_string(),
                ));
            }
            (version, 5, 6, 14)
        } else {
            (DCC_LINK_LEGACY_VERSION, 4, 5, 13)
        };

        let msg_type = DccLinkType::try_from(frame[type_offset])?;
        let seq = u64::from_be_bytes([
            frame[seq_offset],
            frame[seq_offset + 1],
            frame[seq_offset + 2],
            frame[seq_offset + 3],
            frame[seq_offset + 4],
            frame[seq_offset + 5],
            frame[seq_offset + 6],
            frame[seq_offset + 7],
        ]);
        let body = frame[body_offset..].to_vec();

        Ok(Self {
            version,
            msg_type,
            seq,
            body,
        })
    }
}

type BoxedReader = Box<dyn AsyncRead + Unpin + Send>;
type BoxedWriter = Box<dyn AsyncWrite + Unpin + Send>;

/// Wrap an encoded DCC-Link frame in the released ipckit `IpcChannel` envelope:
/// a 4-byte little-endian outer length prefix followed by the frame bytes.
fn encode_frame_envelope(frame: &DccLinkFrame) -> TransportResult<Vec<u8>> {
    let bytes = frame.encode()?;
    let outer_len = u32::try_from(bytes.len()).map_err(|_| TransportError::FrameTooLarge {
        size: bytes.len(),
        max_size: u32::MAX as usize,
    })?;
    let mut envelope = Vec::with_capacity(4 + bytes.len());
    envelope.extend_from_slice(&outer_len.to_le_bytes());
    envelope.extend_from_slice(&bytes);
    Ok(envelope)
}

/// A local-socket stream, independent of the concrete endpoint type.
type BoxedStream = Box<dyn AsyncReadWrite + Unpin + Send>;

/// Marker trait combining the async read/write halves of a stream.
trait AsyncReadWrite: AsyncRead + AsyncWrite {}
impl<T: AsyncRead + AsyncWrite> AsyncReadWrite for T {}

/// A listener accepting DCC-Link streams, regardless of the underlying
/// endpoint (ipckit namespaced socket or legacy filesystem Unix socket).
trait Listener: Send + Sync {
    fn accept_frame(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = TransportResult<BoxedStream>> + Send + '_>,
    >;
}

impl Listener for AsyncLocalSocketListener {
    fn accept_frame(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = TransportResult<BoxedStream>> + Send + '_>,
    > {
        Box::pin(async {
            let stream = self.accept().await.map_err(map_ipckit_err)?;
            Ok(Box::new(stream) as BoxedStream)
        })
    }
}

#[cfg(unix)]
impl Listener for tokio::net::UnixListener {
    fn accept_frame(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = TransportResult<BoxedStream>> + Send + '_>,
    > {
        Box::pin(async {
            let (stream, _) = self.accept().await.map_err(map_io_err)?;
            Ok(Box::new(stream) as BoxedStream)
        })
    }
}

type BoxedListener = Box<dyn Listener>;

async fn accept_stream(listener: &BoxedListener) -> TransportResult<BoxedStream> {
    listener.accept_frame().await
}

fn ipc_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("dcc-link-ipc")
            .enable_all()
            .build()
            .expect("failed to build dcc-link tokio runtime")
    })
}

fn block_on_ipc<F, T>(fut: F) -> T
where
    F: Future<Output = T> + Send,
    T: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(|| ipc_runtime().block_on(fut))
                .join()
                .expect("dcc-link ipc worker thread panicked")
        })
    } else {
        ipc_runtime().block_on(fut)
    }
}

#[cfg(unix)]
fn unix_socket_path(name: &str) -> std::path::PathBuf {
    if name.starts_with('/') {
        std::path::PathBuf::from(name)
    } else {
        std::path::PathBuf::from(format!("/tmp/{name}.sock"))
    }
}

/// Bind a listener for `name`. Short names keep the legacy filesystem endpoint
/// (`/tmp/{name}.sock`) so upgraded processes interoperate with peers still
/// running the released version; ipckit's async helper would otherwise use the
/// abstract namespace on Linux. Absolute paths keep their ipckit mapping.
#[cfg(unix)]
async fn bind_local_socket(name: &str) -> TransportResult<BoxedListener> {
    let path = unix_socket_path(name);
    // Only remove our own prior socket entry. A non-socket file at this path
    // must be preserved.
    cleanup_owned_socket(&path);
    let listener = tokio::net::UnixListener::bind(&path).map_err(map_io_err)?;
    Ok(Box::new(listener))
}

#[cfg(not(unix))]
async fn bind_local_socket(name: &str) -> TransportResult<BoxedListener> {
    let listener = AsyncLocalSocketListener::bind(name)
        .await
        .map_err(map_ipckit_err)?;
    Ok(Box::new(listener))
}

/// Connect to the listener bound by [`bind_local_socket`].
#[cfg(unix)]
async fn connect_local_socket(name: &str) -> TransportResult<BoxedStream> {
    let path = unix_socket_path(name);
    let stream = tokio::net::UnixStream::connect(&path)
        .await
        .map_err(map_io_err)?;
    Ok(Box::new(stream))
}

#[cfg(not(unix))]
async fn connect_local_socket(name: &str) -> TransportResult<BoxedStream> {
    let stream = AsyncLocalSocketStream::connect(name)
        .await
        .map_err(map_ipckit_err)?;
    Ok(Box::new(stream))
}

/// Remove a stale filesystem socket entry only when it is actually a socket.
/// Abstract-namespace names never touch the filesystem, and unrelated files at
/// a legacy path are preserved (the finding that triggered this check).
#[cfg(unix)]
fn cleanup_owned_socket(path: &std::path::Path) {
    use std::os::unix::fs::FileTypeExt;
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_socket()
    {
        let _ = std::fs::remove_file(path);
    }
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow_and_update() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow_and_update() {
            return;
        }
    }
}

async fn read_exact_or_shutdown<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    buf: &mut [u8],
    shutdown_rx: Option<&mut watch::Receiver<bool>>,
) -> TransportResult<()> {
    if let Some(rx) = shutdown_rx {
        tokio::select! {
            _ = wait_for_shutdown(rx) => Err(TransportError::ConnectionClosed),
            res = reader.read_exact(buf) => res.map(|_| ()).map_err(map_io_err),
        }
    } else {
        reader.read_exact(buf).await.map(|_| ()).map_err(map_io_err)
    }
}

/// Full-duplex adapter over a local-socket stream using DCC-Link framing.
///
/// The read and write halves are stored under independent `tokio::sync::Mutex`es so
/// concurrent `send_frame_concurrent` and `recv_frame_concurrent` calls never block
/// behind each other on Windows or Unix.
pub struct IpcChannelAdapter {
    is_server: bool,
    /// Set only for a server that owns a Unix filesystem socket entry to
    /// remove on drop; `None` for clients and on non-Unix platforms.
    #[cfg(unix)]
    owned_socket_path: Option<std::path::PathBuf>,
    listener: AsyncMutex<Option<BoxedListener>>,
    reader: AsyncMutex<Option<BoxedReader>>,
    writer: AsyncMutex<Option<BoxedWriter>>,
}

impl IpcChannelAdapter {
    pub fn create(name: &str) -> TransportResult<Self> {
        let listener = block_on_ipc(bind_local_socket(name))?;

        Ok(Self {
            is_server: true,
            #[cfg(unix)]
            owned_socket_path: Some(unix_socket_path(name)),
            listener: AsyncMutex::new(Some(listener)),
            reader: AsyncMutex::new(None),
            writer: AsyncMutex::new(None),
        })
    }

    pub fn connect(name: &str) -> TransportResult<Self> {
        let stream = block_on_ipc(connect_local_socket(name))?;
        let (r, w) = tokio::io::split(stream);
        Ok(Self {
            is_server: false,
            #[cfg(unix)]
            owned_socket_path: None,
            listener: AsyncMutex::new(None),
            reader: AsyncMutex::new(Some(Box::new(r))),
            writer: AsyncMutex::new(Some(Box::new(w))),
        })
    }

    pub fn wait_for_client(&mut self) -> TransportResult<()> {
        self.wait_for_client_concurrent()
    }

    /// Wait for a client to connect while allowing concurrent `&self` access.
    pub fn wait_for_client_concurrent(&self) -> TransportResult<()> {
        block_on_ipc(self.wait_for_client_async(None))
    }

    pub fn send_frame(&mut self, frame: &DccLinkFrame) -> TransportResult<()> {
        self.send_frame_concurrent(frame)
    }

    /// Send a DCC-Link frame using only the writer half lock.
    ///
    /// The on-wire envelope matches the released `ipckit::IpcChannel::send_bytes`
    /// format: a 4-byte little-endian outer length prefix followed by the
    /// DCC-Link encoded frame (which carries its own big-endian inner prefix).
    /// Keeping the outer prefix is required for mixed-version interoperability.
    pub fn send_frame_concurrent(&self, frame: &DccLinkFrame) -> TransportResult<()> {
        block_on_ipc(self.send_bytes_async(encode_frame_envelope(frame)?))
    }

    pub fn recv_frame(&mut self) -> TransportResult<DccLinkFrame> {
        self.recv_frame_concurrent()
    }

    /// Receive a DCC-Link frame using only the reader half lock.
    pub fn recv_frame_concurrent(&self) -> TransportResult<DccLinkFrame> {
        block_on_ipc(self.recv_frame_async(None))
    }

    async fn wait_for_client_async(
        &self,
        mut shutdown_rx: Option<watch::Receiver<bool>>,
    ) -> TransportResult<()> {
        if !self.is_server {
            return Err(TransportError::IpcConnectionFailed {
                address: "ipckit://local".to_string(),
                reason: "wait_for_client called on client channel".to_string(),
            });
        }
        if self.reader.lock().await.is_some() {
            return Ok(());
        }
        let mut listener_guard = self.listener.lock().await;
        if self.reader.lock().await.is_some() {
            return Ok(());
        }
        let listener =
            listener_guard
                .as_ref()
                .ok_or_else(|| TransportError::IpcConnectionFailed {
                    address: "ipckit://local".to_string(),
                    reason: "IPC listener already consumed or closed".to_string(),
                })?;

        let stream = if let Some(ref mut rx) = shutdown_rx {
            tokio::select! {
                biased;
                _ = wait_for_shutdown(rx) => {
                    return Err(TransportError::Shutdown);
                }
                res = accept_stream(listener) => res?,
            }
        } else {
            accept_stream(listener).await?
        };

        let (r, w) = tokio::io::split(stream);
        *self.reader.lock().await = Some(Box::new(r));
        *self.writer.lock().await = Some(Box::new(w));
        *listener_guard = None;
        Ok(())
    }

    async fn send_bytes_async(&self, bytes: Vec<u8>) -> TransportResult<()> {
        let mut writer_guard = self.writer.lock().await;
        let writer = writer_guard
            .as_mut()
            .ok_or_else(|| TransportError::IpcConnectionFailed {
                address: "ipckit://local".to_string(),
                reason: "IPC channel is not connected".to_string(),
            })?;
        writer.write_all(&bytes).await.map_err(map_io_err)?;
        #[cfg(windows)]
        {
            // Wait for the overlapped IOCP write to settle so peer disconnect
            // (BrokenPipe / ERROR_NO_DATA) is surfaced on send rather than
            // deferred to a subsequent call.
            let _ = writer.write(&[]).await.map_err(map_io_err)?;
        }
        writer.flush().await.map_err(map_io_err)?;
        Ok(())
    }

    async fn recv_frame_async(
        &self,
        mut shutdown_rx: Option<watch::Receiver<bool>>,
    ) -> TransportResult<DccLinkFrame> {
        let mut reader_guard = self.reader.lock().await;
        let reader = reader_guard
            .as_mut()
            .ok_or_else(|| TransportError::IpcConnectionFailed {
                address: "ipckit://local".to_string(),
                reason: "IPC channel is not connected".to_string(),
            })?;

        // Outer envelope: 4-byte little-endian length, as written by the
        // released IpcChannel::send_bytes. Inner DCC-Link framing is decoded
        // by DccLinkFrame::decode below.
        let mut outer_len_buf = [0u8; 4];
        read_exact_or_shutdown(reader.as_mut(), &mut outer_len_buf, shutdown_rx.as_mut()).await?;
        let outer_len = u32::from_le_bytes(outer_len_buf) as usize;
        if outer_len > crate::connector::MAX_FRAME_SIZE as usize {
            return Err(TransportError::FrameTooLarge {
                size: outer_len,
                max_size: crate::connector::MAX_FRAME_SIZE as usize,
            });
        }
        if outer_len < 4 + DccLinkFrame::LEGACY_HEADER_LEN {
            // Consume the declared payload before returning so the stream does
            // not resynchronise at an unknown frame boundary.
            if outer_len > 0 {
                let mut sink = vec![0u8; outer_len];
                read_exact_or_shutdown(reader.as_mut(), &mut sink, shutdown_rx.as_mut()).await?;
            }
            return Err(TransportError::Serialization(
                "dcc-link frame too short".to_string(),
            ));
        }

        let mut frame_buf = vec![0u8; outer_len];
        read_exact_or_shutdown(reader.as_mut(), &mut frame_buf, shutdown_rx.as_mut()).await?;
        DccLinkFrame::decode(&frame_buf)
    }
}

#[cfg(unix)]
impl Drop for IpcChannelAdapter {
    fn drop(&mut self) {
        if self.is_server
            && let Some(path) = &self.owned_socket_path
        {
            cleanup_owned_socket(path);
        }
    }
}

/// Graceful full-duplex IPC channel adapter using DCC-Link framing.
///
/// Also exposes reentrancy-safe dispatch via [`bind_affinity_thread`],
/// [`submit_reentrant`], and [`pump_pending`], mirroring the ipckit API
/// so that DCC host adapters can safely dispatch work to the main thread
/// without deadlocking when the caller *is* the main thread.
///
/// Calling [`shutdown`](Self::shutdown) does not take any of the adapter's I/O
/// locks and immediately unblocks concurrent
/// [`recv_frame_concurrent`](Self::recv_frame_concurrent) and
/// [`wait_for_client_concurrent`](Self::wait_for_client_concurrent) calls.
///
/// [`bind_affinity_thread`]: GracefulIpcChannelAdapter::bind_affinity_thread
/// [`submit_reentrant`]: GracefulIpcChannelAdapter::submit_reentrant
/// [`pump_pending`]: GracefulIpcChannelAdapter::pump_pending
pub struct GracefulIpcChannelAdapter {
    channel: IpcChannelAdapter,
    state: Arc<ShutdownState>,
    dispatch: ReentrantDispatch,
    shutdown_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
}

impl GracefulIpcChannelAdapter {
    pub fn create(name: &str) -> TransportResult<Self> {
        let channel = IpcChannelAdapter::create(name)?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Ok(Self {
            channel,
            state: Arc::new(ShutdownState::new()),
            dispatch: ReentrantDispatch::new(),
            shutdown_tx,
            shutdown_rx,
        })
    }

    pub fn connect(name: &str) -> TransportResult<Self> {
        let channel = IpcChannelAdapter::connect(name)?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Ok(Self {
            channel,
            state: Arc::new(ShutdownState::new()),
            dispatch: ReentrantDispatch::new(),
            shutdown_tx,
            shutdown_rx,
        })
    }

    pub fn wait_for_client(&mut self) -> TransportResult<()> {
        self.wait_for_client_concurrent()
    }

    /// Wait for a client to connect while remaining cancellable by [`shutdown`](Self::shutdown).
    pub fn wait_for_client_concurrent(&self) -> TransportResult<()> {
        if self.state.is_shutdown() {
            return Err(TransportError::Shutdown);
        }
        let _guard = self
            .state
            .begin_operation()
            .map_err(|_| TransportError::Shutdown)?;
        block_on_ipc(
            self.channel
                .wait_for_client_async(Some(self.shutdown_rx.clone())),
        )
    }

    pub fn send_frame(&mut self, frame: &DccLinkFrame) -> TransportResult<()> {
        self.send_frame_concurrent(frame)
    }

    /// Send a DCC-Link frame concurrently with any active receive.
    pub fn send_frame_concurrent(&self, frame: &DccLinkFrame) -> TransportResult<()> {
        if self.state.is_shutdown() {
            return Err(TransportError::Shutdown);
        }
        let _guard = self
            .state
            .begin_operation()
            .map_err(|_| TransportError::Shutdown)?;
        self.channel.send_frame_concurrent(frame)
    }

    pub fn recv_frame(&mut self) -> TransportResult<DccLinkFrame> {
        self.recv_frame_concurrent()
    }

    /// Receive a DCC-Link frame concurrently; immediately unblocked by [`shutdown`](Self::shutdown).
    pub fn recv_frame_concurrent(&self) -> TransportResult<DccLinkFrame> {
        if self.state.is_shutdown() {
            return Err(TransportError::ConnectionClosed);
        }
        let _guard = self
            .state
            .begin_operation()
            .map_err(|_| TransportError::ConnectionClosed)?;
        block_on_ipc(
            self.channel
                .recv_frame_async(Some(self.shutdown_rx.clone())),
        )
    }

    /// Graceful shutdown that unblocks waiting receivers and listeners without
    /// taking any adapter I/O locks.
    pub fn shutdown(&self) {
        self.state.shutdown();
        let _ = self.shutdown_tx.send(true);
    }

    /// Bind the current thread as the affinity thread for reentrancy-safe
    /// dispatch. Call this **once** on the DCC main thread.
    pub fn bind_affinity_thread(&self) {
        self.dispatch.bind_current_thread();
    }

    /// Submit a closure to the affinity thread in a deadlock-free way.
    ///
    /// - If the caller **is** the affinity thread → `f` runs inline.
    /// - Otherwise → `f` is queued; the caller blocks until
    ///   [`pump_pending`](Self::pump_pending) processes it.
    pub fn submit_reentrant<F, R>(&self, f: F) -> TransportResult<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        if self.state.is_shutdown() {
            return Err(TransportError::Shutdown);
        }
        self.dispatch.submit_reentrant(f).map_err(map_ipckit_err)
    }

    /// Drain pending work items on the current (affinity) thread within
    /// the given `budget`. Returns the number of items processed.
    ///
    /// Call from the DCC host's idle callback (e.g. Maya `scriptJob
    /// idleEvent`, Blender `bpy.app.timers`).
    pub fn pump_pending(&self, budget: Duration) -> usize {
        self.dispatch.pump(budget)
    }
}

/// Minimal wrapper for `ipckit::SocketServer`.
pub struct SocketServerAdapter {
    inner: SocketServer,
}

impl SocketServerAdapter {
    pub fn new(
        path: &str,
        max_connections: usize,
        connection_timeout: Duration,
    ) -> TransportResult<Self> {
        let config = SocketServerConfig {
            path: path.to_string(),
            max_connections,
            connection_timeout,
            cleanup_on_start: true,
            buffer_size: 8192,
        };
        let inner = SocketServer::new(config).map_err(map_ipckit_err)?;
        Ok(Self { inner })
    }

    pub fn socket_path(&self) -> &str {
        self.inner.socket_path()
    }

    pub fn connection_count(&self) -> usize {
        self.inner.connection_count()
    }
}

fn map_ipckit_err(err: ipckit::IpcError) -> TransportError {
    TransportError::IpcConnectionFailed {
        address: "ipckit://local".to_string(),
        reason: err.to_string(),
    }
}

fn map_io_err(err: std::io::Error) -> TransportError {
    use std::io::ErrorKind;
    match err.kind() {
        ErrorKind::UnexpectedEof
        | ErrorKind::BrokenPipe
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted => TransportError::ConnectionClosed,
        _ => TransportError::IpcConnectionFailed {
            address: "ipckit://local".to_string(),
            reason: err.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dcc_link_frame_roundtrip() {
        let frame = DccLinkFrame {
            version: DCC_LINK_PROTOCOL_VERSION,
            msg_type: DccLinkType::Call,
            seq: 42,
            body: vec![1, 2, 3, 4],
        };
        let encoded = frame.encode().unwrap();
        let decoded = DccLinkFrame::decode(&encoded).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(encoded[4], VERSION_TAG_FLAG | DCC_LINK_PROTOCOL_VERSION);
    }

    #[test]
    fn dcc_link_frame_decodes_and_preserves_legacy_wire_format() {
        let frame = DccLinkFrame::legacy(DccLinkType::Reply, 7, vec![9, 8]);
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded[4], DccLinkType::Reply as u8);

        let decoded = DccLinkFrame::decode(&encoded).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(decoded.encode().unwrap(), encoded);
    }

    #[test]
    fn dcc_link_frame_rejects_unsupported_version_on_encode_and_decode() {
        let unsupported = DCC_LINK_PROTOCOL_VERSION + 1;
        let frame = DccLinkFrame {
            version: unsupported,
            msg_type: DccLinkType::Call,
            seq: 1,
            body: vec![],
        };
        assert!(matches!(
            frame.encode(),
            Err(TransportError::UnsupportedDccLinkVersion { received, .. })
                if received == unsupported
        ));

        let bytes = vec![
            0,
            0,
            0,
            10,
            VERSION_TAG_FLAG | unsupported,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
        ];
        assert!(matches!(
            DccLinkFrame::decode(&bytes),
            Err(TransportError::UnsupportedDccLinkVersion { received, .. })
                if received == unsupported
        ));
    }

    #[test]
    fn dcc_link_frame_rejects_length_mismatch() {
        let mut bad = vec![0, 0, 0, 16, DccLinkType::Call as u8];
        bad.extend_from_slice(&42_u64.to_be_bytes());
        bad.extend_from_slice(&[1, 2, 3]);
        let err = DccLinkFrame::decode(&bad).unwrap_err();
        assert!(err.to_string().contains("length mismatch"));
    }

    #[test]
    fn dcc_link_type_rejects_unknown_tag() {
        let err = DccLinkType::try_from(255).unwrap_err();
        assert!(err.to_string().contains("unknown DccLinkType"));
    }

    #[test]
    fn frame_envelope_keeps_legacy_outer_length_prefix() {
        // The released IpcChannel::send_bytes writes a 4-byte little-endian
        // length prefix around the DCC-Link frame. A mixed-version peer must
        // still be able to read frames written by this adapter.
        let frame = DccLinkFrame::new(DccLinkType::Call, 42, b"maya-sphere".to_vec());
        let inner = frame.encode().unwrap();
        let envelope = encode_frame_envelope(&frame).unwrap();
        assert_eq!(&envelope[..4], &(inner.len() as u32).to_le_bytes());
        assert_eq!(&envelope[4..], inner.as_slice());
        // The inner prefix is big-endian and the version tag still present.
        assert_eq!(inner[4], VERSION_TAG_FLAG | DCC_LINK_PROTOCOL_VERSION);
    }

    #[cfg(unix)]
    #[test]
    fn short_name_uses_legacy_filesystem_endpoint() {
        let name = format!("dcc-link-endpoint-test-{}", std::process::id());
        let path = unix_socket_path(&name);
        let _server = IpcChannelAdapter::create(&name).unwrap();
        assert!(path.exists(), "short names must bind the legacy /tmp path");
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_preserves_unrelated_files_at_legacy_path() {
        let name = format!("dcc-link-cleanup-test-{}", std::process::id());
        let path = unix_socket_path(&name);
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, b"not a socket").unwrap();
        cleanup_owned_socket(&path);
        assert!(path.exists(), "a non-socket file must not be removed");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn graceful_adapter_bind_affinity_and_submit() {
        let name = format!("dcc-link-reentrant-test-{}", std::process::id());
        let server = GracefulIpcChannelAdapter::create(&name).unwrap();
        let _client = GracefulIpcChannelAdapter::connect(&name).unwrap();

        // Bind the current thread as the affinity thread.
        server.bind_affinity_thread();

        // Submit from the affinity thread → runs inline, no pump needed.
        let val = server
            .submit_reentrant(|| 42_u32)
            .expect("inline submit should succeed");
        assert_eq!(val, 42);
    }

    #[test]
    fn graceful_adapter_pump_pending_from_other_thread() {
        let name = format!("dcc-link-pump-test-{}", std::process::id());
        let server = GracefulIpcChannelAdapter::create(&name).unwrap();
        let _client = GracefulIpcChannelAdapter::connect(&name).unwrap();

        server.bind_affinity_thread();

        // Synchronisation: the other thread signals right *before* it calls
        // submit_reentrant (which blocks until pump processes the work).
        let (tx, rx) = std::sync::mpsc::channel::<()>();

        let server_clone = std::sync::Arc::new(server);
        let handle = {
            let s = server_clone.clone();
            std::thread::spawn(move || {
                let _ = tx.send(());
                let result = s.submit_reentrant(|| "hello".to_string());
                result.expect("queued submit should succeed")
            })
        };

        // Wait until the other thread is about to submit.
        rx.recv().unwrap();
        // Give it a moment to actually enqueue the closure.
        std::thread::sleep(Duration::from_millis(50));

        // Pump on the affinity thread to process the queued closure.
        let processed = server_clone.pump_pending(Duration::from_millis(200));
        assert_eq!(processed, 1);

        let result = handle.join().expect("thread should not panic");
        assert_eq!(result, "hello");
    }

    #[test]
    fn full_duplex_concurrent_send_while_recv_blocked() {
        let name = format!("dcc-link-duplex-test-{}", std::process::id());
        let server = Arc::new(IpcChannelAdapter::create(&name).unwrap());
        let client = Arc::new(IpcChannelAdapter::connect(&name).unwrap());
        server.wait_for_client_concurrent().unwrap();

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        let server_rx = Arc::clone(&server);
        let recv_thread = std::thread::spawn(move || {
            let _ = ready_tx.send(());
            server_rx.recv_frame_concurrent()
        });

        ready_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // While server is blocked in recv_frame_concurrent, server must still
        // be able to send concurrently without stalling on a shared mutex.
        let maya_push = DccLinkFrame::new(DccLinkType::Push, 10, b"maya-viewport-ready".to_vec());
        server.send_frame_concurrent(&maya_push).unwrap();
        let got_push = client.recv_frame_concurrent().unwrap();
        assert_eq!(got_push.seq, 10);
        assert_eq!(got_push.body, b"maya-viewport-ready");

        // Now client sends to unblock server's receiver thread.
        let houdini_call = DccLinkFrame::new(DccLinkType::Call, 11, b"houdini-cook".to_vec());
        client.send_frame_concurrent(&houdini_call).unwrap();
        let got_call = recv_thread.join().unwrap().unwrap();
        assert_eq!(got_call.seq, 11);
        assert_eq!(got_call.body, b"houdini-cook");
    }

    #[test]
    fn graceful_shutdown_unblocks_blocked_recv() {
        let name = format!("dcc-link-unblock-test-{}", std::process::id());
        let server = Arc::new(GracefulIpcChannelAdapter::create(&name).unwrap());
        let _client = GracefulIpcChannelAdapter::connect(&name).unwrap();
        server.wait_for_client_concurrent().unwrap();

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        let server_rx = Arc::clone(&server);
        let recv_thread = std::thread::spawn(move || {
            let _ = ready_tx.send(());
            server_rx.recv_frame_concurrent()
        });

        ready_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(50));

        let start = std::time::Instant::now();
        server.shutdown();
        let res = recv_thread.join().unwrap();
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "shutdown should unblock recv promptly"
        );
        assert!(matches!(res, Err(TransportError::ConnectionClosed)));
    }
}
