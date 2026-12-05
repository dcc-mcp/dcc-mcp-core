use dcc_mcp_http_types::config::{McpHttpConfig, ServerSpawnMode};

const DEFAULT_GATEWAY_PORT: u16 = 9765;
const GATEWAY_PORT_ENV: &str = "DCC_MCP_GATEWAY_PORT";
const DEFAULT_GATEWAY_REMOTE_HOST: &str = "127.0.0.1";
const GATEWAY_REMOTE_HOST_ENV: &str = "DCC_MCP_GATEWAY_REMOTE_HOST";
const DEFAULT_GATEWAY_REMOTE_PORT: u16 = 0;
const GATEWAY_REMOTE_PORT_ENV: &str = "DCC_MCP_GATEWAY_REMOTE_PORT";

fn resolve_u16_setting(raw: Option<&str>, default: u16) -> u16 {
    raw.and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

fn resolve_remote_host_setting(raw: Option<&str>) -> Option<String> {
    let host = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_GATEWAY_REMOTE_HOST);
    Some(host.to_string())
}

fn gateway_port_from_env() -> u16 {
    resolve_u16_setting(
        std::env::var(GATEWAY_PORT_ENV).ok().as_deref(),
        DEFAULT_GATEWAY_PORT,
    )
}

fn gateway_remote_host_from_env() -> Option<String> {
    resolve_remote_host_setting(std::env::var(GATEWAY_REMOTE_HOST_ENV).ok().as_deref())
}

fn gateway_remote_port_from_env() -> u16 {
    resolve_u16_setting(
        std::env::var(GATEWAY_REMOTE_PORT_ENV).ok().as_deref(),
        DEFAULT_GATEWAY_REMOTE_PORT,
    )
}

/// Build the Rust config backing `PyMcpHttpConfig.__new__`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_config(
    port: u16,
    server_name: Option<String>,
    server_version: Option<String>,
    enable_cors: bool,
    request_timeout_ms: u64,
    backend_timeout_ms: u64,
    enable_prometheus: bool,
    prometheus_basic_auth: Option<(String, String)>,
    gateway_async_dispatch_timeout_ms: u64,
    gateway_wait_terminal_timeout_ms: u64,
    gateway_route_ttl_secs: u64,
    gateway_max_routes_per_session: u64,
    shutdown_on_drop: bool,
) -> McpHttpConfig {
    let mut cfg = McpHttpConfig::default();
    cfg.server.port = port;
    if let Some(name) = server_name {
        cfg.server.server_name = name;
    }
    if let Some(ver) = server_version {
        cfg.server.server_version = ver;
    }
    cfg.server.enable_cors = enable_cors;
    cfg.server.request_timeout_ms = request_timeout_ms;
    cfg.gateway.gateway_port = gateway_port_from_env();
    cfg.gateway.remote_host = gateway_remote_host_from_env();
    cfg.gateway.remote_gateway_port = gateway_remote_port_from_env();
    cfg.gateway.backend_timeout_ms = backend_timeout_ms;
    cfg.telemetry.enable_prometheus = enable_prometheus;
    cfg.telemetry.prometheus_basic_auth = prometheus_basic_auth;
    cfg.gateway.gateway_async_dispatch_timeout_ms = gateway_async_dispatch_timeout_ms;
    cfg.gateway.gateway_wait_terminal_timeout_ms = gateway_wait_terminal_timeout_ms;
    cfg.gateway.gateway_route_ttl_secs = gateway_route_ttl_secs;
    cfg.gateway.gateway_max_routes_per_session = gateway_max_routes_per_session;
    cfg.features.shutdown_on_drop = shutdown_on_drop;
    // Issue #303: PyO3-embedded hosts (Maya on Windows etc.) cannot rely on
    // shared Tokio workers after `block_on` returns. Default to `Dedicated`.
    cfg.server.spawn_mode = ServerSpawnMode::Dedicated;
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_host_setting_defaults_to_loopback_when_unset_or_blank() {
        assert_eq!(
            resolve_remote_host_setting(None).as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(
            resolve_remote_host_setting(Some("")).as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(
            resolve_remote_host_setting(Some("   ")).as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(
            resolve_remote_host_setting(Some(" 0.0.0.0 ")).as_deref(),
            Some("0.0.0.0")
        );
    }

    #[test]
    fn remote_port_setting_defaults_to_disabled_and_parses_valid_values() {
        assert_eq!(resolve_u16_setting(None, DEFAULT_GATEWAY_REMOTE_PORT), 0);
        assert_eq!(
            resolve_u16_setting(Some("0"), DEFAULT_GATEWAY_REMOTE_PORT),
            0
        );
        assert_eq!(
            resolve_u16_setting(Some(" 59765 "), DEFAULT_GATEWAY_REMOTE_PORT),
            59765
        );
        assert_eq!(
            resolve_u16_setting(Some("invalid"), DEFAULT_GATEWAY_REMOTE_PORT),
            0
        );
        assert_eq!(
            resolve_u16_setting(Some("70000"), DEFAULT_GATEWAY_REMOTE_PORT),
            0
        );
    }
}
