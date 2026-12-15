//! Process-lifetime helpers shared by file-based discovery reads.

use std::collections::HashSet;

#[cfg(not(windows))]
use sysinfo::{Pid, ProcessesToUpdate, System};

use super::types::ServiceEntry;

const ROLE_METADATA_KEY: &str = "dcc_mcp_role";
const ROLE_PER_DCC_SIDECAR: &str = "per-dcc-sidecar";
const SIDECAR_PID_METADATA_KEY: &str = "sidecar_pid";

/// For registry retention, only a successfully signaled process is dead.
#[cfg(windows)]
fn retain_after_wait(result: u32) -> bool {
    result != windows_sys::Win32::Foundation::WAIT_OBJECT_0
}

/// Query a process handle directly to avoid incomplete process snapshots.
#[cfg(windows)]
fn os_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    if pid == 0 || pid == u32::MAX {
        return false;
    }

    // SAFETY: OpenProcess returns an owned handle on success; close it once.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            // Uncertain observations (including access denied) must not prune.
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let result = WaitForSingleObject(handle, 0);
        CloseHandle(handle);
        // WAIT_FAILED is uncertain, not proof of exit.
        retain_after_wait(result)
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

/// Return `true` when `pid` is alive or its Windows status cannot be confirmed.
pub(super) fn is_pid_alive(pid: u32) -> bool {
    os_pid_alive(pid)
}

/// Return the subset of `pids` that are no longer running.
///
/// Each PID is queried directly rather than inferred from a single process
/// snapshot, so a live sidecar's owner or bound host is never mistaken for a
/// ghost because an enumeration happened to miss it.
#[cfg(windows)]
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

/// Return the subset of `pids` that are no longer running, using a single
/// batched `sysinfo` refresh across all unique PIDs.
#[cfg(not(windows))]
pub(super) fn dead_pids(pids: &[u32]) -> HashSet<u32> {
    if pids.is_empty() {
        return HashSet::new();
    }
    let mut unique: Vec<u32> = pids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let query: Vec<Pid> = unique.iter().copied().map(Pid::from_u32).collect();
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&query), true);
    unique
        .into_iter()
        .filter(|pid| system.process(Pid::from_u32(*pid)).is_none())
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
    fn liveness_retains_process_when_wait_cannot_confirm_exit() {
        use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
        assert!(retain_after_wait(WAIT_FAILED));
        assert!(retain_after_wait(WAIT_TIMEOUT));
        assert!(!retain_after_wait(WAIT_OBJECT_0));
    }
}
