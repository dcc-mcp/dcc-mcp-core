use super::*;
use crate::sidecar::registry::{
    DISCOVERY_MCP_URL_METADATA_KEY, GATEWAY_AUTO_ENSURE_METADATA_KEY,
    GATEWAY_HEALTH_URL_METADATA_KEY, GATEWAY_HOST_METADATA_KEY, GATEWAY_LAUNCH_LOCK_METADATA_KEY,
    GATEWAY_PORT_METADATA_KEY, GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN,
    GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION, GATEWAY_RECOVERY_DRIVER_METADATA_KEY,
    GATEWAY_RECOVERY_DRIVER_NONE, GATEWAY_REMOTE_HOST_METADATA_KEY,
    GATEWAY_REMOTE_PORT_METADATA_KEY, REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT,
    REGISTRATION_REFRESH_MODE_METADATA_KEY, REGISTRY_DIR_METADATA_KEY,
};
use dcc_mcp_test_utils::EnvVarGuard;
use dcc_mcp_transport::discovery::types::{
    INSTANCE_TYPE_METADATA_KEY, SERVER_BINARY_VERSION_METADATA_KEY, ServiceEntry, ServiceKey,
    ServiceStatus,
};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Instant;
use tempfile::TempDir;
use uuid::Uuid;

fn guardian_test_args() -> SidecarArgs {
    SidecarArgs {
        dcc: "maya".to_string(),
        host_rpc: "stub://localhost:0".to_string(),
        watch_pid: std::process::id(),
        registry_dir: None,
        instance_id: Some(Uuid::nil()),
        display_name: Some("Maya-Test".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 2,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 9765,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    }
}

#[test]
fn default_registry_dir_matches_gateway_runner_fallback() {
    let home = TempDir::new().unwrap();
    let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
        ("DCC_MCP_REGISTRY_DIR", None),
        (
            if cfg!(windows) { "USERPROFILE" } else { "HOME" },
            home.path().to_str(),
        ),
    ]);

    let got = default_registry_dir().unwrap();
    let expected = home.path().join(".dcc-mcp").join("registry-live");

    assert_eq!(
        got, expected,
        "sidecar and GatewayRunner must share the user registry"
    );
}

#[test]
fn default_registry_dir_honours_env_var_override() {
    let custom = std::env::temp_dir().join("dcc-mcp-custom-registry-test");
    let _guard = EnvVarGuard::set("DCC_MCP_REGISTRY_DIR", Some(custom.to_str().unwrap_or("")));

    let got = default_registry_dir().unwrap();

    assert_eq!(
        got, custom,
        "DCC_MCP_REGISTRY_DIR must win over the fallback path"
    );
}

#[test]
fn sidecar_projects_the_host_version_from_the_cli_or_environment() {
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: SidecarArgs,
    }

    let _guard = EnvVarGuard::set("DCC_MCP_APP_VERSION", Some(" 2024 "));
    let registry_dir = PathBuf::from("test-registry");
    let base = [
        "sidecar",
        "--dcc",
        "3dsmax",
        "--host-rpc",
        "qtserver://127.0.0.1:18765",
        "--watch-pid",
        "123",
        "--adapter-version",
        "0.2.19",
    ];
    for (flag, expected) in [
        (None, Some("2024")),
        (Some("2025"), Some("2025")),
        (Some(" "), None),
    ] {
        let args = Cli::try_parse_from(
            base.into_iter().chain(
                flag.into_iter()
                    .flat_map(|version| ["--app-version", version]),
            ),
        )
        .unwrap()
        .args;
        let entry = build_service_entry(&args, &registry_dir);
        assert_eq!(entry.version.as_deref(), expected);
        assert_eq!(entry.adapter_version.as_deref(), Some("0.2.19"));
    }
}

#[test]
fn sidecar_service_entry_preserves_discovery_endpoint_metadata() {
    let registry_dir = PathBuf::from("/tmp/dcc-mcp-registry-test");
    let args = SidecarArgs {
        dcc: "maya".to_string(),
        host_rpc: "qtserver://127.0.0.1:18765".to_string(),
        watch_pid: std::process::id(),
        registry_dir: None,
        instance_id: Some(Uuid::nil()),
        display_name: Some("Maya-Test".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: Some("http://127.0.0.1:8765/mcp".to_string()),
        metadata_file: None,
        connect_timeout_secs: 2,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 9765,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let entry = build_service_entry(&args, &registry_dir);

    assert_eq!(
        entry.host_pid,
        Some(args.watch_pid),
        "the sidecar owner sentinel and watched DCC host must have separate liveness signals"
    );

    assert_eq!(
        entry
            .metadata
            .get(DISCOVERY_MCP_URL_METADATA_KEY)
            .map(String::as_str),
        Some("http://127.0.0.1:8765/mcp")
    );
    assert_eq!(
        entry
            .metadata
            .get(SERVER_BINARY_VERSION_METADATA_KEY)
            .map(String::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(
        entry
            .metadata
            .get(INSTANCE_TYPE_METADATA_KEY)
            .map(String::as_str),
        Some("gui")
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_guardian_runs_only_in_daemon_backed_mode() {
    let mut args = guardian_test_args();
    assert!(
        should_use_gateway_daemon(&args),
        "default sidecar mode should ensure the daemon"
    );
    assert!(
        should_start_gateway_daemon_guardian(&args),
        "default sidecar mode should keep a guardian alive"
    );

    args.gateway_port = 0;
    assert!(
        !should_start_gateway_daemon_guardian(&args),
        "gateway_port=0 explicitly disables gateway participation"
    );

    args.gateway_port = 9765;
    args.no_ensure_gateway = true;
    assert!(
        !should_start_gateway_daemon_guardian(&args),
        "--no-ensure-gateway opts out of daemon launch and guardian"
    );

    args.no_ensure_gateway = false;
    args.legacy_gateway_election = true;
    assert!(
        !should_use_gateway_daemon(&args),
        "legacy embedded election must not auto-launch a standalone daemon"
    );
    assert!(
        !should_start_gateway_daemon_guardian(&args),
        "legacy embedded election must not keep a daemon guardian alive"
    );
}

#[test]
fn sidecar_service_entry_reports_gateway_guardian_metadata() {
    fn assert_mode(args: SidecarArgs, mode: &str, enabled: bool, recovery_driver: &str) {
        let registry_dir = PathBuf::from("/tmp/dcc-mcp-registry-test");
        let entry = build_service_entry(&args, &registry_dir);
        let expected_gateway_port = args.gateway_port.to_string();
        let expected_gateway_health_url = format!("http://127.0.0.1:{}/health", args.gateway_port);
        let expected_gateway_remote_port = args.gateway_remote_port.to_string();
        let expected_registry_dir = registry_dir.to_string_lossy().to_string();
        let expected_auto_ensure =
            (args.gateway_port > 0 && !args.no_ensure_gateway && !args.legacy_gateway_election)
                .to_string();
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_RUNTIME_MODE_METADATA_KEY)
                .map(String::as_str),
            Some(mode)
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_GUARDIAN_ENABLED_METADATA_KEY)
                .map(String::as_str),
            Some(if enabled { "true" } else { "false" })
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_RECOVERY_DRIVER_METADATA_KEY)
                .map(String::as_str),
            Some(recovery_driver)
        );
        assert_eq!(
            entry
                .metadata
                .get(REGISTRATION_REFRESH_MODE_METADATA_KEY)
                .map(String::as_str),
            Some(REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT)
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_HOST_METADATA_KEY)
                .map(String::as_str),
            Some("127.0.0.1")
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_PORT_METADATA_KEY)
                .map(String::as_str),
            Some(expected_gateway_port.as_str())
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_HEALTH_URL_METADATA_KEY)
                .map(String::as_str),
            Some(expected_gateway_health_url.as_str())
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_REMOTE_HOST_METADATA_KEY)
                .map(String::as_str),
            Some(args.gateway_remote_host.as_str())
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_REMOTE_PORT_METADATA_KEY)
                .map(String::as_str),
            Some(expected_gateway_remote_port.as_str())
        );
        assert_eq!(
            entry
                .metadata
                .get(REGISTRY_DIR_METADATA_KEY)
                .map(String::as_str),
            Some(expected_registry_dir.as_str())
        );
        assert!(
            entry
                .metadata
                .get(GATEWAY_LAUNCH_LOCK_METADATA_KEY)
                .is_some_and(|path| path.contains("gateway-launch.lock")),
            "sidecar metadata should include the shared gateway launch lock path"
        );
        assert_eq!(
            entry
                .metadata
                .get(GATEWAY_AUTO_ENSURE_METADATA_KEY)
                .map(String::as_str),
            Some(expected_auto_ensure.as_str())
        );
    }

    let daemon_available = cfg!(feature = "gateway-daemon");
    assert_mode(
        guardian_test_args(),
        if daemon_available {
            "daemon-backed"
        } else {
            "daemon-unavailable"
        },
        daemon_available,
        if daemon_available {
            GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN
        } else {
            GATEWAY_RECOVERY_DRIVER_NONE
        },
    );

    let mut disabled = guardian_test_args();
    disabled.gateway_port = 0;
    assert_mode(
        disabled,
        "not_configured",
        false,
        GATEWAY_RECOVERY_DRIVER_NONE,
    );

    let mut opted_out = guardian_test_args();
    opted_out.no_ensure_gateway = true;
    assert_mode(
        opted_out,
        "failover_disabled_by_adapter",
        false,
        GATEWAY_RECOVERY_DRIVER_NONE,
    );

    let mut legacy = guardian_test_args();
    legacy.legacy_gateway_election = true;
    assert_mode(
        legacy,
        "embedded-fallback",
        false,
        GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION,
    );

    let mut adapter_managed = guardian_test_args();
    adapter_managed.no_ensure_gateway = true;
    adapter_managed.legacy_gateway_election = true;
    assert_mode(
        adapter_managed,
        "embedded-fallback",
        false,
        GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION,
    );

    let mut adapter_managed_disabled = guardian_test_args();
    adapter_managed_disabled.gateway_port = 0;
    adapter_managed_disabled.no_ensure_gateway = true;
    adapter_managed_disabled.legacy_gateway_election = true;
    assert_mode(
        adapter_managed_disabled,
        "not_configured",
        false,
        GATEWAY_RECOVERY_DRIVER_NONE,
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_options_clamp_tiny_nonzero_idle_timeout() {
    let _guard = EnvVarGuard::set("DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS", Some("1"));

    let opts = build_gateway_daemon_options(&guardian_test_args(), PathBuf::from("registry"));

    assert_eq!(
        opts.gateway_idle_timeout_secs, 30,
        "sidecar autolaunch must not let a tiny idle timeout race the first backend registration"
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_options_preserve_zero_idle_timeout_as_persist() {
    let _guard = EnvVarGuard::set("DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS", Some("0"));

    let opts = build_gateway_daemon_options(&guardian_test_args(), PathBuf::from("registry"));

    assert_eq!(
        opts.gateway_idle_timeout_secs, 0,
        "0 remains the explicit persist/no-idle-timeout mode"
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_options_preserve_host_name_and_registry() {
    let mut args = guardian_test_args();
    args.gateway_host = Some("0.0.0.0".to_string());
    args.gateway_name = Some("studio-gateway".to_string());
    let registry_dir = PathBuf::from("/tmp/dcc-mcp-registry-test");

    let opts = build_gateway_daemon_options(&args, registry_dir.clone());
    assert_eq!(opts.host, "0.0.0.0");
    assert_eq!(opts.name.as_deref(), Some("studio-gateway"));
    assert_eq!(opts.registry_dir, registry_dir);
    assert_eq!(opts.remote_host, "0.0.0.0");
    assert_eq!(opts.remote_port, 59765);

    let mut display_name_args = guardian_test_args();
    display_name_args.display_name = Some("Blender-Lookdev".to_string());
    let opts = build_gateway_daemon_options(&display_name_args, PathBuf::from("registry"));
    assert_eq!(opts.host, "127.0.0.1");
    assert_eq!(opts.name.as_deref(), Some("gateway-for-Blender-Lookdev"));
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_options_default_idle_timeout_covers_startup_race() {
    let _guard = EnvVarGuard::set("DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS", None);

    let opts = build_gateway_daemon_options(&guardian_test_args(), PathBuf::from("registry"));

    assert_eq!(
        opts.gateway_idle_timeout_secs, SIDECAR_GATEWAY_IDLE_TIMEOUT_SECS,
        "sidecar-launched gateways need a grace window long enough for slow DCC startup registration"
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn gateway_daemon_options_honour_idle_timeout_env_override() {
    let _guard = EnvVarGuard::set("DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS", Some("45"));

    let opts = build_gateway_daemon_options(&guardian_test_args(), PathBuf::from("registry"));

    assert_eq!(opts.gateway_idle_timeout_secs, 45);
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn publish_guardian_status_writes_live_metadata() {
    use crate::gateway_daemon::GatewayGuardianStatus;
    use crate::sidecar::registry::{
        GATEWAY_GUARDIAN_ACTIVE_KEY, GATEWAY_GUARDIAN_FAILURES_KEY, GATEWAY_GUARDIAN_RESTARTS_KEY,
        publish_guardian_status,
    };

    let dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18812).with_pid(std::process::id());
    entry.instance_id = uuid::Uuid::new_v4();
    let key = entry.key();
    registry.register(entry).expect("register");

    // Simulate a guardian that has seen 3 consecutive failures and
    // performed 1 restart, and is still running.
    let status = GatewayGuardianStatus {
        consecutive_failures: 3,
        restart_attempts: 1,
        guardian_running: true,
        failure_threshold: 2,
    };
    publish_guardian_status(&registry, &key, &status).expect("publish");

    let updated = registry.get(&key).expect("entry still exists");
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_FAILURES_KEY)
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_RESTARTS_KEY)
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("true")
    );
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn publish_guardian_status_is_noop_when_row_gone() {
    use crate::gateway_daemon::GatewayGuardianStatus;
    use crate::sidecar::registry::publish_guardian_status;

    let dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(dir.path()).expect("registry"));
    // A key for a row that was never registered — simulates a
    // shutdown race where the row was deregistered before the
    // publisher's next tick.
    let key = ServiceKey {
        dcc_type: "maya".to_string(),
        instance_id: uuid::Uuid::new_v4(),
    };
    let status = GatewayGuardianStatus {
        consecutive_failures: 0,
        restart_attempts: 0,
        guardian_running: false,
        failure_threshold: 2,
    };
    // Must not panic — just a no-op.
    publish_guardian_status(&registry, &key, &status).expect("noop");
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn publish_guardian_status_skips_unchanged_and_updates_in_place_without_disappearing() {
    use crate::gateway_daemon::GatewayGuardianStatus;
    use crate::sidecar::registry::{
        GATEWAY_GUARDIAN_ACTIVE_KEY, GATEWAY_GUARDIAN_FAILURES_KEY, GATEWAY_GUARDIAN_RESTARTS_KEY,
        publish_guardian_status,
    };

    let dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 18825).with_pid(std::process::id());
    entry.instance_id = uuid::Uuid::new_v4();
    entry.metadata.insert(
        "mcp_url".to_string(),
        "http://127.0.0.1:18825/mcp".to_string(),
    );
    let key = entry.key();
    registry.register(entry).expect("register");
    let sentinel_path = registry.sentinel_path_for(&key);
    assert!(sentinel_path.exists());

    let status = GatewayGuardianStatus {
        consecutive_failures: 1,
        restart_attempts: 0,
        guardian_running: true,
        failure_threshold: 2,
    };
    publish_guardian_status(&registry, &key, &status).expect("first publish");

    // Second publish with identical status must skip writing services.json.
    let services_path = dir.path().join("services.json");
    let services_before = std::fs::read(&services_path).expect("read services.json");
    publish_guardian_status(&registry, &key, &status).expect("unchanged publish");
    let services_after = std::fs::read(&services_path).expect("read services.json after skip");
    assert_eq!(
        services_before, services_after,
        "unchanged status must not rewrite services.json"
    );

    // Changing status updates metadata in-place without dropping sentinel or existing metadata.
    let status2 = GatewayGuardianStatus {
        consecutive_failures: 2,
        restart_attempts: 1,
        guardian_running: true,
        failure_threshold: 2,
    };
    assert!(registry.owns_sentinel(&key));
    publish_guardian_status(&registry, &key, &status2).expect("changed publish");
    assert!(registry.owns_sentinel(&key));
    assert!(sentinel_path.exists());

    let updated = registry.get(&key).expect("row must never disappear");
    assert_eq!(
        updated.metadata.get("mcp_url").map(String::as_str),
        Some("http://127.0.0.1:18825/mcp")
    );
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_FAILURES_KEY)
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_RESTARTS_KEY)
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("true")
    );
}

#[cfg(feature = "gateway-daemon")]
#[tokio::test(flavor = "current_thread")]
async fn spawn_guardian_status_publisher_skips_unchanged_ticks_off_runtime() {
    use crate::gateway_daemon::{GatewayGuardianSettings, spawn_gateway_guardian};
    use crate::sidecar::registry::GATEWAY_GUARDIAN_ACTIVE_KEY;

    let dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(
        FileRegistry::open_async(dir.path())
            .await
            .expect("registry"),
    );
    let entry = ServiceEntry::new("unreal", "127.0.0.1", 18826).with_pid(std::process::id());
    let key = entry.key();
    registry.register_async(entry).await.expect("register");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let health_app = axum::Router::new().route(
        "/health",
        axum::routing::get(|| async { axum::http::StatusCode::OK }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, health_app).await.unwrap();
    });

    let opts = crate::gateway_daemon::EnsureGatewayOptions {
        host: "127.0.0.1".to_string(),
        port,
        name: Some("guardian-pub-test".to_string()),
        registry_dir: dir.path().to_path_buf(),
        remote_host: "127.0.0.1".to_string(),
        remote_port: 0,
        crate_version: None,
        adapter_version: None,
        adapter_dcc: None,
        gateway_idle_timeout_secs: 30,
    };
    let guardian = spawn_gateway_guardian(opts, GatewayGuardianSettings::from_env());
    let publisher = spawn_guardian_status_publisher(
        guardian.clone(),
        registry.clone(),
        key.clone(),
        Duration::from_millis(15),
    );

    tokio::time::sleep(Duration::from_millis(80)).await;
    let updated = registry.get_async(key.clone()).await.unwrap().unwrap();
    assert_eq!(
        updated
            .metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("true")
    );

    let services_path = dir.path().join("services.json");
    let snap_bytes = std::fs::read(&services_path).unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        std::fs::read(&services_path).unwrap(),
        snap_bytes,
        "steady-state guardian ticks must not rewrite services.json"
    );

    publisher.abort();
    guardian.abort();
    server.abort();
}

#[tokio::test(flavor = "current_thread")]
async fn sidecar_heartbeat_keeps_runtime_responsive() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(
        FileRegistry::open_async(registry_dir.path())
            .await
            .expect("registry"),
    );
    let entry = ServiceEntry::new("maya", "127.0.0.1", 55202)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    let key = entry.key();
    registry
        .register_async(entry.clone())
        .await
        .expect("register");

    let hb_handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        SidecarHeartbeatState::new(entry),
        Duration::from_millis(10),
    );
    let before = registry
        .get_async(key.clone())
        .await
        .unwrap()
        .unwrap()
        .last_heartbeat;

    // Sibling async timer must progress smoothly on a single-thread runtime.
    let mut ticks = 0u32;
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(15)).await;
        ticks += 1;
    }
    assert_eq!(ticks, 4);
    hb_handle.abort();

    let after = registry
        .get_async(key)
        .await
        .unwrap()
        .unwrap()
        .last_heartbeat;
    assert!(after > before);
}

#[tokio::test]
async fn sidecar_heartbeat_keeps_registry_row_fresh() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let entry = ServiceEntry::new("3dsmax", "127.0.0.1", 55201).with_pid(std::process::id());
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar row");
    let before = registry.get(&key).expect("registered row").last_heartbeat;

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        SidecarHeartbeatState::new(entry.clone()),
        Duration::from_millis(10),
    );
    tokio::time::sleep(Duration::from_millis(40)).await;
    handle.abort();

    let after = registry.get(&key).expect("heartbeat row").last_heartbeat;
    assert!(
        after > before,
        "sidecar heartbeat must advance while the sidecar process is alive"
    );
}

#[tokio::test]
async fn sidecar_heartbeat_restores_a_row_removed_by_gateway_restart() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 0)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = dcc_mcp_transport::discovery::types::ServiceStatus::Booting;
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar boot row");

    let hb_state = SidecarHeartbeatState::new(entry);
    let addr: std::net::SocketAddr = "127.0.0.1:55202".parse().expect("socket addr");
    let url = format!("http://{addr}/mcp");
    let published = crate::sidecar::registry::republish_mcp_listener_values(
        &registry,
        &key,
        addr,
        url.clone(),
        true,
    )
    .expect("publish live listener");
    hb_state.update_entry(published);

    // Simulate a gateway restart rewriting services.json and dropping the row
    // before the heartbeat task performs its first get_async read.
    registry.deregister(&key).expect("simulate gateway rewrite");

    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if registry.get(&key).is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore the missing registry row"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let restored = registry.get(&key).expect("restored sidecar row");
    assert_eq!(restored.dcc_type, "maya");
    assert_eq!(restored.port, 55202);
    assert_eq!(
        restored.status,
        dcc_mcp_transport::discovery::types::ServiceStatus::Available
    );
    assert_eq!(
        restored.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
    assert_eq!(restored.host_pid, Some(std::process::id()));
}

#[tokio::test]
async fn sidecar_heartbeat_stop_restores_prevents_restore_after_deregister() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let entry = ServiceEntry::new("houdini", "127.0.0.1", 55203)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register sidecar row");

    let hb_state = SidecarHeartbeatState::new(entry);
    hb_state.stop_restores();
    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    registry.deregister(&key).expect("deregister on shutdown");

    let _ = tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("heartbeat task should exit after stop_restores");

    assert!(
        registry.get(&key).is_none(),
        "stopped heartbeat must not restore a deregistered sidecar row"
    );
}

#[tokio::test]
async fn sidecar_heartbeat_does_not_revert_ready_entry_from_stale_read() {
    let registry_dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 55204)
        .with_pid(std::process::id())
        .with_host_pid(std::process::id());
    entry.status = dcc_mcp_transport::discovery::types::ServiceStatus::Booting;
    entry.metadata.insert(
        DISPATCH_STATUS_METADATA_KEY.to_string(),
        DISPATCH_STATUS_UNAVAILABLE.to_string(),
    );
    let key = entry.key();
    registry
        .register(entry.clone())
        .expect("register booting sidecar row");

    let hb_state = SidecarHeartbeatState::new(entry);
    // Simulate the heartbeat capturing generation and reading the non-zero-port
    // Booting/unavailable row right before host-rpc reconnect marks it ready.
    let observed_gen = hb_state.entry_generation();
    let stale_read = registry.get(&key).expect("stale booting row");

    let ready = crate::sidecar::registry::mark_sidecar_dispatch_ready_async(&registry, &key)
        .await
        .expect("mark sidecar dispatch ready");
    hb_state.update_entry(ready);

    // The stale read finishes after update_entry(Available/ready) and must not
    // revert the cached entry back to Booting/unavailable.
    hb_state.update_entry_from_read(observed_gen, stale_read);
    let cached = hb_state.snapshot_entry();
    assert_eq!(
        cached.status,
        dcc_mcp_transport::discovery::types::ServiceStatus::Available
    );
    assert_eq!(
        cached
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );

    // Simulate a gateway restart removing the row and verify the heartbeat
    // restores the Available/ready entry rather than the stale Booting row.
    registry.deregister(&key).expect("simulate gateway rewrite");
    let handle = spawn_sidecar_heartbeat(
        registry.clone(),
        key.clone(),
        hb_state,
        Duration::from_millis(10),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if registry.get(&key).is_some() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sidecar heartbeat did not restore the missing registry row"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    handle.abort();

    let restored = registry.get(&key).expect("restored sidecar row");
    assert_eq!(restored.dcc_type, "blender");
    assert_eq!(restored.port, 55204);
    assert_eq!(
        restored.status,
        dcc_mcp_transport::discovery::types::ServiceStatus::Available
    );
    assert_eq!(
        restored
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
}

/// PPID-watch happy path: spawn a real child process, register a sidecar
/// pinned to that child's PID, kill the child, assert the sidecar exits
/// quickly and the FileRegistry row is gone.
///
/// Uses a real OS process (not the current pid) to avoid the "watch_pid
/// is the sidecar itself" footgun.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ppid_watch_exits_on_parent_death() {
    let registry_dir = TempDir::new().expect("tempdir");

    // Spawn a long-sleeping child; we'll kill it to simulate DCC death.
    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "test-dcc".to_string();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        // Use the `stub` scheme so the HostRpcClient connects
        // immediately (no I/O) and the focus of this test stays
        // on the PPID-watch path. The commandport scheme is
        // exercised separately by `commandport_connects_to_fake_server`.
        host_rpc: "stub://localhost:0".to_string(),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(Uuid::new_v4()),
        display_name: Some("test-sidecar".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 2,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };
    let pinned_uuid = args.instance_id.unwrap();

    // Run the sidecar in the background; it should register itself,
    // then exit shortly after we kill the parent.
    let sidecar_handle = tokio::spawn(async move { run(args).await });

    // Wait for registration to land before killing the parent — gives
    // the sidecar a fair shot at writing to FileRegistry.
    wait_for_registration(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(2),
    )
    .await
    .expect("sidecar registered itself within 2s");

    // Kill the parent.
    child.kill().expect("kill sleep child");
    let _ = child.wait();

    // Sidecar should exit within ~250ms of detecting parent death
    // (50ms poll + a couple of ticks of slack on slow CI).
    let exit_deadline = Instant::now() + Duration::from_secs(3);
    let result = tokio::time::timeout_at(
        tokio::time::Instant::from_std(exit_deadline),
        sidecar_handle,
    )
    .await
    .expect("sidecar did not exit within 3s of parent death")
    .expect("sidecar task did not panic");
    result.expect("sidecar run returned an error");

    // FileRegistry row must be gone (deregister ran in the shutdown path).
    let registry = FileRegistry::new(registry_dir.path()).expect("reopen registry");
    let key = ServiceKey {
        dcc_type: key_dcc,
        instance_id: pinned_uuid,
    };
    assert!(
        registry.get(&key).is_none(),
        "sidecar should have deregistered itself; row still present"
    );
}

/// `stub://` is a test placeholder, not proof that a real DCC dispatcher
/// is callable. A production sidecar using it must stay non-routable so
/// plugin startup code cannot mistake process registration for tool
/// readiness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stub_host_rpc_is_unavailable_without_test_opt_in() {
    let registry_dir = TempDir::new().expect("tempdir");

    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "maya".to_string();
    let pinned_uuid = Uuid::new_v4();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        host_rpc: "stub://localhost:0".to_string(),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(pinned_uuid),
        display_name: Some("stub-sidecar".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 1,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let sidecar_handle = tokio::spawn(async move { run(args).await });

    wait_for_registration(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(2),
    )
    .await
    .expect("sidecar registered itself within 2s");
    let failed_row = wait_for_unavailable_listener(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(3),
    )
    .await
    .expect("stub sidecar should publish an unavailable diagnostic listener");
    assert_eq!(failed_row.status, ServiceStatus::Booting);
    assert_eq!(
        failed_row
            .metadata
            .get(HOST_RPC_SCHEME_METADATA_KEY)
            .map(String::as_str),
        Some("stub")
    );
    assert_eq!(
        failed_row
            .metadata
            .get(FAILURE_STAGE_METADATA_KEY)
            .map(String::as_str),
        Some("host-rpc-stub")
    );
    assert!(
        failed_row
            .metadata
            .get(FAILURE_REASON_METADATA_KEY)
            .is_some_and(|reason| reason.contains("test-only")),
        "stub failure reason should tell installers it is not dispatch-ready"
    );

    let mcp_url = failed_row
        .metadata
        .get("mcp_url")
        .expect("diagnostic listener should publish mcp_url")
        .clone();
    let base_url = mcp_url
        .strip_suffix("/mcp")
        .expect("sidecar mcp_url should end with /mcp");
    let ready_response = reqwest::Client::new()
        .get(format!("{base_url}/v1/readyz"))
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .expect("GET diagnostic /v1/readyz");
    assert_eq!(
        ready_response.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    let ready_body: serde_json::Value = ready_response
        .json()
        .await
        .expect("parse diagnostic /v1/readyz");
    assert_eq!(ready_body["dispatcher"], false);

    let body: serde_json::Value = post_mcp(
        &mcp_url,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": "stub-not-ready",
            "method": "tools/call",
            "params": {
                "name": "maya_diagnostics__ping",
                "arguments": {}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse diagnostic tools/call response");
    assert_eq!(body["error"]["message"], "transport-error");
    assert_eq!(body["error"]["data"]["kind"], "transport-error");
    assert!(
        body["error"]["data"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("stub://"),
        "diagnostic tools/call should preserve the stub URI failure: {body}"
    );

    child.kill().expect("kill sleep child");
    let _ = child.wait();

    let result = tokio::time::timeout(Duration::from_secs(3), sidecar_handle)
        .await
        .expect("sidecar exited after parent death")
        .expect("no panic");
    result.expect("run() returned ok");
}

/// End-to-end commandport happy path: spawn a fake TCP server,
/// spawn the sidecar with ``commandport://127.0.0.1:<port>``,
/// assert the fake server observes the bootstrap line (proving
/// the URI router picked CommandPortClient AND that connect()'s
/// bootstrap-injection step ran), then kill the parent surrogate
/// and assert clean exit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_connects_to_fake_server() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    let registry_dir = TempDir::new().expect("tempdir");

    // Bind a fake "Maya commandPort" on an OS-assigned port.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 0");
    let port = listener.local_addr().expect("local_addr").port();
    let (connect_tx, connect_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        // Accept one connection, reply to the bootstrap line, then
        // hold the socket open until teardown.
        if let Ok((mut stream, _)) = listener.accept().await {
            let _ = connect_tx.send(());
            let (read_half, mut write_half) = stream.split();
            let mut reader = BufReader::new(read_half);
            let mut bootstrap_line = String::new();
            let _ = reader.read_line(&mut bootstrap_line).await;
            // `exec()` evaluates to None in commandPort's reply path.
            let _ = write_half.write_all(b"None\n").await;
            let _ = write_half.flush().await;
            // Keep the socket alive until the sidecar tears down.
            // 5s is more than enough for this test's lifetime.
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "maya".to_string();
    let pinned_uuid = Uuid::new_v4();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        host_rpc: format!("commandport://127.0.0.1:{port}"),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(pinned_uuid),
        display_name: Some("test-maya".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 2,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let sidecar_handle = tokio::spawn(async move { run(args).await });

    // Confirm the sidecar's CommandPortClient actually connected
    // — this proves the URI router picked the right impl AND
    // that the connect() path is wired through end-to-end.
    tokio::time::timeout(Duration::from_secs(3), connect_rx)
        .await
        .expect("sidecar must connect to fake commandPort within 3s")
        .expect("connect channel closed without firing");

    // Confirm the registry row landed too (orthogonal to the
    // connect — the row is written before connect attempts).
    wait_for_registration(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(2),
    )
    .await
    .expect("sidecar registered itself within 2s");
    let ready_row = wait_for_dispatch_status(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        DISPATCH_STATUS_READY,
        Duration::from_secs(3),
    )
    .await
    .expect("sidecar must publish dispatch-ready metadata");
    assert_eq!(ready_row.status, ServiceStatus::Available);
    assert_ne!(ready_row.port, 0);
    assert_eq!(
        ready_row
            .metadata
            .get(HOST_RPC_SCHEME_METADATA_KEY)
            .map(String::as_str),
        Some("commandport")
    );
    assert!(ready_row.metadata.contains_key("mcp_url"));
    assert!(
        ready_row
            .metadata
            .contains_key(DISPATCH_READY_AT_UNIX_METADATA_KEY),
        "dispatch-ready row should include a timestamp"
    );

    // Kill the parent and assert clean shutdown.
    child.kill().expect("kill sleep child");
    let _ = child.wait();

    let result = tokio::time::timeout(Duration::from_secs(3), sidecar_handle)
        .await
        .expect("sidecar exited within 3s of parent death")
        .expect("sidecar task did not panic");
    result.expect("sidecar run returned ok");

    let registry = FileRegistry::new(registry_dir.path()).expect("reopen");
    let key = ServiceKey {
        dcc_type: key_dcc,
        instance_id: pinned_uuid,
    };
    assert!(
        registry.get(&key).is_none(),
        "sidecar must have deregistered itself"
    );
}

/// End-to-end dispatch proof: a ready sidecar must not only register a
/// commandPort-backed MCP URL, it must route one real `tools/call` through the
/// listener, HostRpcClient, and fake DCC dispatcher.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commandport_sidecar_dispatches_tools_call_to_fake_server() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    let registry_dir = TempDir::new().expect("tempdir");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 0");
    let port = listener.local_addr().expect("local_addr").port();
    let (call_line_tx, call_line_rx) = oneshot::channel::<String>();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let (read_half, mut write_half) = stream.split();
            let mut reader = BufReader::new(read_half);

            let mut bootstrap_line = String::new();
            let _ = reader.read_line(&mut bootstrap_line).await;
            let _ = write_half.write_all(b"None\n").await;
            let _ = write_half.flush().await;

            let mut call_line = String::new();
            let _ = reader.read_line(&mut call_line).await;
            let _ = call_line_tx.send(call_line);
            let _ = write_half
                .write_all(
                    br#"{"success":true,"request_id":"sidecar-call-1","object_name":"pSphere1"}"#,
                )
                .await;
            let _ = write_half.write_all(b"\n").await;
            let _ = write_half.flush().await;

            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "maya".to_string();
    let pinned_uuid = Uuid::new_v4();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        host_rpc: format!("commandport://127.0.0.1:{port}"),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(pinned_uuid),
        display_name: Some("dispatch-maya".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 2,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let sidecar_handle = tokio::spawn(async move { run(args).await });

    let ready_row = wait_for_dispatch_status(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        DISPATCH_STATUS_READY,
        Duration::from_secs(3),
    )
    .await
    .expect("sidecar must publish dispatch-ready metadata");
    let mcp_url = ready_row
        .metadata
        .get("mcp_url")
        .expect("ready sidecar should publish mcp_url")
        .clone();

    let body: serde_json::Value = post_mcp(
        &mcp_url,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": "sidecar-call-1",
            "method": "tools/call",
            "params": {
                "name": "maya_primitives__create_sphere",
                "arguments": {"radius": 2.5}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse sidecar tools/call response");

    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["id"], "sidecar-call-1");
    assert_eq!(body["result"]["isError"], false);
    assert_eq!(body["result"]["structuredContent"]["success"], true);
    assert_eq!(
        body["result"]["structuredContent"]["object_name"],
        "pSphere1"
    );
    let content_text = body["result"]["content"][0]["text"]
        .as_str()
        .expect("CallToolResult.content[0].text must be a JSON string");
    let content_payload: serde_json::Value =
        serde_json::from_str(content_text).expect("content[0].text must be valid JSON");
    assert_eq!(content_payload["success"], true);
    assert_eq!(content_payload["object_name"], "pSphere1");

    let call_line = tokio::time::timeout(Duration::from_secs(2), call_line_rx)
        .await
        .expect("fake commandPort should receive a tools/call line")
        .expect("call line channel closed");
    assert!(
        call_line.contains("dcc_mcp_maya._sidecar"),
        "wire expression should invoke the Maya sidecar dispatcher: {call_line:?}"
    );
    assert!(
        call_line.contains("maya_primitives__create_sphere"),
        "wire frame should include the tool slug: {call_line:?}"
    );
    assert!(
        call_line.contains("\"radius\":2.5"),
        "wire frame should include serialized arguments: {call_line:?}"
    );
    assert!(
        call_line.contains("\"request_id\":\"sidecar-call-1\""),
        "wire frame should preserve the JSON-RPC id as request_id: {call_line:?}"
    );

    child.kill().expect("kill sleep child");
    let _ = child.wait();

    let result = tokio::time::timeout(Duration::from_secs(3), sidecar_handle)
        .await
        .expect("sidecar exited within 3s of parent death")
        .expect("sidecar task did not panic");
    result.expect("sidecar run returned ok");
}

/// Soft-failure path: when the URI's host:port is dead, the sidecar
/// logs a warning but **keeps running** so its FileRegistry row
/// stays visible and PPID-watch can still detect parent death.
/// The gateway sees a registered-but-disconnected backend and
/// routes around it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_survives_failed_initial_connect() {
    use tokio::net::TcpListener;

    let registry_dir = TempDir::new().expect("tempdir");

    // Allocate a port and immediately drop the listener so any
    // connect attempt sees ECONNREFUSED quickly.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_port = listener.local_addr().expect("local_addr").port();
    drop(listener);

    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "maya".to_string();
    let pinned_uuid = Uuid::new_v4();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        host_rpc: format!("commandport://127.0.0.1:{dead_port}"),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(pinned_uuid),
        display_name: None,
        app_version: None,
        adapter_version: None,
        discovery_mcp_url: None,
        metadata_file: None,
        // 300ms is plenty for ECONNREFUSED on Windows; bumps any
        // slow CI well above the noise floor while keeping the
        // test snappy in the common case.
        connect_timeout_secs: 1,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let sidecar_handle = tokio::spawn(async move { run(args).await });

    // Even with connect failed, the sidecar must register itself
    // — that's the whole point of the soft-failure contract.
    wait_for_registration(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(3),
    )
    .await
    .expect("sidecar must register even when connect fails");
    let failed_row = wait_for_unavailable_listener(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(3),
    )
    .await
    .expect("sidecar should expose host-rpc failure metadata and diagnostic listener");
    assert_eq!(failed_row.status, ServiceStatus::Booting);
    assert_ne!(
        failed_row.port, 0,
        "unavailable sidecar still publishes a diagnostic listener"
    );
    assert_eq!(
        failed_row
            .metadata
            .get(HOST_RPC_SCHEME_METADATA_KEY)
            .map(String::as_str),
        Some("commandport")
    );
    assert_eq!(
        failed_row
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_UNAVAILABLE)
    );
    assert_eq!(
        failed_row
            .metadata
            .get(FAILURE_STAGE_METADATA_KEY)
            .map(String::as_str),
        Some("host-rpc-connect")
    );
    assert!(
        failed_row
            .metadata
            .get(FAILURE_REASON_METADATA_KEY)
            .is_some_and(|reason| reason.contains("host-rpc connect"))
    );
    let mcp_url = failed_row
        .metadata
        .get("mcp_url")
        .expect("diagnostic listener should publish mcp_url")
        .clone();
    let body: serde_json::Value = post_mcp(
        &mcp_url,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": "failed-connect",
            "method": "tools/call",
            "params": {
                "name": "maya_primitives__create_sphere",
                "arguments": {}
            }
        }),
    )
    .await
    .json()
    .await
    .expect("parse diagnostic tools/call response");
    assert_eq!(body["error"]["message"], "transport-error");
    assert_eq!(body["error"]["data"]["kind"], "transport-error");
    assert!(
        body["error"]["data"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("host-rpc connect"),
        "diagnostic listener should preserve startup failure: {body}"
    );

    child.kill().expect("kill sleep child");
    let _ = child.wait();

    let result = tokio::time::timeout(Duration::from_secs(4), sidecar_handle)
        .await
        .expect("sidecar exited after parent death")
        .expect("no panic");
    result.expect("run() returned ok");
}

/// Delayed-dispatcher path: a DCC plugin may spawn the sidecar before its
/// commandPort / Qt dispatcher is accepting connections. The sidecar should
/// start non-routable, keep watching the still-live parent, then promote the
/// same registry row once host RPC appears.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_reconnects_when_host_rpc_appears_after_startup() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    let registry_dir = TempDir::new().expect("tempdir");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let delayed_port = listener.local_addr().expect("local_addr").port();
    drop(listener);

    let mut child = std::process::Command::new(sleep_cmd())
        .args(sleep_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep child");

    let parent_pid = child.id();
    let key_dcc = "maya".to_string();
    let pinned_uuid = Uuid::new_v4();
    let args = SidecarArgs {
        dcc: key_dcc.clone(),
        host_rpc: format!("commandport://127.0.0.1:{delayed_port}"),
        watch_pid: parent_pid,
        registry_dir: Some(registry_dir.path().to_path_buf()),
        instance_id: Some(pinned_uuid),
        display_name: Some("delayed-maya".to_string()),
        app_version: None,
        adapter_version: Some("0.0.0-test".to_string()),
        discovery_mcp_url: None,
        metadata_file: None,
        connect_timeout_secs: 1,
        allow_stub_dispatch_ready: false,
        ppid_poll_ms: Some(50),
        gateway_port: 0,
        no_ensure_gateway: false,
        legacy_gateway_election: false,
        host: "127.0.0.1".to_string(),
        gateway_host: None,
        gateway_name: None,
        gateway_remote_host: "0.0.0.0".to_string(),
        gateway_remote_port: 59765,
    };

    let sidecar_handle = tokio::spawn(async move { run(args).await });

    let failed_row = wait_for_unavailable_listener(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        Duration::from_secs(3),
    )
    .await
    .expect("sidecar should first publish an unavailable diagnostic listener");
    assert_eq!(failed_row.status, ServiceStatus::Booting);
    assert_eq!(
        failed_row
            .metadata
            .get(FAILURE_STAGE_METADATA_KEY)
            .map(String::as_str),
        Some("host-rpc-connect")
    );

    let delayed_listener = TcpListener::bind(("127.0.0.1", delayed_port))
        .await
        .expect("bind delayed fake commandPort");
    let (connect_tx, connect_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = delayed_listener.accept().await {
            let _ = connect_tx.send(());
            let (read_half, mut write_half) = stream.split();
            let mut reader = BufReader::new(read_half);
            let mut bootstrap_line = String::new();
            let _ = reader.read_line(&mut bootstrap_line).await;
            let _ = write_half.write_all(b"None\n").await;
            let _ = write_half.flush().await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    tokio::time::timeout(Duration::from_secs(5), connect_rx)
        .await
        .expect("sidecar should reconnect to delayed commandPort")
        .expect("connect channel closed without firing");

    let ready_row = wait_for_dispatch_status(
        registry_dir.path(),
        &key_dcc,
        pinned_uuid,
        DISPATCH_STATUS_READY,
        Duration::from_secs(5),
    )
    .await
    .expect("sidecar should promote delayed host-rpc connection to ready");
    assert_eq!(ready_row.status, ServiceStatus::Available);
    assert!(!ready_row.metadata.contains_key(FAILURE_STAGE_METADATA_KEY));
    assert!(!ready_row.metadata.contains_key(FAILURE_REASON_METADATA_KEY));
    assert!(
        ready_row
            .metadata
            .contains_key(DISPATCH_READY_AT_UNIX_METADATA_KEY),
        "reconnected sidecar should publish dispatch-ready timestamp"
    );

    let mcp_url = ready_row
        .metadata
        .get("mcp_url")
        .expect("ready row should keep mcp_url")
        .clone();
    let base_url = mcp_url
        .strip_suffix("/mcp")
        .expect("sidecar mcp_url should end with /mcp");
    let ready_response = reqwest::Client::new()
        .get(format!("{base_url}/v1/readyz"))
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .expect("GET reconnected /v1/readyz");
    assert_eq!(ready_response.status(), reqwest::StatusCode::OK);

    child.kill().expect("kill sleep child");
    let _ = child.wait();

    let result = tokio::time::timeout(Duration::from_secs(4), sidecar_handle)
        .await
        .expect("sidecar exited after parent death")
        .expect("no panic");
    result.expect("run() returned ok");
}

fn sleep_cmd() -> &'static str {
    if cfg!(windows) {
        "powershell.exe"
    } else {
        "sleep"
    }
}

fn sleep_args() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["-NoProfile", "-Command", "Start-Sleep -Seconds 60"]
    } else {
        vec!["60"]
    }
}

async fn wait_for_registration(
    registry_dir: &std::path::Path,
    dcc: &str,
    instance_id: Uuid,
    timeout: Duration,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            anyhow::bail!("registry row never appeared");
        }
        // Reopening the registry forces a reload from disk; the
        // background sidecar writes through `flush_to_file`.
        let registry =
            FileRegistry::new(registry_dir).with_context(|| "reopen registry while polling")?;
        let key = ServiceKey {
            dcc_type: dcc.to_string(),
            instance_id,
        };
        if registry.get(&key).is_some() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_dispatch_status(
    registry_dir: &std::path::Path,
    dcc: &str,
    instance_id: Uuid,
    expected: &str,
    timeout: Duration,
) -> anyhow::Result<ServiceEntry> {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            anyhow::bail!("registry row never reached dispatch_status={expected}");
        }
        let registry =
            FileRegistry::new(registry_dir).with_context(|| "reopen registry while polling")?;
        let key = ServiceKey {
            dcc_type: dcc.to_string(),
            instance_id,
        };
        if let Some(row) = registry.get(&key)
            && row
                .metadata
                .get(DISPATCH_STATUS_METADATA_KEY)
                .is_some_and(|status| status == expected)
        {
            return Ok(row);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_unavailable_listener(
    registry_dir: &std::path::Path,
    dcc: &str,
    instance_id: Uuid,
    timeout: Duration,
) -> anyhow::Result<ServiceEntry> {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            anyhow::bail!("registry row never recorded unavailable diagnostic listener");
        }
        let registry =
            FileRegistry::new(registry_dir).with_context(|| "reopen registry while polling")?;
        let key = ServiceKey {
            dcc_type: dcc.to_string(),
            instance_id,
        };
        if let Some(row) = registry.get(&key)
            && row.metadata.contains_key(FAILURE_REASON_METADATA_KEY)
            && row
                .metadata
                .get(DISPATCH_STATUS_METADATA_KEY)
                .is_some_and(|status| status == DISPATCH_STATUS_UNAVAILABLE)
            && row.port != 0
            && row.metadata.contains_key("mcp_url")
        {
            return Ok(row);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn post_mcp(url: &str, body: serde_json::Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(url)
        .json(&body)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .expect("POST diagnostic /mcp")
}

#[test]
fn role_metadata_key_is_stable() {
    // Pin the public constant so downstream tools that grep for it
    // (admin UI / observability dashboards) cannot break silently.
    assert_eq!(ROLE_METADATA_KEY, "dcc_mcp_role");
    assert_eq!(ROLE_PER_DCC_SIDECAR, "per-dcc-sidecar");
}

#[cfg(feature = "gateway-daemon")]
#[test]
fn republish_mcp_listener_and_dispatch_ready_preserve_guardian_metadata_and_sentinel() {
    use crate::gateway_daemon::GatewayGuardianStatus;
    use crate::sidecar::registry::{
        GATEWAY_GUARDIAN_ACTIVE_KEY, GATEWAY_GUARDIAN_FAILURES_KEY, GATEWAY_GUARDIAN_RESTARTS_KEY,
        build_service_entry, mark_sidecar_dispatch_ready, publish_guardian_status,
        republish_mcp_listener_values,
    };

    let dir = TempDir::new().expect("tempdir");
    let registry = Arc::new(FileRegistry::new(dir.path()).expect("registry"));
    let args = guardian_test_args();
    let entry = build_service_entry(&args, dir.path());
    let key = entry.key();
    registry.register(entry).expect("register boot row");
    assert!(registry.owns_sentinel(&key));

    let initial_status = GatewayGuardianStatus {
        consecutive_failures: 2,
        restart_attempts: 1,
        guardian_running: true,
        failure_threshold: 3,
    };
    publish_guardian_status(&registry, &key, &initial_status).expect("publish guardian status");

    let addr: std::net::SocketAddr = "127.0.0.1:18890".parse().unwrap();
    let url = "http://127.0.0.1:18890/mcp".to_string();
    republish_mcp_listener_values(&registry, &key, addr, url.clone(), false)
        .expect("republish diagnostic listener");

    assert!(
        registry.owns_sentinel(&key),
        "republish_mcp_listener_values must preserve sentinel ownership"
    );
    let row = registry.get(&key).expect("row still present");
    assert_eq!(row.status, ServiceStatus::Booting);
    assert_eq!(row.port, 18890);
    assert_eq!(
        row.metadata.get("mcp_url").map(String::as_str),
        Some(url.as_str())
    );
    assert_eq!(
        row.metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_UNAVAILABLE)
    );
    assert_eq!(
        row.metadata
            .get(GATEWAY_GUARDIAN_FAILURES_KEY)
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        row.metadata
            .get(GATEWAY_GUARDIAN_RESTARTS_KEY)
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        row.metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("true")
    );

    let updated_status = GatewayGuardianStatus {
        consecutive_failures: 0,
        restart_attempts: 2,
        guardian_running: true,
        failure_threshold: 3,
    };
    publish_guardian_status(&registry, &key, &updated_status).expect("update guardian status");
    mark_sidecar_dispatch_ready(&registry, &key).expect("mark dispatch ready");

    assert!(
        registry.owns_sentinel(&key),
        "mark_sidecar_dispatch_ready must preserve sentinel ownership"
    );
    let ready = registry.get(&key).expect("ready row still present");
    assert_eq!(ready.status, ServiceStatus::Available);
    assert_eq!(
        ready
            .metadata
            .get(DISPATCH_STATUS_METADATA_KEY)
            .map(String::as_str),
        Some(DISPATCH_STATUS_READY)
    );
    assert_eq!(
        ready
            .metadata
            .get(GATEWAY_GUARDIAN_FAILURES_KEY)
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(
        ready
            .metadata
            .get(GATEWAY_GUARDIAN_RESTARTS_KEY)
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        ready
            .metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("true")
    );

    // Concurrent race between guardian publisher, listener republish / dispatch ready, and reader.
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let reg_pub = Arc::clone(&registry);
    let key_pub = key.clone();
    let b_pub = Arc::clone(&barrier);
    let t_pub = std::thread::spawn(move || {
        b_pub.wait();
        for i in 0..30u32 {
            let st = GatewayGuardianStatus {
                consecutive_failures: i % 3,
                restart_attempts: u64::from(i / 3),
                guardian_running: true,
                failure_threshold: 3,
            };
            publish_guardian_status(&reg_pub, &key_pub, &st).expect("concurrent guardian publish");
        }
    });

    let reg_ready = Arc::clone(&registry);
    let key_ready = key.clone();
    let b_ready = Arc::clone(&barrier);
    let t_ready = std::thread::spawn(move || {
        b_ready.wait();
        for i in 0..30u16 {
            if i % 2 == 0 {
                let a: std::net::SocketAddr = format!("127.0.0.1:{}", 18900 + i).parse().unwrap();
                republish_mcp_listener_values(
                    &reg_ready,
                    &key_ready,
                    a,
                    format!("http://127.0.0.1:{}/mcp", 18900 + i),
                    false,
                )
                .expect("concurrent republish");
            } else {
                mark_sidecar_dispatch_ready(&reg_ready, &key_ready).expect("concurrent ready");
            }
        }
    });

    let reg_read = Arc::clone(&registry);
    let key_read = key.clone();
    let b_read = Arc::clone(&barrier);
    let done_read = Arc::clone(&done);
    let t_read = std::thread::spawn(move || {
        b_read.wait();
        while !done_read.load(std::sync::atomic::Ordering::Relaxed) {
            assert!(
                reg_read.get(&key_read).is_some(),
                "sidecar row must never vanish during concurrent in-place updates"
            );
            assert!(
                reg_read.owns_sentinel(&key_read),
                "sentinel must stay owned during concurrent in-place updates"
            );
        }
    });

    t_pub.join().unwrap();
    t_ready.join().unwrap();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    t_read.join().unwrap();

    let final_status = GatewayGuardianStatus {
        consecutive_failures: 1,
        restart_attempts: 9,
        guardian_running: false,
        failure_threshold: 3,
    };
    publish_guardian_status(&registry, &key, &final_status).expect("final guardian publish");
    mark_sidecar_dispatch_ready(&registry, &key).expect("final dispatch ready");
    let final_row = registry.get(&key).expect("final row");
    assert_eq!(
        final_row
            .metadata
            .get(GATEWAY_GUARDIAN_FAILURES_KEY)
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        final_row
            .metadata
            .get(GATEWAY_GUARDIAN_RESTARTS_KEY)
            .map(String::as_str),
        Some("9")
    );
    assert_eq!(
        final_row
            .metadata
            .get(GATEWAY_GUARDIAN_ACTIVE_KEY)
            .map(String::as_str),
        Some("false")
    );
}
