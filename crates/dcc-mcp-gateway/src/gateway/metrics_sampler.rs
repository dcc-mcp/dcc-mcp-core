//! Cached non-blocking process and host metrics sampler.
//!
//! Avoids creating a fresh `sysinfo::System::new_all()` and sleeping for
//! `MINIMUM_CPU_UPDATE_INTERVAL` (~200ms) on every HTTP poll. Instead, a single
//! `sysinfo::System` instance is reused across polls and sampled with a short
//! 2-second TTL.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug, Clone, Default)]
pub(crate) struct ProcessMetrics {
    pub cpu_percent: Option<f32>,
    pub memory_bytes: Option<u64>,
    pub virtual_memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MachineMetrics {
    pub cpu_percent: f32,
    pub total_memory_bytes: u64,
    pub used_memory_bytes: u64,
    pub available_memory_bytes: u64,
    pub total_swap_bytes: u64,
    pub used_swap_bytes: u64,
}

const METRICS_TTL: Duration = Duration::from_secs(2);

struct SamplerState {
    system: System,
    last_sampled: Option<Instant>,
    sampled_pids: HashSet<u32>,
    cached_processes: HashMap<u32, ProcessMetrics>,
    cached_machine: MachineMetrics,
}

impl SamplerState {
    fn new() -> Self {
        Self {
            system: System::new(),
            last_sampled: None,
            sampled_pids: HashSet::new(),
            cached_processes: HashMap::new(),
            cached_machine: MachineMetrics::default(),
        }
    }
}

fn sampler() -> &'static Mutex<SamplerState> {
    static SAMPLER: OnceLock<Mutex<SamplerState>> = OnceLock::new();
    SAMPLER.get_or_init(|| Mutex::new(SamplerState::new()))
}

/// Sample process and host metrics, returning cached values if all requested
/// PIDs were sampled within [`METRICS_TTL`].
pub(crate) fn sample(pids: &[u32]) -> (HashMap<u32, ProcessMetrics>, MachineMetrics) {
    let mut state = match sampler().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };

    let fresh = state
        .last_sampled
        .is_some_and(|at| at.elapsed() < METRICS_TTL);
    let all_pids_cached = pids.iter().all(|pid| state.sampled_pids.contains(pid));
    if fresh && all_pids_cached {
        let filtered = pids
            .iter()
            .filter_map(|pid| state.cached_processes.get(pid).map(|m| (*pid, m.clone())))
            .collect();
        return (filtered, state.cached_machine.clone());
    }

    let mut target_pids: HashSet<u32> = if fresh {
        state.sampled_pids.clone()
    } else {
        HashSet::new()
    };
    target_pids.extend(pids.iter().copied());
    // Always keep gateway self PID warm so /health and /reliability hit the cache.
    target_pids.insert(std::process::id());

    let sysinfo_pids: Vec<Pid> = target_pids.iter().copied().map(Pid::from_u32).collect();
    if !fresh {
        state.system.refresh_cpu_usage();
        state.system.refresh_memory();
    }
    state
        .system
        .refresh_processes(ProcessesToUpdate::Some(&sysinfo_pids), true);

    let mut processes = HashMap::with_capacity(target_pids.len());
    for pid in &target_pids {
        if let Some(process) = state.system.process(Pid::from_u32(*pid)) {
            processes.insert(
                *pid,
                ProcessMetrics {
                    cpu_percent: Some(process.cpu_usage()),
                    memory_bytes: Some(process.memory()),
                    virtual_memory_bytes: Some(process.virtual_memory()),
                },
            );
        }
    }

    if !fresh {
        state.cached_machine = MachineMetrics {
            cpu_percent: state.system.global_cpu_usage(),
            total_memory_bytes: state.system.total_memory(),
            used_memory_bytes: state.system.used_memory(),
            available_memory_bytes: state.system.available_memory(),
            total_swap_bytes: state.system.total_swap(),
            used_swap_bytes: state.system.used_swap(),
        };
        state.last_sampled = Some(Instant::now());
    }
    state.sampled_pids = target_pids;
    state.cached_processes = processes;

    let filtered = pids
        .iter()
        .filter_map(|pid| state.cached_processes.get(pid).map(|m| (*pid, m.clone())))
        .collect();
    (filtered, state.cached_machine.clone())
}

/// Return the gateway process RSS in bytes using the cached sampler.
#[cfg(any(feature = "admin", test))]
pub(crate) fn self_rss_bytes() -> Option<u64> {
    let self_pid = std::process::id();
    let (processes, _) = sample(&[self_pid]);
    processes.get(&self_pid).and_then(|m| m.memory_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_returns_current_process_memory_without_sleeping() {
        let started = Instant::now();
        let (processes, machine) = sample(&[std::process::id()]);
        assert!(started.elapsed() < Duration::from_secs(2));
        let current = processes.get(&std::process::id()).unwrap();
        assert!(current.memory_bytes.unwrap_or_default() > 0);
        assert!(machine.total_memory_bytes >= machine.available_memory_bytes);
        assert!(self_rss_bytes().unwrap_or_default() > 0);
    }
}
