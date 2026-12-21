//! Phase 4 — per-instance worker snapshots for the admin UI.
//!
//! Today we render workers from the data the gateway already has on hand
//! (registry-side `ServiceEntry`): `instance_id`, `dcc_type`, `pid`,
//! `mcp_url`, `status`, `display_name`, `registered_at`, `last_heartbeat`,
//! `version`, `adapter_version`.  This gives operators "which DCC is alive,
//! how long has it been alive, when did it last heartbeat" without having
//! to round-trip the backend.
//!
//! Runtime fields come from the shared instance-context collector: local
//! process/system metrics plus each backend's `/v1/context`.
//!
//! Process metrics (`cpu_percent`, `memory_bytes`, `virtual_memory_bytes`) are
//! sampled from the OS process table for `entry.pid` and are therefore `null`
//! whenever that PID is not present on the host — including for synthetic PIDs
//! used in tests. Tests must assert the field contract (number when the PID is
//! sampled, `null` otherwise), never a fixed value, or pin the assertion to a
//! PID that is known to exist. The projection itself is pinned by
//! `entry_to_worker_projects_stubbed_process_metrics`, which injects fixed
//! values through [`InstanceContext`].

use std::time::{SystemTime, UNIX_EPOCH};

use dcc_mcp_gateway_admin::{
    WorkerHealth, WorkerSnapshot, instance_server_binary_version, workers_payload,
};
use serde_json::Value;

use crate::gateway::http_registration::{MCP_URL_METADATA_KEY, entry_mcp_url};
use crate::gateway::instance_context::InstanceContext;
use crate::gateway::state::GatewayState;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};

const DISPATCH_STATUS_METADATA_KEY: &str = "dispatch_status";
const DISPATCH_READY_AT_UNIX_METADATA_KEY: &str = "dispatch_ready_at_unix";
const HOST_RPC_URI_METADATA_KEY: &str = "host_rpc_uri";
const HOST_RPC_SCHEME_METADATA_KEY: &str = "host_rpc_scheme";
const GATEWAY_RUNTIME_MODE_METADATA_KEY: &str = "gateway_runtime_mode";
const GATEWAY_GUARDIAN_ENABLED_METADATA_KEY: &str = "gateway_guardian_enabled";
const GATEWAY_RECOVERY_DRIVER_METADATA_KEY: &str = "gateway_recovery_driver";
const REGISTRATION_REFRESH_MODE_METADATA_KEY: &str = "registration_refresh_mode";
const DISPATCH_STATUS_READY: &str = "ready";
const GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN: &str = "daemon_guardian";
const GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION: &str = "embedded_election";
const GATEWAY_RECOVERY_DRIVER_NONE: &str = "none";
const REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT: &str = "file_registry_heartbeat";

fn metadata_text(e: &ServiceEntry, key: &str) -> Option<String> {
    e.metadata
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn metadata_bool(e: &ServiceEntry, key: &str) -> bool {
    e.metadata
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

fn gateway_recovery_driver(
    e: &ServiceEntry,
    runtime_mode: Option<&str>,
    guardian_enabled: bool,
) -> String {
    metadata_text(e, GATEWAY_RECOVERY_DRIVER_METADATA_KEY).unwrap_or_else(|| {
        if guardian_enabled {
            GATEWAY_RECOVERY_DRIVER_DAEMON_GUARDIAN.to_string()
        } else if runtime_mode == Some("embedded-fallback") {
            GATEWAY_RECOVERY_DRIVER_EMBEDDED_ELECTION.to_string()
        } else {
            GATEWAY_RECOVERY_DRIVER_NONE.to_string()
        }
    })
}

/// Map gateway runtime state into the backend-neutral admin worker contract.
///
/// Infrastructure discovery and context collection remain owned by the gateway;
/// the admin crate owns the stable JSON projection.
fn entry_to_worker(
    e: &ServiceEntry,
    gs: &GatewayState,
    context: &InstanceContext,
) -> WorkerSnapshot {
    let stale = e.is_stale(gs.stale_timeout);
    let status = if stale {
        "stale".to_string()
    } else {
        e.status.to_string()
    };

    let registered_secs = e
        .registered_at
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    let last_heartbeat_secs = e
        .last_heartbeat
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());

    // Uptime since the registry first observed this instance — best-effort
    // proxy for "how long has this DCC been alive".  If the system clock
    // moved backwards this can be 0; we surface 0 rather than a negative.
    let uptime_secs = SystemTime::now()
        .duration_since(e.registered_at)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dispatch_status = metadata_text(e, DISPATCH_STATUS_METADATA_KEY);
    let dispatch_has_mcp_url = metadata_text(e, MCP_URL_METADATA_KEY).is_some();
    // Registration, readiness and dispatch stay distinct (#3119): a declared
    // `dispatch_status=ready` row whose cached HTTP readiness probe is red must
    // not be shown as callable in the admin Instances panel, matching the
    // `gateway://instances`, `/v1/instances` and `/v1/readyz` projections.
    let effective = crate::gateway::instance_diagnostics::EffectiveReadiness::from_diagnostics(
        gs.instance_diagnostics.get(&e.instance_id).as_ref(),
    );
    let dispatch_ready = dispatch_status.as_deref() == Some(DISPATCH_STATUS_READY)
        && dispatch_has_mcp_url
        && matches!(e.status, ServiceStatus::Available | ServiceStatus::Busy)
        && !stale
        && !effective.is_not_ready();
    let gateway_runtime_mode = metadata_text(e, GATEWAY_RUNTIME_MODE_METADATA_KEY);
    let gateway_guardian_enabled = metadata_bool(e, GATEWAY_GUARDIAN_ENABLED_METADATA_KEY);
    let recovery_driver =
        gateway_recovery_driver(e, gateway_runtime_mode.as_deref(), gateway_guardian_enabled);
    let registration_refresh_mode = metadata_text(e, REGISTRATION_REFRESH_MODE_METADATA_KEY)
        .unwrap_or_else(|| REGISTRATION_REFRESH_MODE_FILE_REGISTRY_HEARTBEAT.to_string());
    let server_version = instance_server_binary_version(e).map(|(version, _)| version);

    WorkerSnapshot {
        instance_id: e.instance_id.to_string(),
        dcc_type: e.dcc_type.clone(),
        display_name: e.display_name.clone(),
        pid: e.pid,
        host_pid: e.host_pid,
        mcp_url: entry_mcp_url(e),
        host: e.host.clone(),
        port: e.port,
        status,
        stale,
        uptime_secs,
        registered_at_unix: registered_secs,
        last_heartbeat_unix: last_heartbeat_secs,
        version: e.version.clone(),
        server_version,
        adapter_version: e.adapter_version.clone(),
        instance_type: e.instance_type().unwrap_or("unknown").to_owned(),
        adapter_dcc: e.adapter_dcc.clone(),
        scene: context.scene.clone(),
        documents: context.documents.clone(),
        loaded_skills: context.loaded_skills.clone(),
        loaded_skill_count: context.loaded_skill_count,
        action_count: context.action_count,
        performance: crate::gateway::instance_context::performance_json(context),
        failure_reason: e.metadata.get("failure_reason").cloned(),
        failure_stage: e.metadata.get("failure_stage").cloned(),
        dispatch_status,
        dispatch_ready,
        dispatch_ready_at_unix: metadata_text(e, DISPATCH_READY_AT_UNIX_METADATA_KEY),
        host_rpc_uri: metadata_text(e, HOST_RPC_URI_METADATA_KEY),
        host_rpc_scheme: metadata_text(e, HOST_RPC_SCHEME_METADATA_KEY),
        gateway_runtime_mode,
        gateway_guardian_enabled,
        gateway_recovery_driver: recovery_driver,
        registration_refresh_mode,
        metadata: serde_json::to_value(&e.metadata).unwrap_or_default(),
        cpu_percent: context.process.cpu_percent,
        memory_bytes: context.process.memory_bytes,
        virtual_memory_bytes: context.process.virtual_memory_bytes,
        backend_context_error: context.backend_context_error.clone(),
    }
}

/// Snapshot every alive instance into a Workers payload.
///
/// The admin Instances panel is an operator view of current DCC backends plus
/// still-alive diagnostics such as sidecars stuck in `Booting`. Stale/dead
/// registry rows are filtered, while `Booting` rows stay visible with their
/// structured failure metadata.
pub async fn build_workers_payload(gs: &GatewayState) -> Value {
    use dcc_mcp_transport::discovery::types::ServiceStatus;

    let live_instances = match gs.read_alive_instances_async().await {
        Ok((entries, _)) => entries,
        Err(_) => gs.all_instances_async().await,
    }
    .into_iter()
    .filter(|e| !e.is_stale(gs.stale_timeout))
    .collect::<Vec<_>>();

    let contexts = crate::gateway::instance_context::collect(gs, &live_instances).await;
    let workers = live_instances
        .iter()
        .map(|e| {
            let stale = e.is_stale(gs.stale_timeout);
            let health = if stale {
                WorkerHealth::Stale
            } else if matches!(e.status, ServiceStatus::Available | ServiceStatus::Busy) {
                WorkerHealth::Live
            } else {
                WorkerHealth::Unhealthy
            };
            let context = contexts.get(&e.instance_id).cloned().unwrap_or_default();
            (entry_to_worker(e, gs, &context), health)
        })
        .collect();
    workers_payload(workers)
}

#[cfg(all(test, feature = "admin"))]
mod tests {
    use super::*;
    use dcc_mcp_transport::discovery::types::{
        INSTANCE_TYPE_METADATA_KEY, SERVER_BINARY_VERSION_METADATA_KEY,
    };

    /// Process metrics reach the worker projection through
    /// [`InstanceContext`], which is the injection point for tests: the
    /// collector fills it by sampling the OS process table for `entry.pid`,
    /// while a unit test can fill it with fixed values. Pinning the contract
    /// here keeps every PID-dependent test above independent of the host's
    /// process table.
    #[test]
    fn entry_to_worker_projects_stubbed_process_metrics() {
        use crate::gateway::instance_context::ProcessMetrics;
        use serde_json::json;

        let gs = crate::gateway::admin::tests::admin_tests::make_gateway_state();
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", 18813);
        entry.pid = Some(4242);

        let sampled = entry_to_worker(
            &entry,
            &gs,
            &InstanceContext {
                process: ProcessMetrics {
                    cpu_percent: Some(12.5),
                    memory_bytes: Some(4096),
                    virtual_memory_bytes: Some(8192),
                },
                ..Default::default()
            },
        );
        assert_eq!(sampled.cpu_percent, Some(12.5));
        assert_eq!(sampled.memory_bytes, Some(4096));
        assert_eq!(sampled.virtual_memory_bytes, Some(8192));
        let sampled_json = workers_payload(vec![(sampled, WorkerHealth::Live)]);
        assert_eq!(sampled_json["workers"][0]["cpu_percent"], json!(12.5));
        assert_eq!(sampled_json["workers"][0]["memory_bytes"], json!(4096));

        // No sample available — unknown PID, or a platform that could not read
        // the process — projects as null instead of a fabricated number.
        let unsampled = entry_to_worker(&entry, &gs, &InstanceContext::default());
        assert_eq!(unsampled.cpu_percent, None);
        let unsampled_json = workers_payload(vec![(unsampled, WorkerHealth::Live)]);
        assert!(unsampled_json["workers"][0]["cpu_percent"].is_null());
        assert!(unsampled_json["workers"][0]["memory_bytes"].is_null());
    }

    #[test]
    fn instance_type_projections_use_the_discovery_tag() {
        use crate::gateway::admin::tests::admin_tests::make_gateway_state;
        use crate::gateway::state::entry_to_json;
        use std::time::Duration;

        let gs = make_gateway_state();
        let mut entry =
            ServiceEntry::new("blender", "127.0.0.1", 18812).with_adapter_version("0.4.0");
        entry
            .metadata
            .insert(SERVER_BINARY_VERSION_METADATA_KEY.into(), "0.20.0".into());
        entry
            .metadata
            .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());

        for (tag, expected) in [
            (None, None),
            (Some(" "), None),
            (Some("gui"), Some("gui")),
            (Some("standalone"), Some("standalone")),
            (Some(" headless-worker "), Some("headless-worker")),
            (Some("Future-Mode"), Some("Future-Mode")),
        ] {
            let mut entry = entry.clone();
            if let Some(tag) = tag {
                entry
                    .metadata
                    .insert(INSTANCE_TYPE_METADATA_KEY.into(), tag.into());
            }

            let instance = entry_to_json(&entry, Duration::from_secs(30), None);
            let worker = entry_to_worker(&entry, &gs, &InstanceContext::default());
            let workers = workers_payload(vec![(worker, WorkerHealth::Live)]);
            assert_eq!(instance["lifecycle"]["instance_type"].as_str(), expected);
            assert_eq!(
                workers["workers"][0]["instance_type"],
                expected.unwrap_or("unknown")
            );
        }
    }

    /// #3119: the admin Instances panel must agree with the gateway's other
    /// dispatch projections across a readiness failure and its recovery. A
    /// declared-ready row drops out of the callable set when its cached probe
    /// is red, then re-enters when the probe recovers.
    #[test]
    fn dispatch_ready_tracks_cached_readiness_across_failure_and_recovery() {
        use crate::gateway::admin::tests::admin_tests::make_gateway_state;
        use crate::gateway::backend_client::probe::ProbeFailure;
        use dcc_mcp_skill_rest::ReadinessReport;

        let gs = make_gateway_state();
        let mut entry = ServiceEntry::new("painter", "127.0.0.1", 18778);
        entry.status = ServiceStatus::Available;
        entry
            .metadata
            .insert(DISPATCH_STATUS_METADATA_KEY.into(), "ready".into());
        entry.metadata.insert(
            MCP_URL_METADATA_KEY.into(),
            "http://127.0.0.1:18778/mcp".into(),
        );
        let instance_id = entry.instance_id;

        // No probe cached: absence of data must not gate dispatch.
        let worker = entry_to_worker(&entry, &gs, &InstanceContext::default());
        assert!(worker.dispatch_ready);

        // Probe failed: registered/online but not dispatchable.
        gs.instance_diagnostics.record_probe_failure(
            instance_id,
            ProbeFailure {
                kind: "unreachable".to_string(),
                message: "connection refused".to_string(),
                probed_url: "http://127.0.0.1:18778/v1/readyz".to_string(),
            },
        );
        let worker = entry_to_worker(&entry, &gs, &InstanceContext::default());
        assert!(!worker.dispatch_ready);

        // Probe recovered green: dispatchable again.
        gs.instance_diagnostics.record_readiness(
            instance_id,
            ReadinessReport {
                process: true,
                dcc: true,
                skill_catalog: true,
                dispatcher: true,
                host_execution_bridge: true,
                main_thread_executor: true,
            },
        );
        let worker = entry_to_worker(&entry, &gs, &InstanceContext::default());
        assert!(worker.dispatch_ready);
    }
}
