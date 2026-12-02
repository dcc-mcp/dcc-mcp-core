//! Unified Single-Source-of-Truth (SSOT) node lifecycle state machine & transition log.
//!
//! Reconciles discovery registries, cached readiness diagnostics, resilience circuit
//! state, and capability counts into deterministic [`NodeRecord`] snapshots with a
//! monotonic `revision` and bounded transition ring buffer for UI / SDK consumers.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use dcc_mcp_gateway_core::capability_naming::instance_short;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};

use super::backend_client::rest_base_from_mcp_url;
use super::capability::CapabilityIndex;
use super::http_registration::{entry_mcp_url, entry_registry_source, entry_uses_sidecar_dispatch};
use super::instance_diagnostics::{HostExecutionStatus, InstanceDiagnosticsStore};
use super::resilience::GatewayResilienceState;

const MAX_TRANSITIONS: usize = 256;
const MAX_OFFLINE_TOMBSTONES: usize = 128;

/// Explicit node lifecycle states enforced by [`NodeStateStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeLifecycleState {
    Booting,
    Ready,
    Busy,
    Degraded,
    Stale,
    Unreachable,
    ShuttingDown,
    Offline,
}

impl NodeLifecycleState {
    /// Stable snake_case label for JSON payloads and metrics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Booting => "booting",
            Self::Ready => "ready",
            Self::Busy => "busy",
            Self::Degraded => "degraded",
            Self::Stale => "stale",
            Self::Unreachable => "unreachable",
            Self::ShuttingDown => "shutting_down",
            Self::Offline => "offline",
        }
    }

    #[must_use]
    pub const fn is_online(self) -> bool {
        !matches!(self, Self::Offline | Self::ShuttingDown | Self::Unreachable)
    }
}

/// Authoritative snapshot of one DCC worker node tracked by the gateway.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeRecord {
    pub instance_id: Uuid,
    pub instance_short: String,
    pub dcc_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dcc_version: Option<String>,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_url: Option<String>,
    pub source: String,
    pub lifecycle: NodeLifecycleState,
    pub revision: u64,
    pub entered_state_at_ms: u64,
    pub last_seen_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_transition_reason: Option<String>,
    pub circuit_open: bool,
    pub capability_tools: usize,
    pub capability_skills: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readiness_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Emitted whenever a node transitions between [`NodeLifecycleState`] values.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeTransitionEvent {
    pub seq: u64,
    pub revision: u64,
    pub timestamp_ms: u64,
    pub instance_id: Uuid,
    pub dcc_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<NodeLifecycleState>,
    pub to: NodeLifecycleState,
    pub reason: String,
    pub source: String,
}

/// Aggregate node counts grouped by lifecycle state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NodeStateSummary {
    pub total: usize,
    pub online: usize,
    pub booting: usize,
    pub ready: usize,
    pub busy: usize,
    pub degraded: usize,
    pub stale: usize,
    pub unreachable: usize,
    pub shutting_down: usize,
    pub offline: usize,
}

/// Full point-in-time node inventory snapshot with monotonic revision.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeStateSnapshot {
    pub revision: u64,
    pub updated_at_ms: u64,
    pub transitions_seq: u64,
    pub summary: NodeStateSummary,
    pub nodes: Vec<NodeRecord>,
}

#[derive(Debug, Default)]
struct NodeStateInner {
    revision: u64,
    transitions_seq: u64,
    updated_at_ms: u64,
    nodes: BTreeMap<Uuid, NodeRecord>,
    transitions: VecDeque<NodeTransitionEvent>,
}

/// Thread-safe SSOT node state tracker shared across gateway watchers and HTTP handlers.
#[derive(Debug, Default)]
pub struct NodeStateStore {
    inner: RwLock<NodeStateInner>,
}

impl NodeStateStore {
    /// Create an empty node state store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconcile the current registry slice with diagnostics, circuit breakers, and capabilities.
    ///
    /// Returns any new [`NodeTransitionEvent`] items emitted during this pass.
    pub fn reconcile(
        &self,
        entries: &[ServiceEntry],
        stale_timeout: Duration,
        diagnostics: &InstanceDiagnosticsStore,
        resilience: &GatewayResilienceState,
        capability_index: &CapabilityIndex,
    ) -> Vec<NodeTransitionEvent> {
        let now_sys = SystemTime::now();
        let now_ms = unix_now_ms(now_sys);

        // Build per-instance capability counts once per reconcile pass (O(total capabilities)).
        let snapshot = capability_index.snapshot();
        let mut tool_counts: HashMap<Uuid, usize> = HashMap::new();
        let mut skill_sets: HashMap<Uuid, HashSet<String>> = HashMap::new();
        for rec in snapshot.records.iter() {
            *tool_counts.entry(rec.instance_id).or_insert(0) += 1;
            if let Some(skill) = rec.skill_name.as_deref()
                && !skill.is_empty()
            {
                skill_sets
                    .entry(rec.instance_id)
                    .or_default()
                    .insert(skill.to_string());
            }
        }

        let mut seen_ids = HashSet::with_capacity(entries.len());
        let mut emitted = Vec::new();
        let mut guard = self.inner.write();
        let mut any_change = false;

        for entry in entries {
            seen_ids.insert(entry.instance_id);
            let mcp_url = Some(entry_mcp_url(entry)).filter(|u| !u.is_empty());
            let circuit_open = mcp_url
                .as_deref()
                .map(rest_base_from_mcp_url)
                .is_some_and(|base| resilience.circuits().is_open(&base));
            let diag = diagnostics.get(&entry.instance_id);
            let uses_sidecar = entry_uses_sidecar_dispatch(entry);
            let readiness_status =
                match HostExecutionStatus::from_diagnostics(diag.as_ref(), uses_sidecar) {
                    HostExecutionStatus::Unknown => None,
                    other => Some(other.label().to_string()),
                };
            let last_error = diag
                .as_ref()
                .and_then(|d| d.last_error.as_ref())
                .map(|err| format!("{}: {}", err.kind, err.message));
            let (next_lifecycle, reason) =
                compute_lifecycle(entry, now_sys, stale_timeout, circuit_open, diag.as_ref());

            let cap_tools = tool_counts.get(&entry.instance_id).copied().unwrap_or(0);
            let cap_skills = skill_sets.get(&entry.instance_id).map_or(0, HashSet::len);
            let source = entry_registry_source(entry).to_string();
            let last_seen = unix_ms_from(entry.last_heartbeat)
                .max(now_ms.min(unix_ms_from(entry.last_heartbeat)));

            let previous = guard.nodes.get(&entry.instance_id).cloned();
            let prev_lifecycle = previous.as_ref().map(|p| p.lifecycle);
            let node_changed = match &previous {
                None => true,
                Some(prev) => {
                    prev.lifecycle != next_lifecycle
                        || prev.circuit_open != circuit_open
                        || prev.readiness_status != readiness_status
                        || prev.capability_tools != cap_tools
                        || prev.capability_skills != cap_skills
                        || prev.last_error != last_error
                        || prev.source != source
                        || prev.port != entry.port
                }
            };

            if node_changed {
                any_change = true;
                guard.revision += 1;
            }
            let node_rev = if node_changed {
                guard.revision
            } else {
                previous.as_ref().map_or(guard.revision, |p| p.revision)
            };

            let transitioned = prev_lifecycle != Some(next_lifecycle);
            let entered_state_at_ms = if transitioned {
                now_ms
            } else {
                previous.as_ref().map_or(now_ms, |p| p.entered_state_at_ms)
            };
            let transition_reason = if transitioned {
                Some(reason.to_string())
            } else {
                previous
                    .as_ref()
                    .and_then(|p| p.last_transition_reason.clone())
            };

            guard.nodes.insert(
                entry.instance_id,
                NodeRecord {
                    instance_id: entry.instance_id,
                    instance_short: instance_short(&entry.instance_id),
                    dcc_type: entry.dcc_type.clone(),
                    dcc_version: entry.version.clone(),
                    host: entry.host.clone(),
                    port: entry.port,
                    pid: entry.pid.or(entry.host_pid),
                    mcp_url,
                    source: source.clone(),
                    lifecycle: next_lifecycle,
                    revision: node_rev,
                    entered_state_at_ms,
                    last_seen_at_ms: last_seen,
                    last_transition_reason: transition_reason,
                    circuit_open,
                    capability_tools: cap_tools,
                    capability_skills: cap_skills,
                    readiness_status,
                    last_error,
                },
            );

            if transitioned {
                guard.transitions_seq += 1;
                let ev = NodeTransitionEvent {
                    seq: guard.transitions_seq,
                    revision: guard.revision,
                    timestamp_ms: now_ms,
                    instance_id: entry.instance_id,
                    dcc_type: entry.dcc_type.clone(),
                    from: prev_lifecycle,
                    to: next_lifecycle,
                    reason: reason.to_string(),
                    source,
                };
                push_transition(&mut guard.transitions, ev.clone());
                emitted.push(ev);
            }
        }

        // Transition disappeared non-offline nodes to Offline tombstones.
        let disappeared_ids: Vec<Uuid> = guard
            .nodes
            .iter()
            .filter(|(id, node)| {
                !seen_ids.contains(id) && node.lifecycle != NodeLifecycleState::Offline
            })
            .map(|(id, _)| *id)
            .collect();

        for id in disappeared_ids {
            any_change = true;
            guard.revision += 1;
            guard.transitions_seq += 1;
            let rev = guard.revision;
            let seq = guard.transitions_seq;

            if let Some(node) = guard.nodes.get_mut(&id) {
                let prev = node.lifecycle;
                node.lifecycle = NodeLifecycleState::Offline;
                node.revision = rev;
                node.entered_state_at_ms = now_ms;
                node.last_transition_reason = Some("disappeared_from_registry".to_string());
                let ev = NodeTransitionEvent {
                    seq,
                    revision: rev,
                    timestamp_ms: now_ms,
                    instance_id: id,
                    dcc_type: node.dcc_type.clone(),
                    from: Some(prev),
                    to: NodeLifecycleState::Offline,
                    reason: "disappeared_from_registry".to_string(),
                    source: node.source.clone(),
                };
                push_transition(&mut guard.transitions, ev.clone());
                emitted.push(ev);
            }
        }

        // Prune oldest Offline tombstones past capacity.
        let offline_count = guard
            .nodes
            .values()
            .filter(|n| n.lifecycle == NodeLifecycleState::Offline)
            .count();
        if offline_count > MAX_OFFLINE_TOMBSTONES {
            let excess = offline_count - MAX_OFFLINE_TOMBSTONES;
            let mut offline_rows: Vec<(u64, Uuid)> = guard
                .nodes
                .iter()
                .filter(|(_, n)| n.lifecycle == NodeLifecycleState::Offline)
                .map(|(id, n)| (n.entered_state_at_ms, *id))
                .collect();
            offline_rows.sort_unstable();
            for (_, id) in offline_rows.into_iter().take(excess) {
                guard.nodes.remove(&id);
            }
        }

        if any_change || guard.updated_at_ms == 0 {
            guard.updated_at_ms = now_ms;
        }
        emitted
    }

    /// Return an owned point-in-time snapshot of all tracked nodes.
    #[must_use]
    pub fn snapshot(&self) -> NodeStateSnapshot {
        let guard = self.inner.read();
        let nodes: Vec<NodeRecord> = guard.nodes.values().cloned().collect();
        let mut summary = NodeStateSummary {
            total: nodes.len(),
            ..NodeStateSummary::default()
        };
        for node in &nodes {
            if node.lifecycle.is_online() {
                summary.online += 1;
            }
            match node.lifecycle {
                NodeLifecycleState::Booting => summary.booting += 1,
                NodeLifecycleState::Ready => summary.ready += 1,
                NodeLifecycleState::Busy => summary.busy += 1,
                NodeLifecycleState::Degraded => summary.degraded += 1,
                NodeLifecycleState::Stale => summary.stale += 1,
                NodeLifecycleState::Unreachable => summary.unreachable += 1,
                NodeLifecycleState::ShuttingDown => summary.shutting_down += 1,
                NodeLifecycleState::Offline => summary.offline += 1,
            }
        }
        NodeStateSnapshot {
            revision: guard.revision,
            updated_at_ms: guard.updated_at_ms,
            transitions_seq: guard.transitions_seq,
            summary,
            nodes,
        }
    }

    /// Look up one tracked node record by instance UUID.
    #[must_use]
    pub fn get(&self, id: &Uuid) -> Option<NodeRecord> {
        self.inner.read().nodes.get(id).cloned()
    }

    /// Return the current monotonic state revision.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.inner.read().revision
    }

    /// Return recent transition events strictly after `since_seq` (if provided), capped at `limit`.
    #[must_use]
    pub fn recent_transitions(
        &self,
        since_seq: Option<u64>,
        limit: usize,
    ) -> Vec<NodeTransitionEvent> {
        let guard = self.inner.read();
        let cap = limit.clamp(1, MAX_TRANSITIONS);
        let filtered: Vec<NodeTransitionEvent> = guard
            .transitions
            .iter()
            .filter(|ev| since_seq.is_none_or(|seq| ev.seq > seq))
            .cloned()
            .collect();
        if filtered.len() > cap {
            filtered[filtered.len() - cap..].to_vec()
        } else {
            filtered
        }
    }
}

fn push_transition(queue: &mut VecDeque<NodeTransitionEvent>, ev: NodeTransitionEvent) {
    if queue.len() >= MAX_TRANSITIONS {
        queue.pop_front();
    }
    queue.push_back(ev);
}

fn compute_lifecycle(
    entry: &ServiceEntry,
    now_sys: SystemTime,
    stale_timeout: Duration,
    circuit_open: bool,
    diag: Option<&super::instance_diagnostics::InstanceDiagnostics>,
) -> (NodeLifecycleState, &'static str) {
    if entry.status == ServiceStatus::ShuttingDown {
        return (NodeLifecycleState::ShuttingDown, "registry_shutting_down");
    }
    if entry.status == ServiceStatus::Unreachable {
        return (NodeLifecycleState::Unreachable, "registry_unreachable");
    }
    if entry.status == ServiceStatus::Booting || entry.port == 0 {
        return (NodeLifecycleState::Booting, "registry_booting");
    }
    if entry.status == ServiceStatus::Stale || entry.is_stale(stale_timeout) {
        return (NodeLifecycleState::Stale, "heartbeat_stale");
    }
    if circuit_open {
        return (NodeLifecycleState::Degraded, "circuit_breaker_open");
    }
    if let Some(d) = diag {
        if d.probe_failure.is_some() {
            return (NodeLifecycleState::Degraded, "readiness_probe_failed");
        }
        if let Some(ref report) = d.readiness
            && !report.is_ready()
        {
            return (NodeLifecycleState::Degraded, "readiness_not_ready");
        }
    }
    if entry.status == ServiceStatus::Busy || entry.active_lease_owner(now_sys).is_some() {
        return (NodeLifecycleState::Busy, "lease_or_busy");
    }
    (NodeLifecycleState::Ready, "healthy")
}

fn unix_now_ms(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn unix_ms_from(ts: SystemTime) -> u64 {
    ts.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::backend_client::probe::ProbeFailure;

    fn sample_entry(dcc_type: &str, host: &str, port: u16) -> ServiceEntry {
        ServiceEntry::new(dcc_type, host, port)
    }

    #[test]
    fn node_state_tracks_multi_dcc_lifecycle_transitions_and_since_seq() {
        let store = NodeStateStore::new();
        let diag = InstanceDiagnosticsStore::new();
        let resilience = GatewayResilienceState::new(1, 2, Duration::from_secs(30));
        let cap_idx = CapabilityIndex::new();
        let stale_timeout = Duration::from_secs(30);

        let mut maya = sample_entry("maya", "127.0.0.1", 0);
        maya.status = ServiceStatus::Booting;
        let blender = sample_entry("blender", "127.0.0.1", 19001);
        let houdini = sample_entry("houdini", "127.0.0.1", 19002);

        // Initial reconcile: Maya Booting, Blender Ready, Houdini Ready.
        let events1 = store.reconcile(
            &[maya.clone(), blender.clone(), houdini.clone()],
            stale_timeout,
            &diag,
            &resilience,
            &cap_idx,
        );
        assert_eq!(events1.len(), 3);
        let rev1 = store.revision();
        assert_eq!(rev1, 3);

        // Idempotent reconcile does not bump revision or emit events.
        let events_noop = store.reconcile(
            &[maya.clone(), blender.clone(), houdini.clone()],
            stale_timeout,
            &diag,
            &resilience,
            &cap_idx,
        );
        assert!(events_noop.is_empty());
        assert_eq!(store.revision(), rev1);

        // Maya finishes booting (becomes Ready); Blender suffers a probe failure (Degraded);
        // Houdini disappears (Offline).
        maya.status = ServiceStatus::Available;
        maya.port = 19000;
        diag.record_probe_failure(
            blender.instance_id,
            ProbeFailure {
                kind: "unreachable".to_string(),
                message: "connection refused".to_string(),
                probed_url: "http://127.0.0.1:19001/v1/readyz".to_string(),
            },
        );
        let events2 = store.reconcile(
            &[maya.clone(), blender.clone()],
            stale_timeout,
            &diag,
            &resilience,
            &cap_idx,
        );
        assert_eq!(events2.len(), 3);
        assert_eq!(
            store.get(&maya.instance_id).unwrap().lifecycle,
            NodeLifecycleState::Ready
        );
        assert_eq!(
            store.get(&blender.instance_id).unwrap().lifecycle,
            NodeLifecycleState::Degraded
        );
        assert_eq!(
            store.get(&houdini.instance_id).unwrap().lifecycle,
            NodeLifecycleState::Offline
        );

        let snap = store.snapshot();
        assert_eq!(snap.summary.total, 3);
        assert_eq!(snap.summary.ready, 1);
        assert_eq!(snap.summary.degraded, 1);
        assert_eq!(snap.summary.offline, 1);
        assert_eq!(snap.summary.online, 2);

        let replay = store.recent_transitions(Some(events1.last().unwrap().seq), 16);
        assert_eq!(replay.len(), 3);
        assert!(replay.iter().all(|ev| ev.seq > events1.last().unwrap().seq));
    }

    #[test]
    fn node_state_detects_open_circuit_and_caps_ring_buffer() {
        let store = NodeStateStore::new();
        let diag = InstanceDiagnosticsStore::new();
        let resilience = GatewayResilienceState::new(1, 1, Duration::from_secs(60));
        let cap_idx = CapabilityIndex::new();
        let maya = sample_entry("maya", "127.0.0.1", 19110);

        store.reconcile(
            &[maya.clone()],
            Duration::from_secs(30),
            &diag,
            &resilience,
            &cap_idx,
        );
        resilience
            .circuits()
            .on_transport_failure("http://127.0.0.1:19110");
        let events = store.reconcile(
            &[maya.clone()],
            Duration::from_secs(30),
            &diag,
            &resilience,
            &cap_idx,
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].to, NodeLifecycleState::Degraded);
        assert_eq!(events[0].reason, "circuit_breaker_open");
        assert!(store.get(&maya.instance_id).unwrap().circuit_open);

        // Push > MAX_TRANSITIONS flips to verify bounded ring buffer.
        for i in 0..(MAX_TRANSITIONS + 10) {
            if i % 2 == 0 {
                resilience.circuits().on_success("http://127.0.0.1:19110");
            } else {
                resilience
                    .circuits()
                    .on_transport_failure("http://127.0.0.1:19110");
            }
            store.reconcile(
                &[maya.clone()],
                Duration::from_secs(30),
                &diag,
                &resilience,
                &cap_idx,
            );
        }
        assert_eq!(
            store.recent_transitions(None, MAX_TRANSITIONS + 20).len(),
            MAX_TRANSITIONS
        );
    }
}
