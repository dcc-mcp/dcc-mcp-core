//! Process-lifetime helpers shared by file-based discovery reads.

use std::collections::HashSet;

#[cfg(not(windows))]
use sysinfo::{Pid, ProcessesToUpdate, System};

use super::types::ServiceEntry;

const ROLE_METADATA_KEY: &str = "dcc_mcp_role";
const ROLE_PER_DCC_SIDECAR: &str = "per-dcc-sidecar";
const SIDECAR_PID_METADATA_KEY: &str = "sidecar_pid";

/// Query the OS directly for the liveness of one PID.
///
/// On Windows this uses `OpenProcess`/`GetExitCodeProcess` instead of a
/// `sysinfo` process snapshot. `sysinfo` decides liveness by enumerating all
/// processes with `CreateToolhelp32Snapshot`; a failed or incomplete snapshot
/// makes a *live* PID look absent, which was observed to prune a running DCC
/// sidecar at gateway startup (a live `host_pid` was reported dead). A direct
/// per-PID query has no such enumeration dependency.
#[cfg(windows)]
fn os_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid == 0 || pid == u32::MAX {
        return false;
    }
    const STILL_ACTIVE: u32 = 259;

    // SAFETY: the handle is checked before use and closed on every path.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            // Only ERROR_INVALID_PARAMETER proves the PID does not exist. Any
            // other failure (notably ERROR_ACCESS_DENIED) means the process
            // exists, so stay conservative and treat it as alive.
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE
    }
}

/// On non-Windows platforms `sysinfo` resolves a specific PID straight from
/// the OS process table, so an absent result reliably means the PID is gone.
#[cfg(not(windows))]
fn os_pid_alive(pid: u32) -> bool {
    let process_id = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[process_id]), true);
    system.process(process_id).is_some()
}

/// Return `true` when `pid` refers to a currently running OS process.
pub(super) fn is_pid_alive(pid: u32) -> bool {
    os_pid_alive(pid)
}

/// Return the subset of `pids` that are no longer running.
///
/// Each PID is queried directly rather than inferred from a single process
/// snapshot, so a live sidecar's owner or bound host is never mistaken for a
/// ghost because an enumeration happened to miss it.
pub(super) fn dead_pids(pids: &[u32]) -> HashSet<u32> {
    if pids.is_empty() {
        return HashSet::new();
    }
    let mut unique: Vec<u32> = pids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    unique
        .into_iter()
        .filter(|pid| !os_pid_alive(*pid))
        .collect()
}

/// Recover the bound DCC PID from pre-`host_pid` sidecar rows.
///
/// Those rows stored the watched DCC in `pid`, while the actual registry owner
/// appeared in `metadata.sidecar_pid` and held the sentinel lock. Restrict the
/// inference to the explicit sidecar role and unequal, valid PIDs so ordinary
/// legacy services keep their sentinel-first owner semantics.
pub(super) fn legacy_sidecar_host_pid(entry: &ServiceEntry) -> Option<u32> {
    if entry.host_pid.is_some()
        || entry.metadata.get(ROLE_METADATA_KEY).map(String::as_str) != Some(ROLE_PER_DCC_SIDECAR)
    {
        return None;
    }
    let watched_pid = entry.pid?;
    let sidecar_pid = entry
        .metadata
        .get(SIDECAR_PID_METADATA_KEY)?
        .parse::<u32>()
        .ok()?;
    (watched_pid != sidecar_pid).then_some(watched_pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liveness_detects_current_and_impossible_pids() {
        let me = std::process::id();
        assert!(is_pid_alive(me), "the current process must be alive");
        assert!(!is_pid_alive(0), "PID 0 must be reported dead");
        assert!(
            !is_pid_alive(u32::MAX),
            "PID u32::MAX must be reported dead"
        );

        let dead = dead_pids(&[me, 0, u32::MAX]);
        assert!(!dead.contains(&me), "a live PID must not be reported dead");
        assert!(dead.contains(&0));
        assert!(dead.contains(&u32::MAX));
    }

    #[cfg(windows)]
    #[test]
    fn liveness_detects_exited_child() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .expect("spawn cmd");
        let pid = child.id();
        let status = child.wait().expect("wait for child");
        assert!(status.success());
        assert!(
            !is_pid_alive(pid),
            "an exited child PID {pid} must be reported dead"
        );
    }
}
