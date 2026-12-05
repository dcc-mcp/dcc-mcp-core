//! Shared gateway ensure primitives.
//!
//! This crate provides the building blocks for gateway auto-launch in both
//! `dcc-mcp-cli` and `dcc-mcp-sidecar`:
//!
//! - Health check probes (`/health` endpoint)
//! - File-based launch lock with stale reclaim
//! - Detached process spawn (cross-platform)
//! - Gateway-ready polling
//! - PID file read/write/remove
//! - Cross-platform process liveness / termination
//!
//! The orchestrator-level `ensure_gateway_running` stays in each consumer
//! because CLI and sidecar have different lock-conflict behaviour and the
//! sidecar needs version-takeover logic (which depends on `dcc-mcp-gateway`).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde::Serialize;

mod port_holders;

pub use port_holders::listener_pids_on_port;

// ── Constants ──────────────────────────────────────────────────────────────

/// How long to wait for a single `/health` probe before timing out.
pub const HEALTH_TIMEOUT: Duration = Duration::from_millis(600);

/// Default lock staleness: reclaim a lock file older than this.
pub const DEFAULT_LOCK_STALE_SECS: u64 = 30;

/// Env var that overrides the launch-lock staleness threshold (seconds).
pub const ENV_GATEWAY_LAUNCH_LOCK_STALE_SECS: &str = "DCC_MCP_GATEWAY_LAUNCH_LOCK_STALE_SECS";

/// Env var that overrides the gateway-ensure wait timeout (seconds).
pub const ENV_GATEWAY_ENSURE_TIMEOUT_SECS: &str = "DCC_MCP_GATEWAY_ENSURE_TIMEOUT_SECS";

/// Default ensure-wait timeout (15 s) when neither the caller nor the env var
/// provide a value.
pub const DEFAULT_ENSURE_TIMEOUT_SECS: u64 = 15;

/// Context recorded in gateway autolaunch manifests and wait-timeout errors.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GatewayLaunchContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway_idle_timeout_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_dcc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crate_version: Option<String>,
}

impl GatewayLaunchContext {
    pub fn gateway(
        host: &str,
        port: u16,
        remote_host: &str,
        remote_port: u16,
        gateway_idle_timeout_secs: u64,
    ) -> Self {
        Self {
            host: Some(host.to_string()),
            port: Some(port),
            remote_host: Some(remote_host.to_string()),
            remote_port: Some(remote_port),
            gateway_idle_timeout_secs: Some(gateway_idle_timeout_secs),
            ..Self::default()
        }
    }

    pub fn health_url(&self) -> Option<String> {
        match (self.host.as_deref(), self.port) {
            (Some(host), Some(port)) => Some(gateway_health_url(host, port)),
            _ => None,
        }
    }
}

/// Files and process details produced by a detached gateway launch.
#[derive(Debug, Clone)]
pub struct GatewayLaunchArtifacts {
    pub pid: u32,
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub stdout_log: PathBuf,
    pub stderr_log: PathBuf,
    pub manifest_path: PathBuf,
}

/// Extra context for a gateway-ready wait failure.
#[derive(Debug, Clone, Copy, Default)]
pub struct GatewayReadyDiagnostics<'a> {
    pub registry_dir: Option<&'a Path>,
    pub launch_lock: Option<&'a Path>,
    pub launch: Option<&'a GatewayLaunchArtifacts>,
    pub started: Option<Instant>,
    pub gateway_idle_timeout_secs: Option<u64>,
    pub remote_host: Option<&'a str>,
    pub remote_port: Option<u16>,
}

static HEALTH_CLIENT: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

// ── Health check ───────────────────────────────────────────────────────────

/// Check whether the gateway `/health` endpoint responds successfully.
pub async fn gateway_health_ok(host: &str, port: u16) -> bool {
    gateway_health_ok_with_timeout(host, port, HEALTH_TIMEOUT).await
}

/// Check whether the gateway `/health` endpoint responds successfully,
/// with a caller-specified timeout.
pub async fn gateway_health_ok_with_timeout(host: &str, port: u16, timeout: Duration) -> bool {
    let url = format!("http://{host}:{port}/health");
    HEALTH_CLIENT
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .is_ok_and(|resp| resp.status().is_success())
}

/// Build the gateway `/health` URL used by diagnostics and probes.
pub fn gateway_health_url(host: &str, port: u16) -> String {
    format!("http://{host}:{port}/health")
}

// ── Launch lock ────────────────────────────────────────────────────────────

/// A persistent file-based launch lock backed by an OS advisory lock.
///
/// Dropping the lock unlocks the underlying file handle without unlinking
/// `path`, avoiding stale-file unlink TOCTOU races. If the owning process
/// crashes, the OS releases the advisory lock immediately on exit.
#[derive(Debug)]
pub struct LaunchLock {
    _file: File,
    path: PathBuf,
}

impl LaunchLock {
    /// Return the path to the persistent lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LaunchLock {
    fn drop(&mut self) {
        let _ = self._file.unlock();
    }
}

/// Acquire the persistent OS advisory launch lock at `path`.
///
/// Maps lock contention (`TryLockError::WouldBlock`) to
/// [`std::io::ErrorKind::AlreadyExists`] for caller compatibility.
pub fn acquire_launch_lock(path: &Path) -> std::io::Result<LaunchLock> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => {
            use std::io::{Seek, SeekFrom, Write};
            let mut file_ref = &file;
            let _ = file_ref.seek(SeekFrom::Start(0));
            let _ = file.set_len(0);
            let _ = writeln!(file_ref, "pid={}", std::process::id());
            Ok(LaunchLock {
                _file: file,
                path: path.to_path_buf(),
            })
        }
        Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("launch lock {} is held by another process", path.display()),
        )),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

/// Acquire the launch lock at `path`.
///
/// `_stale_after` is retained for API compatibility; OS advisory locks are
/// released immediately by the kernel if a holder exits or crashes, so
/// mtime-based unlinking is neither needed nor performed.
pub fn acquire_launch_lock_with_stale(
    path: &Path,
    _stale_after: Duration,
) -> std::io::Result<LaunchLock> {
    acquire_launch_lock(path)
}

/// Acquire the launch lock at `path` (alias for [`acquire_launch_lock`]).
pub fn create_launch_lock(path: &Path) -> std::io::Result<LaunchLock> {
    acquire_launch_lock(path)
}

/// Read the launch lock staleness threshold from the env, falling back to
/// [`DEFAULT_LOCK_STALE_SECS`].
pub fn gateway_launch_lock_stale_after() -> Duration {
    std::env::var(ENV_GATEWAY_LAUNCH_LOCK_STALE_SECS)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(DEFAULT_LOCK_STALE_SECS))
}

/// Probe whether a launch lock is free without unlinking an active holder.
///
/// Returns `Ok(true)` if the lock file is absent or unlocked, `Ok(false)` if
/// another process currently holds the OS advisory lock.
pub fn remove_stale_launch_lock(path: &Path, _stale_after: Duration) -> std::io::Result<bool> {
    let file = match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(err) => return Err(err),
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            Ok(true)
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

/// Check whether a launch lock file is currently unheld (or absent).
pub fn launch_lock_is_stale(path: &Path, _stale_after: Duration) -> std::io::Result<bool> {
    remove_stale_launch_lock(path, Duration::ZERO)
}

// ── Timeout resolution ─────────────────────────────────────────────────────

/// Resolve the effective ensure timeout: env var
/// `DCC_MCP_GATEWAY_ENSURE_TIMEOUT_SECS` takes priority, then the
/// caller-supplied `explicit_secs`, then the crate default (15 s).
pub fn resolve_ensure_timeout_secs(explicit_secs: u64) -> u64 {
    std::env::var(ENV_GATEWAY_ENSURE_TIMEOUT_SECS)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or({
            if explicit_secs > 0 {
                explicit_secs
            } else {
                DEFAULT_ENSURE_TIMEOUT_SECS
            }
        })
}

// ── Wait for ready ─────────────────────────────────────────────────────────

/// Poll the gateway `/health` endpoint until it responds successfully or the
/// `timeout` expires.
pub async fn wait_gateway_ready(host: &str, port: u16, timeout: Duration) -> anyhow::Result<()> {
    wait_gateway_ready_with_diagnostics(host, port, timeout, GatewayReadyDiagnostics::default())
        .await
}

/// Poll the gateway `/health` endpoint with extra failure diagnostics.
pub async fn wait_gateway_ready_with_diagnostics(
    host: &str,
    port: u16,
    timeout: Duration,
    diagnostics: GatewayReadyDiagnostics<'_>,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if gateway_health_ok(host, port).await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    anyhow::bail!(
        "{}",
        gateway_ready_timeout_message(host, port, timeout, diagnostics)
    )
}

/// Build the detailed timeout message used by wait helpers.
pub fn gateway_ready_timeout_message(
    host: &str,
    port: u16,
    timeout: Duration,
    diagnostics: GatewayReadyDiagnostics<'_>,
) -> String {
    let mut parts = vec![format!(
        "gateway did not become healthy at {} within {:?}",
        gateway_health_url(host, port),
        timeout
    )];
    if let Some(started) = diagnostics.started {
        parts.push(format!("elapsed_ms={}", started.elapsed().as_millis()));
    }
    if let Some(registry_dir) = diagnostics.registry_dir {
        parts.push(format!("registry_dir={}", registry_dir.display()));
    }
    if let Some(lock_path) = diagnostics.launch_lock {
        parts.push(format!("launch_lock={}", lock_path.display()));
        parts.push(format!("launch_lock_exists={}", lock_path.exists()));
    }
    if let Some(idle_timeout) = diagnostics.gateway_idle_timeout_secs {
        parts.push(format!("gateway_idle_timeout_secs={idle_timeout}"));
    }
    match (diagnostics.remote_host, diagnostics.remote_port) {
        (Some(remote_host), Some(remote_port)) => {
            parts.push(format!("remote={remote_host}:{remote_port}"));
        }
        (Some(remote_host), None) => {
            parts.push(format!("remote_host={remote_host}"));
        }
        (None, Some(remote_port)) => {
            parts.push(format!("remote_port={remote_port}"));
        }
        (None, None) => {}
    }
    if let Some(launch) = diagnostics.launch {
        let args = launch
            .args
            .iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(" ");
        parts.extend([
            format!("spawned_pid={}", launch.pid),
            format!("executable={}", launch.executable.display()),
            format!("args={args}"),
            format!("stdout_log={}", launch.stdout_log.display()),
            format!("stderr_log={}", launch.stderr_log.display()),
            format!("manifest={}", launch.manifest_path.display()),
        ]);
    } else {
        parts.push("spawned_pid=<none>".to_string());
    }
    parts.join("; ")
}

// ── Spawn ──────────────────────────────────────────────────────────────────

/// Spawn a detached gateway process from the given `exe` binary.
///
/// Returns the child process ID. The caller is responsible for resolving the
/// binary path (e.g. via gateway discovery or `current_exe`).
pub fn spawn_detached_gateway(
    exe: &Path,
    args: &[OsString],
    registry_dir: &Path,
) -> anyhow::Result<u32> {
    let artifacts = spawn_detached_gateway_with_context(
        exe,
        args,
        registry_dir,
        GatewayLaunchContext::default(),
    )?;
    Ok(artifacts.pid)
}

/// Spawn a detached gateway and keep stdout/stderr plus a JSON manifest in
/// the registry directory for post-failure debugging.
pub fn spawn_detached_gateway_with_context(
    exe: &Path,
    args: &[OsString],
    registry_dir: &Path,
    context: GatewayLaunchContext,
) -> anyhow::Result<GatewayLaunchArtifacts> {
    let prefix = gateway_autolaunch_prefix(&context);
    let stdout_log = registry_dir.join(format!("{prefix}-stdout.log"));
    let stderr_log = registry_dir.join(format!("{prefix}-stderr.log"));
    let manifest_path = registry_dir.join(format!("{prefix}.json"));
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env("DCC_MCP_REGISTRY_DIR", registry_dir)
        .stdin(Stdio::null())
        .stdout(log_stdio_or_null(&stdout_log, "stdout"))
        .stderr(log_stdio_or_null(&stderr_log, "stderr"));

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("spawning gateway from {}", exe.display()))?;
    let artifacts = GatewayLaunchArtifacts {
        pid: child.id(),
        executable: exe.to_path_buf(),
        args: args.to_vec(),
        stdout_log,
        stderr_log,
        manifest_path,
    };
    write_launch_manifest(registry_dir, &context, &artifacts);
    Ok(artifacts)
}

/// Build the command-line arguments for a standalone gateway process.
pub fn gateway_command_args(
    host: &str,
    port: u16,
    name: Option<&str>,
    remote_host: &str,
    remote_port: u16,
    gateway_idle_timeout_secs: u64,
) -> Vec<OsString> {
    let mut cargs = vec![
        OsString::from("gateway"),
        OsString::from("--host"),
        OsString::from(host),
        OsString::from("--port"),
        OsString::from(port.to_string()),
        OsString::from("--remote-host"),
        OsString::from(remote_host),
        OsString::from("--remote-port"),
        OsString::from(remote_port.to_string()),
        OsString::from("--gateway-idle-timeout-secs"),
        OsString::from(gateway_idle_timeout_secs.to_string()),
    ];
    if let Some(name) = name
        && !name.trim().is_empty()
    {
        cargs.push(OsString::from("--name"));
        cargs.push(OsString::from(name));
    }
    cargs
}

fn gateway_autolaunch_prefix(context: &GatewayLaunchContext) -> String {
    context
        .port
        .map(|port| format!("gateway-autolaunch-{port}"))
        .unwrap_or_else(|| "gateway-autolaunch".to_string())
}

fn log_stdio_or_null(path: &Path, stream_name: &str) -> Stdio {
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => Stdio::from(file),
        Err(err) => {
            tracing::warn!(
                path = %path.display(),
                stream = stream_name,
                error = %err,
                "gateway autolaunch stdio log could not be opened; discarding stream"
            );
            Stdio::null()
        }
    }
}

#[derive(Serialize)]
struct GatewayLaunchManifest {
    pid: u32,
    spawned_at_unix: u64,
    executable: String,
    args: Vec<String>,
    registry_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    health_url: Option<String>,
    #[serde(flatten)]
    context: GatewayLaunchContext,
    stdout_log: String,
    stderr_log: String,
}

fn write_launch_manifest(
    registry_dir: &Path,
    context: &GatewayLaunchContext,
    artifacts: &GatewayLaunchArtifacts,
) {
    let args = artifacts
        .args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect();
    let manifest = GatewayLaunchManifest {
        pid: artifacts.pid,
        spawned_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        executable: artifacts.executable.display().to_string(),
        args,
        registry_dir: registry_dir.display().to_string(),
        health_url: context.health_url(),
        context: context.clone(),
        stdout_log: artifacts.stdout_log.display().to_string(),
        stderr_log: artifacts.stderr_log.display().to_string(),
    };
    match serde_json::to_vec_pretty(&manifest)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(&artifacts.manifest_path, bytes))
    {
        Ok(()) => {}
        Err(err) => tracing::warn!(
            path = %artifacts.manifest_path.display(),
            error = %err,
            "gateway autolaunch manifest could not be written"
        ),
    }
}

// ── PID file ───────────────────────────────────────────────────────────────

/// Read a PID from a pidfile, returning `None` if the file doesn't exist or
/// can't be parsed.
pub fn read_pid_from_pidfile(pidfile: Option<&Path>) -> Option<u32> {
    let path = pidfile?;
    let raw = std::fs::read_to_string(path).ok()?;
    raw.trim().parse::<u32>().ok()
}

/// Write a PID to a pidfile, creating parent directories as needed.
pub fn write_pidfile(path: &Path, pid: u32) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating pidfile dir {}", parent.display()))?;
    }
    std::fs::write(path, format!("{pid}\n"))
        .with_context(|| format!("writing pidfile {}", path.display()))
}

/// Remove the pidfile if it exists.
pub fn remove_pidfile(pidfile: Option<&Path>) {
    if let Some(path) = pidfile {
        let _ = std::fs::remove_file(path);
    }
}

// ── Process utilities (subprocess-based, no foreign deps) ──────────────────

/// Check whether a process with the given PID is still running.
pub fn is_process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        // Use the Windows API directly via FFI to avoid the `tasklist.exe`
        // shell-out and its overhead (process launch, PATH dependency,
        // locale-dependent output parsing).
        //
        // This uses `extern "system"` declarations rather than adding a
        // `windows-sys` dependency — `windows-sys 0.61` is already in the
        // workspace graph (Cargo.lock), but a direct dep adds compile-time
        // and symbol overhead for two functions.  The raw FFI declarations
        // below are stable and minimal.
        unsafe extern "system" {
            fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> isize;
            fn GetExitCodeProcess(hProcess: isize, lpExitCode: *mut u32) -> i32;
            fn CloseHandle(hObject: isize) -> i32;
            fn GetLastError() -> u32;
        }

        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        const ERROR_INVALID_PARAMETER: u32 = 87;

        // SAFETY: All FFI calls are guarded by null/error checks.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                // Only report "not alive" when the OS confirms the PID
                // doesn't exist.  Other failures (ERROR_ACCESS_DENIED etc.)
                // are treated as alive — we can't prove otherwise, and a
                // false negative here is worse than a false positive.
                return GetLastError() != ERROR_INVALID_PARAMETER;
            }
            let mut exit_code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut exit_code);
            CloseHandle(handle);
            // STILL_ACTIVE (259) means the process is running.
            ok != 0 && exit_code == STILL_ACTIVE
        }
    }
    #[cfg(unix)]
    {
        // A child that has exited but whose status the parent has not
        // collected yet is a zombie: it keeps its process-table slot, so
        // `kill -0` succeeds even though the process holds no descriptors and
        // no port. Treat it as gone — see [`process_is_zombie`].
        #[cfg(target_os = "linux")]
        {
            if process_is_zombie(pid) {
                return false;
            }
        }
        // `kill -0 <pid>` succeeds if the process exists and we can signal it.
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

/// True when `pid` has exited but its exit status has not been collected yet.
///
/// Linux keeps a zombie in the process table until its parent waits on it. It
/// holds no file descriptors and no port, but `kill -0` still succeeds for it —
/// which made [`is_process_alive`] report a terminated gateway holder as
/// running after recovery had already released its port.
///
/// Reading `/proc` is best-effort: when it is unavailable this returns
/// `false`, leaving the `kill -0` probe to decide as before.
#[cfg(target_os = "linux")]
fn process_is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .as_deref()
        .and_then(proc_stat_state)
        == Some('Z')
}

/// The state field of a `/proc/<pid>/stat` snapshot.
///
/// `comm` is parenthesised and may itself contain spaces and parentheses
/// (`4242 ((my app)) S 1 ...`), so the state is the first field after the
/// last `)`.
#[cfg(any(test, target_os = "linux"))]
fn proc_stat_state(stat: &str) -> Option<char> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .next()?
        .chars()
        .next()
}

/// Send a termination signal to the process with the given PID.
pub fn stop_process(pid: u32) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        // Use the Windows API directly to avoid the `taskkill.exe` shell-out.
        unsafe extern "system" {
            fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> isize;
            fn TerminateProcess(hProcess: isize, uExitCode: u32) -> i32;
            fn CloseHandle(hObject: isize) -> i32;
            fn GetLastError() -> u32;
        }

        const PROCESS_TERMINATE: u32 = 0x0001;
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const ERROR_INVALID_PARAMETER: u32 = 87;

        // SAFETY: All FFI calls are guarded by null/error checks.
        unsafe {
            let handle = OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            );
            if handle == 0 {
                let err = GetLastError();
                if err == ERROR_INVALID_PARAMETER {
                    // Process does not exist — idempotent, nothing to stop.
                    return Ok(());
                }
                anyhow::bail!("OpenProcess({pid}) failed: os error 0x{err:X} ({err})");
            }
            let result = TerminateProcess(handle, 1);
            CloseHandle(handle);
            if result == 0 {
                anyhow::bail!("TerminateProcess({pid}) failed");
            }
        }
    }
    #[cfg(unix)]
    {
        // PID 0 refers to the process group on Unix — never valid to stop.
        if pid == 0 {
            return Ok(());
        }
        // Use libc::kill() directly instead of shelling out to /bin/kill.
        // SAFETY: libc::kill is a thin wrapper over the POSIX kill(2) syscall.
        let ret = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        if ret != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ESRCH) {
                // No such process — idempotent, nothing to stop.
                return Ok(());
            }
            anyhow::bail!("kill({pid}, SIGTERM) failed: {err}");
        }
    }
    Ok(())
}

// ── Default registry dir ───────────────────────────────────────────────────

pub use dcc_mcp_paths::legacy_registry_dirs_for;

/// Shared user registry; explicit overrides may still select a temporary directory.
///
/// Delegates to [`dcc_mcp_paths::default_registry_dir`], the single owner of
/// the registry location contract.
pub fn default_registry_dir() -> anyhow::Result<PathBuf> {
    Ok(dcc_mcp_paths::default_registry_dir()?)
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_test_utils::EnvVarGuard;
    use tempfile::TempDir;

    // ── PID file tests ─────────────────────────────────────────────────

    #[test]
    fn test_read_pid_from_pidfile_none() {
        assert!(read_pid_from_pidfile(None).is_none());
    }

    #[test]
    fn test_read_pid_from_pidfile_invalid() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("bad.pid");
        std::fs::write(&path, "not-a-number").unwrap();
        assert!(read_pid_from_pidfile(Some(&path)).is_none());
    }

    #[test]
    fn test_read_pid_from_pidfile_valid() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("test.pid");
        write_pidfile(&path, 12345).unwrap();
        assert_eq!(read_pid_from_pidfile(Some(&path)), Some(12345));
    }

    #[test]
    fn test_read_pid_from_pidfile_with_newline() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("test.pid");
        std::fs::write(&path, "12345\n").unwrap();
        assert_eq!(read_pid_from_pidfile(Some(&path)), Some(12345));
    }

    #[test]
    fn test_write_then_read_pidfile() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("gateway.pid");
        write_pidfile(&path, 99999).unwrap();
        assert_eq!(read_pid_from_pidfile(Some(&path)), Some(99999));
        remove_pidfile(Some(&path));
        assert!(read_pid_from_pidfile(Some(&path)).is_none());
    }

    // ── Process tests ──────────────────────────────────────────────────

    #[test]
    fn test_is_process_alive_current() {
        assert!(is_process_alive(std::process::id()));
    }

    #[test]
    fn test_is_process_alive_invalid() {
        // PIDs are well under 10 million on every OS.
        assert!(!is_process_alive(9_999_999));
    }

    #[test]
    fn test_stop_process_nonexistent_returns_ok() {
        // Stopping a non-existent PID is idempotent — it should succeed
        // silently without error.
        assert!(stop_process(9_999_999).is_ok());
    }

    #[test]
    fn test_stop_process_invalid_pid_returns_ok() {
        // PID 0 is never valid on Windows; should still be idempotent.
        let result = stop_process(0);
        // On Unix, kill(0) targets the process group — but PID 0 from
        // outside the test may fail differently. Accept both Ok and Err
        // here; the contract is that we don't panic and the error is
        // descriptive.
        if let Err(e) = &result {
            let msg = format!("{e:#}");
            assert!(
                msg.contains("0") || msg.contains("kill"),
                "error should mention the PID or the operation: {msg}"
            );
        }
    }

    // ── Launch lock tests ──────────────────────────────────────────────

    #[test]
    fn test_launch_lock_create_and_drop() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("test.lock");
        {
            let lock = acquire_launch_lock(&path).unwrap();
            assert_eq!(lock.path(), path);
            assert!(path.exists());
            // Second acquire must fail with AlreadyExists while held.
            let err = acquire_launch_lock(&path).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
            drop(lock);
        }
        // Persistent lock file remains on disk, and re-acquire succeeds immediately.
        assert!(path.exists());
        let reacquired = acquire_launch_lock(&path).unwrap();
        drop(reacquired);
    }

    #[test]
    fn test_launch_lock_held_cannot_be_stolen_even_with_zero_stale_threshold() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("held.lock");
        let holder = acquire_launch_lock(&path).unwrap();

        // Active OS lock must never be unlinked or stolen regardless of stale_after.
        assert!(!remove_stale_launch_lock(&path, Duration::ZERO).unwrap());
        let err = acquire_launch_lock_with_stale(&path, Duration::ZERO).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(path.exists());

        drop(holder);
        assert!(remove_stale_launch_lock(&path, Duration::from_secs(3600)).unwrap());
        let reacquired = acquire_launch_lock_with_stale(&path, Duration::from_secs(3600)).unwrap();
        drop(reacquired);
    }

    #[test]
    fn test_launch_lock_reclaims_abandoned_persistent_file_immediately() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("abandoned.lock");
        // Simulate a crashed process that left the lock file on disk without a lock.
        std::fs::write(&path, "pid=999999\n").unwrap();

        let lock = acquire_launch_lock_with_stale(&path, Duration::from_secs(3600)).unwrap();
        assert!(path.exists());
        drop(lock);
        assert!(path.exists());
    }

    #[test]
    fn test_launch_lock_concurrent_threads_single_winner() {
        use std::sync::{Arc, Barrier};

        let tmp = TempDir::new().unwrap();
        let path = Arc::new(tmp.path().join("concurrent.lock"));
        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let p = Arc::clone(&path);
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                match acquire_launch_lock(&p) {
                    Ok(lock) => {
                        std::thread::sleep(Duration::from_millis(30));
                        drop(lock);
                        true
                    }
                    Err(err) => {
                        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
                        false
                    }
                }
            }));
        }
        let winners: usize = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|won| *won)
            .count();
        assert_eq!(
            winners, 1,
            "exactly one thread must acquire the launch lock"
        );
        // Immediately acquirable once the winner drops it.
        assert!(acquire_launch_lock(&path).is_ok());
    }

    #[test]
    fn launch_lock_child_process_helper() {
        let Ok(raw_path) = std::env::var("DCC_MCP_TEST_LOCK_CHILD_PATH") else {
            return;
        };
        let path = PathBuf::from(raw_path);
        let lock = acquire_launch_lock(&path).expect("child must acquire launch lock");
        println!("LOCKED");
        use std::io::{BufRead, Write};
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        // Simulate abrupt exit without running Drop when requested.
        std::mem::forget(lock);
        std::process::exit(0);
    }

    #[test]
    fn test_launch_lock_multiprocess_contention_and_crash_recovery() {
        use std::io::{BufRead, BufReader};

        let tmp = TempDir::new().unwrap();
        let lock_path = tmp.path().join("gateway-launch.lock");
        let exe = std::env::current_exe().unwrap();

        let mut child = Command::new(exe)
            .args([
                "--exact",
                "tests::launch_lock_child_process_helper",
                "--nocapture",
            ])
            .env("DCC_MCP_TEST_LOCK_CHILD_PATH", &lock_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn child lock holder");

        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            line.clear();
            let n = stdout.read_line(&mut line).unwrap();
            assert!(n > 0, "child exited before signalling LOCKED");
            if line.trim() == "LOCKED" {
                break;
            }
        }

        // While the child process holds the OS advisory lock:
        // 1. Another process cannot acquire it.
        let err = acquire_launch_lock(&lock_path).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        // 2. Stale-check must NOT unlink an actively held lock file.
        assert!(!remove_stale_launch_lock(&lock_path, Duration::ZERO).unwrap());
        assert!(lock_path.exists());

        // Simulate abrupt child crash (Drop does not run).
        let _ = child.kill();
        let _ = child.wait();

        // Kernel releases the advisory lock immediately on process termination.
        let recovered = acquire_launch_lock_with_stale(&lock_path, Duration::from_secs(3600))
            .expect("parent must immediately reclaim lock after holder process exits/crashes");
        drop(recovered);
        assert!(lock_path.exists());
    }

    // ── Health check tests ─────────────────────────────────────────────

    #[tokio::test]
    async fn test_gateway_health_ok_unreachable() {
        assert!(!gateway_health_ok("127.0.0.1", 19999).await);
    }

    // ── Command args tests ─────────────────────────────────────────────

    #[test]
    fn test_gateway_command_args_minimal() {
        let argv: Vec<String> = gateway_command_args("127.0.0.1", 9765, None, "0.0.0.0", 59765, 30)
            .into_iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        assert!(argv[0] == "gateway");
        assert!(argv.contains(&"--port".to_string()));
        assert!(argv.contains(&"9765".to_string()));
    }

    #[test]
    fn test_gateway_command_args_with_name() {
        let argv: Vec<String> = gateway_command_args(
            "127.0.0.1",
            9765,
            Some("test-gateway"),
            "0.0.0.0",
            59765,
            30,
        )
        .into_iter()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
        assert!(argv.contains(&"--name".to_string()));
        assert!(argv.contains(&"test-gateway".to_string()));
    }

    #[test]
    fn test_gateway_command_args_does_not_include_registry_dir_flag() {
        let argv: Vec<String> = gateway_command_args(
            "127.0.0.1",
            9765,
            Some("gateway-for-test"),
            "0.0.0.0",
            59765,
            30,
        )
        .into_iter()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
        assert!(
            !argv.iter().any(|arg| arg == "--registry-dir"),
            "auto-launched gateway should inherit DCC_MCP_REGISTRY_DIR instead of exposing --registry-dir"
        );
    }

    #[test]
    fn gateway_ready_timeout_message_includes_debug_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("gateway-launch.lock");
        std::fs::write(&lock_path, "busy").unwrap();
        let launch = GatewayLaunchArtifacts {
            pid: 4242,
            executable: PathBuf::from("dcc-mcp-server"),
            args: gateway_command_args(
                "127.0.0.1",
                9765,
                Some("gateway-for-test"),
                "0.0.0.0",
                59765,
                30,
            ),
            stdout_log: dir.path().join("gateway-autolaunch-9765-stdout.log"),
            stderr_log: dir.path().join("gateway-autolaunch-9765-stderr.log"),
            manifest_path: dir.path().join("gateway-autolaunch-9765.json"),
        };

        let msg = gateway_ready_timeout_message(
            "127.0.0.1",
            9765,
            Duration::from_secs(15),
            GatewayReadyDiagnostics {
                registry_dir: Some(dir.path()),
                launch_lock: Some(&lock_path),
                launch: Some(&launch),
                started: Some(Instant::now()),
                gateway_idle_timeout_secs: Some(30),
                remote_host: Some("0.0.0.0"),
                remote_port: Some(59765),
            },
        );

        assert!(msg.contains("http://127.0.0.1:9765/health"));
        assert!(msg.contains("registry_dir="));
        assert!(msg.contains("launch_lock="));
        assert!(msg.contains("launch_lock_exists=true"));
        assert!(msg.contains("gateway_idle_timeout_secs=30"));
        assert!(msg.contains("remote=0.0.0.0:59765"));
        assert!(msg.contains("spawned_pid=4242"));
        assert!(msg.contains("stdout_log="));
        assert!(msg.contains("stderr_log="));
        assert!(msg.contains("manifest="));
    }

    #[test]
    fn spawn_detached_gateway_with_context_writes_debug_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let args = vec![OsString::from("--help")];
        let mut context = GatewayLaunchContext::gateway("127.0.0.1", 19765, "0.0.0.0", 59765, 30);
        context.adapter_dcc = Some("maya".to_string());
        context.adapter_version = Some("0.1.0-test".to_string());
        context.crate_version = Some("0.18.19-test".to_string());

        let artifacts =
            spawn_detached_gateway_with_context(&exe, &args, dir.path(), context).unwrap();

        assert_eq!(artifacts.executable, exe);
        assert_eq!(artifacts.args, args);
        assert!(artifacts.pid > 0);
        assert!(artifacts.stdout_log.exists());
        assert!(artifacts.stderr_log.exists());
        assert!(artifacts.manifest_path.exists());
        assert_eq!(
            artifacts
                .stdout_log
                .file_name()
                .and_then(|name| name.to_str()),
            Some("gateway-autolaunch-19765-stdout.log")
        );
        assert_eq!(
            artifacts
                .stderr_log
                .file_name()
                .and_then(|name| name.to_str()),
            Some("gateway-autolaunch-19765-stderr.log")
        );
        assert_eq!(
            artifacts
                .manifest_path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("gateway-autolaunch-19765.json")
        );

        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&artifacts.manifest_path).unwrap()).unwrap();
        assert_eq!(manifest["pid"].as_u64(), Some(artifacts.pid as u64));
        assert_eq!(
            manifest["executable"].as_str(),
            Some(artifacts.executable.display().to_string().as_str())
        );
        assert_eq!(manifest["args"].as_array().map(Vec::len), Some(1));
        assert_eq!(manifest["args"][0].as_str(), Some("--help"));
        assert_eq!(
            manifest["registry_dir"].as_str(),
            Some(dir.path().display().to_string().as_str())
        );
        assert_eq!(
            manifest["health_url"].as_str(),
            Some("http://127.0.0.1:19765/health")
        );
        assert_eq!(manifest["host"].as_str(), Some("127.0.0.1"));
        assert_eq!(manifest["port"].as_u64(), Some(19765));
        assert_eq!(manifest["remote_host"].as_str(), Some("0.0.0.0"));
        assert_eq!(manifest["remote_port"].as_u64(), Some(59765));
        assert_eq!(manifest["gateway_idle_timeout_secs"].as_u64(), Some(30));
        assert_eq!(manifest["adapter_dcc"].as_str(), Some("maya"));
        assert_eq!(manifest["adapter_version"].as_str(), Some("0.1.0-test"));
        assert_eq!(manifest["crate_version"].as_str(), Some("0.18.19-test"));
        assert_eq!(
            manifest["stdout_log"].as_str(),
            Some(artifacts.stdout_log.display().to_string().as_str())
        );
        assert_eq!(
            manifest["stderr_log"].as_str(),
            Some(artifacts.stderr_log.display().to_string().as_str())
        );
        assert!(
            manifest["spawned_at_unix"]
                .as_u64()
                .is_some_and(|value| value > 0)
        );
    }

    // ── Default registry dir tests ─────────────────────────────────────

    #[test]
    fn test_default_registry_dir_matches_gateway_runner_and_sidecar_fallback() {
        let home = TempDir::new().unwrap();
        let temp = TempDir::new().unwrap();
        let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
            ("DCC_MCP_REGISTRY_DIR", None),
            (
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                home.path().to_str(),
            ),
            ("TEMP", temp.path().to_str()),
            ("TMP", temp.path().to_str()),
            ("TMPDIR", temp.path().to_str()),
        ]);

        let dir = default_registry_dir().unwrap();

        assert_eq!(
            dir,
            home.path().join(".dcc-mcp").join("registry-live"),
            "CLI gateway ensure, sidecar startup, and GatewayRunner must share the same default FileRegistry"
        );
    }

    #[test]
    fn test_default_registry_dir_honours_env_var_override() {
        let custom = std::env::temp_dir().join("dcc-mcp-cli-registry-test");
        let _guard = EnvVarGuard::set("DCC_MCP_REGISTRY_DIR", custom.to_str());

        let dir = default_registry_dir().unwrap();

        assert_eq!(dir, custom);
    }

    #[test]
    fn test_default_registry_dir_rejects_relative_user_home() {
        let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
            ("DCC_MCP_REGISTRY_DIR", None),
            (
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                Some("relative-home"),
            ),
        ]);
        let error = default_registry_dir().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("set DCC_MCP_REGISTRY_DIR explicitly")
        );
    }

    #[test]
    fn test_default_registry_dir_treats_empty_override_as_unset() {
        let home = TempDir::new().unwrap();
        let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
            ("DCC_MCP_REGISTRY_DIR", Some("")),
            (
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                home.path().to_str(),
            ),
        ]);

        assert_eq!(
            default_registry_dir().unwrap(),
            home.path().join(".dcc-mcp").join("registry-live")
        );
    }

    #[test]
    fn test_shared_registry_readers_also_scan_the_legacy_temp_registry() {
        let home = TempDir::new().unwrap();
        let temp = TempDir::new().unwrap();
        let studio = TempDir::new().unwrap();
        let _guard = dcc_mcp_test_utils::EnvVarsGuard::set(&[
            ("DCC_MCP_REGISTRY_DIR", None),
            (
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                home.path().to_str(),
            ),
            ("TEMP", temp.path().to_str()),
            ("TMP", temp.path().to_str()),
            ("TMPDIR", temp.path().to_str()),
        ]);

        let shared = default_registry_dir().unwrap();
        assert_eq!(
            legacy_registry_dirs_for(&shared),
            vec![std::env::temp_dir().join("dcc-mcp-registry")],
            "hosts on Core < 0.20.54 register under the temp directory"
        );
        assert!(
            legacy_registry_dirs_for(studio.path()).is_empty(),
            "a custom registry is an exact pin"
        );
    }

    // ── Persistent advisory lock recovery tests ────────────────────────

    #[test]
    fn stale_gateway_launch_lock_is_reclaimed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway-launch.lock");
        std::fs::write(&path, "stale").unwrap();

        let lock = acquire_launch_lock_with_stale(&path, Duration::ZERO)
            .expect("abandoned launch lock file should be reclaimed");

        assert!(path.exists());
        drop(lock);
        assert!(path.exists());
    }

    #[test]
    fn fresh_gateway_launch_lock_stays_single_flight() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway-launch.lock");
        let holder = acquire_launch_lock(&path).unwrap();

        let err = match acquire_launch_lock_with_stale(&path, Duration::from_secs(3600)) {
            Ok(_) => panic!("held launch lock should remain busy"),
            Err(err) => err,
        };

        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(path.exists());
        drop(holder);
    }

    #[test]
    fn proc_stat_state_reads_the_field_after_the_command_name() {
        // `comm` is parenthesised and can contain spaces and parentheses, so
        // only the last `)` delimits it.
        assert_eq!(proc_stat_state("4242 (dcc-mcp-server) S 1 4242"), Some('S'));
        assert_eq!(proc_stat_state("4242 ((my app)) Z 1 4242"), Some('Z'));
        assert_eq!(proc_stat_state("4242 (unterminated"), None);
    }

    /// A exited-but-uncollected child is a zombie and must not be reported as
    /// alive: it holds no port and cannot serve anything, so treating it as
    /// running would make the port-recovery path wait forever.
    #[cfg(target_os = "linux")]
    #[test]
    fn zombie_child_is_not_alive() {
        let Ok(mut child) = Command::new("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            eprintln!("skipping: could not spawn `true`");
            return;
        };
        let pid = child.id();

        // Wait for the child to exit without collecting it, which is what
        // leaves it a zombie owned by this process.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .as_deref()
                .and_then(proc_stat_state);
            if state == Some('Z') {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(
            !is_process_alive(pid),
            "a zombie holds no port and must not be reported as alive"
        );
        // Collect it so the test leaves nothing behind.
        let _ = child.wait();
    }
}
