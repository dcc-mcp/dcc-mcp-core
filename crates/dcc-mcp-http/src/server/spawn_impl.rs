use axum::Router;
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};

use crate::config::{McpHttpConfig, ServerSpawnMode};
use crate::error::{HttpError, HttpResult};

pub(crate) async fn spawn_http_server(
    listener: TcpListener,
    router: Router,
    config: &McpHttpConfig,
    actual_bind: String,
    port: u16,
    shutdown_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
) -> HttpResult<(Option<JoinHandle<()>>, Option<std::thread::JoinHandle<()>>)> {
    match config.server.spawn_mode {
        ServerSpawnMode::Ambient => {
            spawn_ambient(
                listener,
                router,
                config,
                actual_bind,
                port,
                shutdown_tx,
                shutdown_rx,
            )
            .await
        }
        ServerSpawnMode::Dedicated => {
            spawn_dedicated(
                listener,
                router,
                config,
                actual_bind,
                port,
                shutdown_tx,
                shutdown_rx,
            )
            .await
        }
    }
}

async fn spawn_ambient(
    listener: TcpListener,
    router: Router,
    config: &McpHttpConfig,
    actual_bind: String,
    port: u16,
    shutdown_tx: watch::Sender<bool>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> HttpResult<(Option<JoinHandle<()>>, Option<std::thread::JoinHandle<()>>)> {
    let join = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                loop {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    if shutdown_rx.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
            .ok();
        tracing::info!("MCP HTTP server stopped");
    });

    if config.server.self_probe_timeout_ms > 0 {
        let probe_addr = probe_bind_addr(config, &actual_bind, port);
        if !self_probe(&probe_addr, config.server.self_probe_timeout_ms).await {
            let _ = shutdown_tx.send(true);
            let _ = join.await;
            return Err(HttpError::BindFailed {
                addr: actual_bind,
                source: std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "instance listener self-probe failed (issue #303 guard)",
                ),
            });
        }
    }

    Ok((Some(join), None))
}

async fn spawn_dedicated(
    listener: TcpListener,
    router: Router,
    config: &McpHttpConfig,
    actual_bind: String,
    port: u16,
    shutdown_tx: watch::Sender<bool>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> HttpResult<(Option<JoinHandle<()>>, Option<std::thread::JoinHandle<()>>)> {
    let std_listener = listener.into_std().map_err(|err| HttpError::BindFailed {
        addr: actual_bind.clone(),
        source: err,
    })?;

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), std::io::Error>>(1);
    let self_probe_timeout_ms = config.server.self_probe_timeout_ms;
    let probe_addr = probe_bind_addr(config, &actual_bind, port);

    let worker_threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4))
        .unwrap_or(2);
    let thread = std::thread::Builder::new()
        .name(format!("dcc-mcp-http-{port}"))
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(worker_threads)
                .thread_name(format!("dcc-mcp-http-{port}-w"))
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_tx.send(Err(std::io::Error::other(format!(
                        "failed to build dedicated runtime: {err}"
                    ))));
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match TcpListener::from_std(std_listener) {
                    Ok(listener) => listener,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                axum::serve(listener, router)
                    .with_graceful_shutdown(async move {
                        loop {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                            if shutdown_rx.changed().await.is_err() {
                                break;
                            }
                        }
                    })
                    .await
                    .ok();
                tracing::info!("MCP HTTP server (dedicated) stopped");
            });
        })
        .map_err(|err| HttpError::BindFailed {
            addr: actual_bind.clone(),
            source: err,
        })?;

    match ready_rx.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            return Err(HttpError::BindFailed {
                addr: actual_bind,
                source: err,
            });
        }
        Err(err) => {
            return Err(HttpError::BindFailed {
                addr: actual_bind,
                source: std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("dedicated thread did not signal readiness: {err}"),
                ),
            });
        }
    }

    if self_probe_timeout_ms > 0 && !self_probe(&probe_addr, self_probe_timeout_ms).await {
        let _ = shutdown_tx.send(true);
        return Err(HttpError::BindFailed {
            addr: actual_bind,
            source: std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "dedicated listener self-probe failed (issue #303 guard)",
            ),
        });
    }

    Ok((None, Some(thread)))
}

fn normalize_probe_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V4(v4) if v4.is_unspecified() => {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        }
        std::net::IpAddr::V6(v6) if v6.is_unspecified() => {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        }
        other => other,
    }
}

pub(crate) fn probe_bind_addr(config: &McpHttpConfig, actual_bind: &str, port: u16) -> String {
    if let Ok(addr) = actual_bind.parse::<std::net::SocketAddr>() {
        return std::net::SocketAddr::new(normalize_probe_ip(addr.ip()), addr.port()).to_string();
    }
    std::net::SocketAddr::new(normalize_probe_ip(config.server.host), port).to_string()
}

async fn self_probe(probe_addr: &str, timeout_ms: u64) -> bool {
    let timeout = std::time::Duration::from_millis(timeout_ms);
    for _ in 0..5 {
        match tokio::time::timeout(timeout, tokio::net::TcpStream::connect(probe_addr)).await {
            Ok(Ok(_)) => return true,
            _ => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
        }
    }
    false
}
