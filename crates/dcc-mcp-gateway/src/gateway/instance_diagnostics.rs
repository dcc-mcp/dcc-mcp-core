//! Per-backend diagnostics cached by the gateway (#1076).
//!
//! Populated by the health-check loop (readiness) and failed call paths
//! (last error). Surfaced on `gateway://instances`, `GET /v1/instances`,
//! and gateway-proxied error envelopes — not on successful search/call hits.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_mcp_skill_rest::ReadinessReport;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::gateway::backend_client::probe::ProbeFailure;
use crate::gateway::http_registration::entry_mcp_url;
use crate::gateway::node_state::NodeStateStore;
use dcc_mcp_transport::discovery::types::ServiceEntry;

/// Summary of the last failed backend call for an instance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LastCallError {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_unix_secs: Option<u64>,
}

/// Cached diagnostics for one DCC backend row.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readiness: Option<ReadinessReport>,
    /// Why the last readiness probe produced no report (#4209).
    ///
    /// Present exactly when the gateway could not read the backend's
    /// readiness surface — the case that previously showed up as a bare
    /// `live=1 / ready=0` counter with no per-instance detail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe_failure: Option<ProbeFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<LastCallError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probed_at_unix_secs: Option<u64>,
}

/// In-memory store keyed by `instance_id` (not persisted to `services.json`).
#[derive(Debug, Default)]
pub struct InstanceDiagnosticsStore {
    inner: RwLock<HashMap<Uuid, InstanceDiagnostics>>,
    node_state: Arc<NodeStateStore>,
}

impl InstanceDiagnosticsStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the unified SSOT node lifecycle store co-owned by this gateway.
    #[must_use]
    pub fn node_state(&self) -> Arc<NodeStateStore> {
        self.node_state.clone()
    }

    pub fn record_readiness(&self, instance_id: Uuid, report: ReadinessReport) {
        let now = unix_now_secs();
        let mut map = self.inner.write();
        let entry = map.entry(instance_id).or_default();
        entry.readiness = Some(report);
        entry.probe_failure = None;
        entry.probed_at_unix_secs = Some(now);
    }

    /// Record why a readiness probe produced no report (#4209).
    ///
    /// The cached readiness report is cleared so operators never read a green
    /// snapshot next to a failure that superseded it.
    pub fn record_probe_failure(&self, instance_id: Uuid, failure: ProbeFailure) {
        let now = unix_now_secs();
        let mut map = self.inner.write();
        let entry = map.entry(instance_id).or_default();
        entry.readiness = None;
        entry.probe_failure = Some(failure);
        entry.probed_at_unix_secs = Some(now);
    }

    /// Record that the newest probe produced **no** report at all (#4209).
    ///
    /// This is the legacy path: a backend without a `/v1/readyz` surface that
    /// answers `GET /health` with 200 comes back `Ready`, so there is nothing
    /// to cache and [`Self::record_readiness`] never runs. Both fields from
    /// the previous epoch are dropped rather than just the failure — keeping a
    /// stale `readiness` next to a freshly stamped `probed_at_unix_secs`
    /// presented "last probed a second ago" evidence for a report the newest
    /// probe could not confirm. `HostExecutionStatus` then reports `Unknown`,
    /// which is the honest answer for a backend that exposes no readiness
    /// surface.
    pub fn clear_probe_state(&self, instance_id: Uuid) {
        let now = unix_now_secs();
        let mut map = self.inner.write();
        let entry = map.entry(instance_id).or_default();
        entry.readiness = None;
        entry.probe_failure = None;
        entry.probed_at_unix_secs = Some(now);
    }

    pub fn record_call_error(
        &self,
        instance_id: Uuid,
        kind: impl Into<String>,
        message: impl Into<String>,
    ) {
        let mut map = self.inner.write();
        let entry = map.entry(instance_id).or_default();
        entry.last_error = Some(LastCallError {
            kind: kind.into(),
            message: message.into(),
            at_unix_secs: Some(unix_now_secs()),
        });
    }

    #[must_use]
    pub fn get(&self, instance_id: &Uuid) -> Option<InstanceDiagnostics> {
        self.inner.read().get(instance_id).cloned()
    }

    /// Compact JSON for instance list rows and error envelopes.
    #[must_use]
    pub fn to_json_value(diag: &InstanceDiagnostics) -> Value {
        serde_json::to_value(diag).unwrap_or_else(|_| json!({}))
    }
}

/// Host-execution readiness summary (issue #1331, #2420).
///
/// `ready` when every bit required to dispatch an action is green.
/// For sidecar-dispatch instances (e.g. 3ds Max per_dcc_sidecar),
/// only `dispatcher` and `dcc` are required — sidecar dispatch does
/// not need `host_execution_bridge` or `main_thread_executor`.
/// For non-sidecar instances, all four bits must be green.
///
/// Lifted to the top level of the instance JSON so admin / agent surfaces
/// can distinguish "online but execution bridge not attached" from
/// "fully ready" without parsing the nested `diagnostics.readiness` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostExecutionStatus {
    Ready,
    NotReady,
    Unknown,
}

impl HostExecutionStatus {
    /// Stable label used in JSON, logs, and admin counters.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotReady => "not_ready",
            Self::Unknown => "unknown",
        }
    }

    /// Derive the summary from a cached [`InstanceDiagnostics`] entry.
    ///
    /// When `uses_sidecar` is true, only `dispatcher` and `dcc` are
    /// required — sidecar dispatch does not need host execution bridge
    /// or main thread executor (PIP-2420).
    #[must_use]
    pub fn from_diagnostics(diag: Option<&InstanceDiagnostics>, uses_sidecar: bool) -> Self {
        let Some(report) = diag.and_then(|d| d.readiness.as_ref()) else {
            return Self::Unknown;
        };
        if !report.dispatcher || !report.dcc {
            return Self::NotReady;
        }
        if uses_sidecar {
            // Sidecar dispatch only needs dispatcher + dcc.
            Self::Ready
        } else if report.host_execution_bridge && report.main_thread_executor {
            Self::Ready
        } else {
            Self::NotReady
        }
    }

    /// Bounded list of readiness bits that are currently red, for the
    /// admin/debug remediation hint. Empty when status is `Ready` or
    /// `Unknown`.
    ///
    /// When `uses_sidecar` is true, `host_execution_bridge` and
    /// `main_thread_executor` are intentionally excluded from the
    /// missing-bits list because sidecar dispatch does not require them.
    #[must_use]
    pub fn missing_bits(
        diag: Option<&InstanceDiagnostics>,
        uses_sidecar: bool,
    ) -> Vec<&'static str> {
        let Some(report) = diag.and_then(|d| d.readiness.as_ref()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if !report.dispatcher {
            out.push("dispatcher");
        }
        if !report.dcc {
            out.push("dcc");
        }
        if !uses_sidecar {
            if !report.host_execution_bridge {
                out.push("host_execution_bridge");
            }
            if !report.main_thread_executor {
                out.push("main_thread_executor");
            }
        }
        out
    }
}

/// Effective HTTP-readiness verdict for an instance, derived from the cached
/// readiness probe (issue #3119).
///
/// Registration (`ServiceStatus`) and declared dispatch metadata describe what
/// an adapter *claims*; this verdict describes what the gateway last observed
/// on its readiness endpoint. Keeping them separate prevents a registered,
/// process-alive adapter whose readiness endpoint stopped answering from being
/// presented as dispatchable. A failed probe is reported as [`Self::NotReady`]
/// with the probe's own reason; it is never reinterpreted as a compatibility or
/// version mismatch (that must come from effective compatibility data, not a
/// timeout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectiveReadiness {
    /// The cached probe reported all base routing bits green (or a legacy
    /// health endpoint answered — there is no report to contradict dispatch).
    Ready,
    /// The cached probe reported red readiness bits or could not be read.
    /// Carries a short reason that does not guess at compatibility.
    NotReady { reason: String },
    /// No probe result has been cached yet. Absence of data is not proof of
    /// unreadiness, so callers must not gate dispatch on `Unknown`.
    Unknown,
}

impl EffectiveReadiness {
    #[must_use]
    pub fn from_diagnostics(diag: Option<&InstanceDiagnostics>) -> Self {
        let Some(diag) = diag else {
            return Self::Unknown;
        };
        if let Some(failure) = &diag.probe_failure {
            return Self::NotReady {
                reason: failure.message.clone(),
            };
        }
        match diag.readiness.as_ref() {
            Some(report) if !report.is_ready() => Self::NotReady {
                reason: report.status_hint(),
            },
            Some(_) => Self::Ready,
            None => Self::Unknown,
        }
    }

    /// True only for a positive observation that readiness is currently red.
    #[must_use]
    pub fn is_not_ready(&self) -> bool {
        matches!(self, Self::NotReady { .. })
    }

    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotReady { .. } => "not_ready",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::NotReady { reason } => Some(reason),
            _ => None,
        }
    }
}

/// Build the `backend` object attached to gateway call errors.
#[must_use]
pub fn backend_error_attachment(
    entry: &ServiceEntry,
    gateway_mcp_url: &str,
    diagnostics: Option<&InstanceDiagnostics>,
    backend_body: Option<&Value>,
) -> Value {
    let direct_mcp_url = entry_mcp_url(entry);
    let mut backend = json!({
        "instance_id": entry.instance_id.to_string(),
        "display_id": entry.display_id(),
        "dcc_type": entry.dcc_type,
        "display_name": entry.display_name,
        "adapter_version": entry.adapter_version,
        "adapter_dcc": entry.adapter_dcc,
        "mcp_url": direct_mcp_url,
        "gateway_mcp_url": gateway_mcp_url,
    });
    if let Some(diag) = diagnostics {
        backend["diagnostics"] = InstanceDiagnosticsStore::to_json_value(diag);
    }
    if let Some(body) = backend_body {
        backend["error_body"] = body.clone();
    }
    backend
}

/// Try to extract a JSON `ServiceError` body from a REST forward failure string.
#[must_use]
pub fn parse_rest_error_json(err: &str) -> Option<Value> {
    let json_start = err.find('{')?;
    let slice = &err[json_start..];
    let value: Value = serde_json::from_str(slice).ok()?;
    if value.get("kind").is_some() {
        Some(value)
    } else {
        None
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rest_error_json_extracts_skill_rest_body() {
        let err = r#"http://127.0.0.1:8765: HTTP 409 Conflict: {"kind":"thread-affinity-violation","message":"x"}"#;
        let body = parse_rest_error_json(err).expect("json body");
        assert_eq!(body["kind"], "thread-affinity-violation");
    }

    #[test]
    fn effective_readiness_is_unknown_without_a_probe() {
        assert_eq!(
            EffectiveReadiness::from_diagnostics(None),
            EffectiveReadiness::Unknown
        );
        assert_eq!(
            EffectiveReadiness::from_diagnostics(Some(&InstanceDiagnostics::default())),
            EffectiveReadiness::Unknown
        );
    }

    #[test]
    fn effective_readiness_is_ready_for_a_green_report() {
        let diag = InstanceDiagnostics {
            readiness: Some(ReadinessReport {
                process: true,
                dcc: true,
                skill_catalog: true,
                dispatcher: true,
                host_execution_bridge: true,
                main_thread_executor: true,
            }),
            ..Default::default()
        };
        assert_eq!(
            EffectiveReadiness::from_diagnostics(Some(&diag)),
            EffectiveReadiness::Ready
        );
    }

    #[test]
    fn effective_readiness_is_not_ready_for_a_red_report_with_reason() {
        let diag = InstanceDiagnostics {
            readiness: Some(ReadinessReport {
                process: true,
                dcc: false,
                skill_catalog: true,
                dispatcher: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let verdict = EffectiveReadiness::from_diagnostics(Some(&diag));
        assert!(verdict.is_not_ready());
        assert!(verdict.reason().is_some_and(|r| r.contains("dcc=false")));
    }

    #[test]
    fn effective_readiness_uses_probe_failure_reason_not_a_compatibility_guess() {
        // A failed readiness probe is a transport/HTTP failure. It must be
        // reported with the probe's own detail and never relabelled as a
        // version or compatibility mismatch (issue #3119).
        let diag = InstanceDiagnostics {
            probe_failure: Some(ProbeFailure {
                kind: "unreachable".to_string(),
                message: "GET http://127.0.0.1:1234/v1/readyz failed: connection refused"
                    .to_string(),
                probed_url: "http://127.0.0.1:1234/v1/readyz".to_string(),
            }),
            ..Default::default()
        };
        let verdict = EffectiveReadiness::from_diagnostics(Some(&diag));
        assert_eq!(verdict.label(), "not_ready");
        assert!(verdict.is_not_ready());
        let reason = verdict.reason().expect("reason present");
        assert!(reason.contains("connection refused"));
        assert!(!reason.to_ascii_lowercase().contains("compatib"));
        assert!(!reason.to_ascii_lowercase().contains("version"));
    }

    #[test]
    fn store_records_readiness_and_last_error() {
        let store = InstanceDiagnosticsStore::new();
        let id = Uuid::new_v4();
        store.record_readiness(
            id,
            ReadinessReport {
                process: true,
                dcc: true,
                skill_catalog: true,
                dispatcher: false,
                host_execution_bridge: false,
                main_thread_executor: false,
            },
        );
        store.record_call_error(id, "thread-affinity-violation", "boom");
        let diag = store.get(&id).unwrap();
        assert!(!diag.readiness.as_ref().unwrap().dispatcher);
        assert_eq!(
            diag.last_error.as_ref().unwrap().kind,
            "thread-affinity-violation"
        );
    }

    // ── HostExecutionStatus (issue #1331) ─────────────────────────────────

    fn diag_with(report: ReadinessReport) -> InstanceDiagnostics {
        InstanceDiagnostics {
            readiness: Some(report),
            ..Default::default()
        }
    }

    #[test]
    fn host_execution_status_unknown_without_probe() {
        assert_eq!(
            HostExecutionStatus::from_diagnostics(None, false),
            HostExecutionStatus::Unknown
        );
        assert_eq!(HostExecutionStatus::Unknown.label(), "unknown");
        assert!(HostExecutionStatus::missing_bits(None, false).is_empty());
    }

    #[test]
    fn host_execution_status_ready_when_all_bits_green() {
        let diag = diag_with(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: true,
            main_thread_executor: true,
        });
        assert_eq!(
            HostExecutionStatus::from_diagnostics(Some(&diag), false),
            HostExecutionStatus::Ready
        );
        assert_eq!(HostExecutionStatus::Ready.label(), "ready");
        assert!(HostExecutionStatus::missing_bits(Some(&diag), false).is_empty());
    }

    #[test]
    fn host_execution_status_not_ready_lists_missing_bits() {
        let diag = diag_with(ReadinessReport {
            process: true,
            dcc: false,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: false,
            main_thread_executor: true,
        });
        assert_eq!(
            HostExecutionStatus::from_diagnostics(Some(&diag), false),
            HostExecutionStatus::NotReady
        );
        assert_eq!(HostExecutionStatus::NotReady.label(), "not_ready");
        let missing = HostExecutionStatus::missing_bits(Some(&diag), false);
        assert_eq!(missing, vec!["dcc", "host_execution_bridge"]);
    }

    #[test]
    fn host_execution_status_skill_catalog_red_does_not_block_ready() {
        // skill_catalog red is irrelevant for host execution; it gates discovery.
        let diag = diag_with(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: false,
            dispatcher: true,
            host_execution_bridge: true,
            main_thread_executor: true,
        });
        assert_eq!(
            HostExecutionStatus::from_diagnostics(Some(&diag), false),
            HostExecutionStatus::Ready
        );
    }

    #[test]
    fn sidecar_ready_without_host_execution_bits() {
        // Sidecar-dispatch instances don't need host_execution_bridge
        // or main_thread_executor (PIP-2420).
        let diag = diag_with(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: true,
            host_execution_bridge: false,
            main_thread_executor: false,
        });
        assert_eq!(
            HostExecutionStatus::from_diagnostics(Some(&diag), true),
            HostExecutionStatus::Ready
        );
        let missing = HostExecutionStatus::missing_bits(Some(&diag), true);
        assert!(missing.is_empty());
    }

    #[test]
    fn sidecar_not_ready_when_dispatcher_missing() {
        let diag = diag_with(ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: false,
            host_execution_bridge: true,
            main_thread_executor: true,
        });
        assert_eq!(
            HostExecutionStatus::from_diagnostics(Some(&diag), true),
            HostExecutionStatus::NotReady
        );
        let missing = HostExecutionStatus::missing_bits(Some(&diag), true);
        assert_eq!(missing, vec!["dispatcher"]);
    }
}
