//! Shared configuration, bounded line reading, and lock-free cancellation
//! helpers for [`crate::HostRpcClient`] transports.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::tcp::OwnedReadHalf;
use tokio::sync::watch;

/// Default wall-clock timeout for a single RPC call (10 minutes).
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Default maximum line length in bytes for line-oriented TCP transports (16 MiB).
pub const DEFAULT_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Default maximum WebSocket message size in bytes (16 MiB).
pub const DEFAULT_MAX_WS_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Default maximum WebSocket frame size in bytes (16 MiB).
pub const DEFAULT_MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Transport configuration shared across bundled [`crate::HostRpcClient`]
/// implementations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostRpcConfig {
    /// Maximum wall-clock duration allowed for a single RPC call.
    pub call_timeout: Duration,
    /// Maximum line length accepted by line-oriented TCP transports.
    pub max_line_bytes: usize,
    /// Maximum reassembled WebSocket message size in bytes.
    pub max_ws_message_bytes: usize,
    /// Maximum single WebSocket frame size in bytes.
    pub max_ws_frame_bytes: usize,
}

impl HostRpcConfig {
    /// Create a configuration with conservative defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the per-call timeout.
    #[must_use]
    pub fn with_call_timeout(mut self, call_timeout: Duration) -> Self {
        self.call_timeout = call_timeout;
        self
    }

    /// Override the maximum line length for line-oriented transports.
    #[must_use]
    pub fn with_max_line_bytes(mut self, max_line_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes;
        self
    }

    /// Override the maximum WebSocket message size in bytes.
    #[must_use]
    pub fn with_max_ws_message_bytes(mut self, max_ws_message_bytes: usize) -> Self {
        self.max_ws_message_bytes = max_ws_message_bytes;
        self
    }

    /// Override the maximum WebSocket frame size in bytes.
    #[must_use]
    pub fn with_max_ws_frame_bytes(mut self, max_ws_frame_bytes: usize) -> Self {
        self.max_ws_frame_bytes = max_ws_frame_bytes;
        self
    }
}

impl Default for HostRpcConfig {
    fn default() -> Self {
        Self {
            call_timeout: DEFAULT_CALL_TIMEOUT,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            max_ws_message_bytes: DEFAULT_MAX_WS_MESSAGE_BYTES,
            max_ws_frame_bytes: DEFAULT_MAX_WS_FRAME_BYTES,
        }
    }
}

#[derive(Debug)]
pub(crate) enum BoundedReadError {
    LineTooLong { limit: usize },
    InvalidUtf8(std::string::FromUtf8Error),
    Io(std::io::Error),
}

/// Read a single `\n`-terminated UTF-8 line from `reader`, capping allocation
/// to `max_bytes + 1`.
///
/// Returns `Ok(None)` on clean EOF or truncated mid-line EOF (without `\n`),
/// `Err(BoundedReadError::LineTooLong)` when more than `max_bytes` are read
/// before/at `\n`, and `Err(BoundedReadError::Io)` on underlying I/O failure.
pub(crate) async fn read_bounded_line(
    reader: &mut BufReader<OwnedReadHalf>,
    max_bytes: usize,
) -> Result<Option<String>, BoundedReadError> {
    let mut buf = Vec::new();
    let cap = (max_bytes as u64).saturating_add(1);
    let n = reader
        .take(cap)
        .read_until(b'\n', &mut buf)
        .await
        .map_err(BoundedReadError::Io)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(BoundedReadError::LineTooLong { limit: max_bytes });
    }
    if !buf.ends_with(b"\n") {
        return Ok(None);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(BoundedReadError::InvalidUtf8)
}

/// Wait until the `close` watch channel transitions to `true`.
///
/// If the sender is dropped while `false`, pends forever instead of
/// spuriously signalling cancellation.
pub(crate) async fn wait_until_closed(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
