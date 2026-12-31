/// Attempt to bind `host:port` for a single gateway listener.
///
/// Returns a bound listener on success, or a detailed `io::Error` on failure.
/// Used by both the initial gateway competition and the challenger retry loop.
///
/// Unlike earlier revisions that returned `Option<TcpListener>` via `.ok()?`,
/// this surface preserves the real cause — `EADDRINUSE`, `EACCES`, a Windows
/// overlapped-I/O registration error from `TcpListener::from_std`, etc. —
/// so callers can log it and distinguish "port in use" from "socket setup
/// failed" (issue #303, suggestion D).
pub(crate) async fn try_bind_port(
    host: &str,
    port: u16,
) -> std::io::Result<tokio::net::TcpListener> {
    use socket2::{Domain, Socket, Type};

    let addr: std::net::SocketAddr =
        format!("{host}:{port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string())
            })?;
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, None)?;
    // Linux requires SO_REUSEADDR on both generations to reclaim a port
    // with closed HTTP connections in TIME_WAIT. It still rejects a second
    // listener while SO_REUSEPORT is disabled. Keep exclusive binding on
    // platforms where SO_REUSEADDR has different semantics.
    socket.set_reuse_address(cfg!(target_os = "linux"))?;
    #[cfg(unix)]
    socket.set_reuse_port(false)?;
    socket.bind(&addr.into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(std::net::TcpListener::from(socket))
}

/// `Option`-returning wrapper kept for the call sites that only care about
/// win/lose semantics. Non-`AddrInUse` errors are still logged so they are
/// never silently discarded (fixes the "silent bind error" leg of #303).
pub(crate) async fn try_bind_port_opt(host: &str, port: u16) -> Option<tokio::net::TcpListener> {
    match try_bind_port(host, port).await {
        Ok(l) => Some(l),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => None,
        Err(e) => {
            tracing::warn!(
                host = %host,
                port = port,
                error = %e,
                kind = ?e.kind(),
                "gateway bind failed (non-AddrInUse) — treating as lost election"
            );
            None
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::try_bind_port;
    use std::io::ErrorKind;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn restart_reclaims_closed_connections_but_never_a_live_listener() {
        let host = "127.0.0.1";
        let listener = try_bind_port(host, 0).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut client = tokio::net::TcpStream::connect((host, port)).await.unwrap();
        let (connection, _) = listener.accept().await.unwrap();
        assert_eq!(
            try_bind_port(host, port).await.unwrap_err().kind(),
            ErrorKind::AddrInUse
        );

        // Close the server side first, as when a gateway exits with a pooled
        // HTTP connection. Linux retains the connection in TIME_WAIT.
        drop(connection);
        drop(listener);
        assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
        drop(client);
        let successor = try_bind_port(host, port)
            .await
            .expect("restart on the original port");
        assert_eq!(successor.local_addr().unwrap().port(), port);
        assert_eq!(
            try_bind_port(host, port).await.unwrap_err().kind(),
            ErrorKind::AddrInUse
        );
    }
}
