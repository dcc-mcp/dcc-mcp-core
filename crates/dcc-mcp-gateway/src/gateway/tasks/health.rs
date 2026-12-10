use std::sync::Arc;
use std::time::Duration;

use agent_buddy_client::BuddyClient;
use agent_buddy_protocol::BuddyStatus;
use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{GATEWAY_SENTINEL_DCC_TYPE, ServiceEntry, ServiceStatus};

use crate::gateway::buddy::emit_instance_probe_status;
use crate::gateway::http_registration::entry_mcp_url_candidates;
use crate::gateway::instance_diagnostics::InstanceDiagnosticsStore;

/// Configuration for the health-check task.
pub(crate) struct HealthCheckConfig {
    pub own_host: String,
    pub own_port: u16,
    pub health_check_interval_secs: u64,
    pub health_check_failures: u32,
    pub buddy: BuddyClient,
    #[cfg(feature = "prometheus")]
    pub metrics: Arc<crate::gateway::event_log::GatewayMetrics>,
}

/// The MCP URLs the health loop should probe for a registry row.
///
/// Delegates to [`entry_mcp_url_candidates`], the same resolver dispatch uses
/// ([`crate::gateway::http_registration::entry_dispatch_mcp_url`]) so liveness
/// and dispatch cannot disagree about the endpoint again (#4209). See that
/// function for the candidate order.
fn probe_urls_for_entry(entry: &ServiceEntry) -> Vec<String> {
    entry_mcp_url_candidates(entry)
}

/// Probe each candidate URL in priority order until one answers.
///
/// Only [`ProbeOutcome::Unreachable`] moves on to the next candidate: a
/// backend that answers `/v1/readyz` — green or red — has given a definitive
/// answer. When every candidate is unreachable the failure names each URL
/// that was tried, so an operator can see the endpoint dispatch would use
/// as well as the ones it fell back to (#4209).
async fn probe_candidates(
    client: &reqwest::Client,
    urls: &[String],
    timeout: Duration,
) -> crate::gateway::backend_client::probe::ReadinessProbeResult {
    use crate::gateway::backend_client::probe::{
        ProbeOutcome, ReadinessProbeResult, probe_mcp_readiness_detailed,
    };

    let mut first_failure: Option<ReadinessProbeResult> = None;
    let mut unreachable = Vec::new();
    for url in urls {
        let result = probe_mcp_readiness_detailed(client, url, timeout).await;
        if !matches!(result.outcome, ProbeOutcome::Unreachable) {
            return result;
        }
        unreachable.push(url.clone());
        if first_failure.is_none() {
            first_failure = Some(result);
        }
    }

    let Some(mut result) = first_failure else {
        return ReadinessProbeResult {
            report: None,
            outcome: ProbeOutcome::Unreachable,
            failure: None,
        };
    };
    if unreachable.len() > 1 {
        // The first URL is already named by `failure.probed_url`; list only
        // the additional candidates that were tried and also unreachable.
        let others = unreachable[1..].join(", ");
        if let Some(failure) = result.failure.as_mut() {
            failure.message.push_str(&format!(
                "; {} other candidate endpoint(s) also unreachable: {others}",
                unreachable.len() - 1
            ));
        }
    }
    result
}

fn port_zero_boot_reason(entry: &ServiceEntry) -> String {
    entry
        .metadata
        .get("failure_reason")
        .cloned()
        .unwrap_or_else(|| "sidecar listener has not published an MCP port yet".to_string())
}

const MAX_CONCURRENT_HEALTH_PROBES: usize = 16;

/// Spawn the periodic backend health-check task (issues #556 / #854).
pub(crate) fn spawn_health_check_task(
    registry: Arc<FileRegistry>,
    http_client: reqwest::Client,
    event_log: Arc<crate::gateway::event_log::EventLog>,
    instance_diagnostics: Arc<InstanceDiagnosticsStore>,
    cfg: HealthCheckConfig,
) -> tokio::task::JoinHandle<()> {
    let effective_interval_secs = std::env::var("DCC_MCP_GATEWAY_HEALTH_INTERVAL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(cfg.health_check_interval_secs);
    let effective_failures = std::env::var("DCC_MCP_GATEWAY_HEALTH_FAILURES")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(cfg.health_check_failures);

    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(effective_interval_secs));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut failure_counts: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        let mut port_zero_seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        loop {
            interval.tick().await;
            run_health_check_tick(
                &registry,
                &http_client,
                &event_log,
                &instance_diagnostics,
                &cfg,
                effective_failures,
                &mut failure_counts,
                &mut port_zero_seen,
            )
            .await;
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_health_check_tick(
    registry: &Arc<FileRegistry>,
    http_client: &reqwest::Client,
    event_log: &crate::gateway::event_log::EventLog,
    instance_diagnostics: &InstanceDiagnosticsStore,
    cfg: &HealthCheckConfig,
    effective_failures: u32,
    failure_counts: &mut std::collections::HashMap<String, u32>,
    port_zero_seen: &mut std::collections::HashSet<String>,
) {
    use futures::stream::{self, StreamExt};

    let entries = {
        registry
            .list_all_async()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|e| {
                e.dcc_type != GATEWAY_SENTINEL_DCC_TYPE
                    && !crate::gateway::is_own_instance(e, &cfg.own_host, cfg.own_port)
            })
            .collect::<Vec<_>>()
    };

    // Probe the URLs dispatch and capability indexing resolve (#4209) with
    // bounded concurrency so large fleets do not open unbounded sockets.
    let probes: Vec<(String, Vec<String>)> = entries
        .iter()
        .filter(|e| e.port != 0)
        .map(|e| {
            (
                format!("{}:{}", e.dcc_type, e.instance_id),
                probe_urls_for_entry(e),
            )
        })
        .collect();
    let probe_results: std::collections::HashMap<String, _> = stream::iter(probes)
        .map(|(key, urls)| async move {
            let res = probe_candidates(http_client, &urls, Duration::from_secs(5)).await;
            (key, res)
        })
        .buffer_unordered(MAX_CONCURRENT_HEALTH_PROBES)
        .collect()
        .await;

    for entry in &entries {
        let key = format!("{}:{}", entry.dcc_type, entry.instance_id);
        let id8 = entry.instance_id.to_string()[..8].to_string();
        if entry.port == 0 {
            let first_seen = port_zero_seen.insert(key.clone());
            failure_counts.remove(&key);
            if !matches!(entry.status, ServiceStatus::Booting) {
                let _ = registry
                    .update_status_async(entry.key(), ServiceStatus::Booting)
                    .await;
                emit_instance_probe_status(
                    &cfg.buddy,
                    &key,
                    BuddyStatus::Connecting,
                    Some("booting"),
                    entry,
                );
            }
            if first_seen || !matches!(entry.status, ServiceStatus::Booting) {
                let reason = port_zero_boot_reason(entry);
                tracing::warn!(
                    dcc_type = %entry.dcc_type,
                    instance_id = %entry.instance_id,
                    reason = %reason,
                    "Health check skipped port=0 backend; keeping row Booting"
                );
                crate::gateway::event_log::record_event(
                    event_log,
                    #[cfg(feature = "prometheus")]
                    &cfg.metrics,
                    crate::gateway::event_log::EventKind::ProbeBooting,
                    &entry.dcc_type,
                    &id8,
                    Some(reason),
                );
            }
            continue;
        }
        port_zero_seen.remove(&key);
        let Some(result) = probe_results.get(&key) else {
            continue;
        };
        let outcome = result.outcome;
        if let Some(report) = &result.report {
            instance_diagnostics.record_readiness(entry.instance_id, report.clone());
        } else if let Some(failure) = &result.failure {
            // #4209: a red readiness report already explains itself, but
            // an unreachable probe previously left `readiness: null` and
            // no reason at all.
            instance_diagnostics.record_probe_failure(entry.instance_id, failure.clone());
        } else {
            // A pre-#660 backend answered the legacy `/health` probe
            // with 200 but exposes no `/v1/readyz` report. Nothing to
            // cache — and anything an earlier round recorded is now
            // stale: leaving it behind made `GET /v1/readyz` call a
            // healthy, dispatched-to instance "unreachable".
            instance_diagnostics.clear_probe_state(entry.instance_id);
        }

        if outcome.is_ready() {
            let recovered_from_failure = failure_counts.remove(&key).is_some();
            let was_not_available = !matches!(entry.status, ServiceStatus::Available);
            if recovered_from_failure || was_not_available {
                let updated = registry
                    .update_status_if_unchanged_async(entry.clone(), ServiceStatus::Available)
                    .await;
                if matches!(updated, Ok(true)) {
                    emit_instance_probe_status(
                        &cfg.buddy,
                        &key,
                        BuddyStatus::Done,
                        Some("available"),
                        entry,
                    );
                }
                tracing::info!(
                    dcc_type = %entry.dcc_type,
                    instance_id = %entry.instance_id,
                    previous_status = %entry.status,
                    "Readiness probe green — marking Available"
                );
            }
            #[cfg(feature = "prometheus")]
            cfg.metrics.inc_probe("ready");
            continue;
        }

        if outcome.is_alive() {
            if !matches!(entry.status, ServiceStatus::Booting) {
                let updated = registry
                    .update_status_if_unchanged_async(entry.clone(), ServiceStatus::Booting)
                    .await;
                if matches!(updated, Ok(true)) {
                    emit_instance_probe_status(
                        &cfg.buddy,
                        &key,
                        BuddyStatus::Connecting,
                        Some("booting"),
                        entry,
                    );
                }
                tracing::info!(
                    dcc_type = %entry.dcc_type,
                    instance_id = %entry.instance_id,
                    previous_status = %entry.status,
                    "Backend booting (GET /v1/readyz red) — marking Booting without deregister"
                );
                crate::gateway::event_log::record_event(
                    event_log,
                    #[cfg(feature = "prometheus")]
                    &cfg.metrics,
                    crate::gateway::event_log::EventKind::ProbeBooting,
                    &entry.dcc_type,
                    &id8,
                    None,
                );
            }
            failure_counts.remove(&key);
            continue;
        }

        let count = {
            let c = failure_counts.entry(key.clone()).or_insert(0);
            *c = c.saturating_add(1);
            *c
        };
        tracing::warn!(
            dcc_type = %entry.dcc_type,
            instance_id = %entry.instance_id,
            consecutive_failures = count,
            "Health check failed"
        );

        if count >= effective_failures {
            let updated = registry
                .update_status_if_unchanged_async(entry.clone(), ServiceStatus::Unreachable)
                .await;
            if !matches!(entry.status, ServiceStatus::Unreachable) && matches!(updated, Ok(true)) {
                emit_instance_probe_status(
                    &cfg.buddy,
                    &key,
                    BuddyStatus::Connecting,
                    Some("unreachable"),
                    entry,
                );
            }
            crate::gateway::event_log::record_event(
                event_log,
                #[cfg(feature = "prometheus")]
                &cfg.metrics,
                crate::gateway::event_log::EventKind::ProbeUnreachable,
                &entry.dcc_type,
                &id8,
                Some(format!("{} consecutive failures", count)),
            );
        }

        // A transport/readiness timeout is not proof that the DCC
        // process died: a monolithic host-main call can temporarily
        // starve HTTP while the independent registry heartbeat and
        // owner sentinel remain valid. Keep the row Unreachable so
        // agents can rediscover/retry it. Owner-lock/PID pruning and
        // remote-registration TTL are the authoritative death tests.
    }

    let active_keys: std::collections::HashSet<String> = entries
        .iter()
        .map(|e| format!("{}:{}", e.dcc_type, e.instance_id))
        .collect();
    failure_counts.retain(|key, _| active_keys.contains(key));
    port_zero_seen.retain(|key| active_keys.contains(key));
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Json;
    use dcc_mcp_transport::discovery::types::ServiceEntry;
    use serde_json::json;
    use tempfile::tempdir;

    /// Minimal probe target: always answers `GET /health`, and
    /// `GET /v1/readyz` with a fully green report when `mount_readyz` is set.
    ///
    /// `mount_readyz = false` reproduces a pre-#660 backend, the only shape
    /// that reaches the legacy `/health` fallback.
    async fn spawn_probe_backend(mount_readyz: bool) -> u16 {
        let mut app = axum::Router::new().route(
            "/health",
            axum::routing::get(|| async { Json(json!({ "ok": true })) }),
        );
        if mount_readyz {
            app = app.route(
                "/v1/readyz",
                axum::routing::get(|| async {
                    Json(json!({
                        "process": true,
                        "dcc": true,
                        "skill_catalog": true,
                        "dispatcher": true,
                        "host_execution_bridge": true,
                        "main_thread_executor": true,
                    }))
                }),
            );
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.ok() });
        port
    }

    /// Backend that answers every path with 404 — reachable, but exposing
    /// neither `/v1/readyz` nor a legacy health endpoint.
    async fn spawn_no_readiness_backend() -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(listener, axum::Router::new()).await.ok();
        });
        port
    }

    /// A port nothing listens on, so connecting fails immediately.
    async fn dead_port() -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        port
    }

    fn spawn_health_loop(
        registry: Arc<FileRegistry>,
        diagnostics: Arc<InstanceDiagnosticsStore>,
        own_port: u16,
        interval_secs: u64,
    ) -> tokio::task::JoinHandle<()> {
        spawn_health_check_task(
            registry,
            reqwest::Client::new(),
            Arc::new(crate::gateway::event_log::EventLog::new()),
            diagnostics,
            HealthCheckConfig {
                own_host: "127.0.0.1".into(),
                own_port,
                health_check_interval_secs: interval_secs,
                health_check_failures: 99,
                buddy: BuddyClient::noop(),
                #[cfg(feature = "prometheus")]
                metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
            },
        )
    }

    #[tokio::test]
    async fn port_zero_rows_stay_booting_and_are_not_deregistered() {
        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let mut entry = ServiceEntry::new("3dsmax", "127.0.0.1", 0);
        entry
            .metadata
            .insert("failure_reason".into(), "host-rpc connect failed".into());
        let key = entry.key();
        {
            let reg = &registry;
            reg.register(entry).unwrap();
        }

        let event_log = Arc::new(crate::gateway::event_log::EventLog::new());
        let handle = spawn_health_check_task(
            registry.clone(),
            reqwest::Client::new(),
            event_log.clone(),
            Arc::new(InstanceDiagnosticsStore::new()),
            HealthCheckConfig {
                own_host: "127.0.0.1".into(),
                own_port: 9765,
                health_check_interval_secs: 60,
                health_check_failures: 1,
                buddy: BuddyClient::noop(),
                #[cfg(feature = "prometheus")]
                metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
            },
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let row = {
                let reg = &registry;
                reg.get(&key)
            };
            if let Some(row) = row
                && row.status == ServiceStatus::Booting
                && event_log
                    .recent_events(10)
                    .iter()
                    .any(|event| event.event == crate::gateway::event_log::EventKind::ProbeBooting)
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "port=0 row was not marked Booting in time"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        handle.abort();

        let reg = &registry;
        let row = reg.get(&key).expect("port=0 row must remain registered");
        assert_eq!(row.status, ServiceStatus::Booting);
        assert_eq!(row.port, 0);
        assert!(
            !event_log
                .recent_events(10)
                .iter()
                .any(|event| event.event == crate::gateway::event_log::EventKind::AutoDeregister)
        );
    }

    #[tokio::test]
    async fn unreachable_probe_records_a_reason_operators_can_read() {
        // #4209: a dead endpoint used to show up only as a `live=1 / ready=0`
        // counter with `readiness: null`. The reason now lands in the instance
        // diagnostics that `GET /v1/readyz` and `GET /v1/instances` render.
        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let entry = ServiceEntry::new("blender", "127.0.0.1", port);
        let instance_id = entry.instance_id;
        registry.register(entry).unwrap();

        let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
        let handle = spawn_health_check_task(
            registry.clone(),
            reqwest::Client::new(),
            Arc::new(crate::gateway::event_log::EventLog::new()),
            diagnostics.clone(),
            HealthCheckConfig {
                own_host: "127.0.0.1".into(),
                own_port: 9766,
                health_check_interval_secs: 1,
                health_check_failures: 99,
                buddy: BuddyClient::noop(),
                #[cfg(feature = "prometheus")]
                metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
            },
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let snapshot = loop {
            if let Some(diag) = diagnostics.get(&instance_id)
                && diag.probe_failure.is_some()
            {
                break diag;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the health loop never recorded a probe failure reason"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        handle.abort();

        let failure = snapshot.probe_failure.expect("checked above");
        assert_eq!(failure.kind, "unreachable");
        assert_eq!(
            failure.probed_url,
            format!("http://127.0.0.1:{port}/v1/readyz"),
            "the reason must name the URL the gateway actually probed"
        );
        assert!(
            snapshot.readiness.is_none(),
            "a failed probe must not leave a stale green report behind"
        );
    }

    #[tokio::test]
    async fn transport_failures_mark_unreachable_without_deregistering_live_owner() {
        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let entry = ServiceEntry::new("houdini", "127.0.0.1", 9);
        let key = entry.key();
        {
            let reg = &registry;
            reg.register(entry).unwrap();
        }

        let handle = spawn_health_check_task(
            registry.clone(),
            reqwest::Client::new(),
            Arc::new(crate::gateway::event_log::EventLog::new()),
            Arc::new(InstanceDiagnosticsStore::new()),
            HealthCheckConfig {
                own_host: "127.0.0.1".into(),
                own_port: 9765,
                health_check_interval_secs: 1,
                health_check_failures: 1,
                buddy: BuddyClient::noop(),
                #[cfg(feature = "prometheus")]
                metrics: Arc::new(crate::gateway::event_log::GatewayMetrics::new()),
            },
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        loop {
            let row = registry.get(&key);
            if row
                .as_ref()
                .is_some_and(|row| row.status == ServiceStatus::Unreachable)
            {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(1100)).await;
        handle.abort();

        let row = registry.get(&key);
        assert!(
            row.is_some(),
            "transport failures must not erase a live-owned row"
        );
        assert_eq!(row.unwrap().status, ServiceStatus::Unreachable);
    }

    #[test]
    fn probe_urls_rank_advertised_endpoints_above_host_port() {
        // #4209: capability indexing resolves through `discovery_mcp_url` and
        // dispatch through `mcp_url`, so the probe has to try both before it
        // trusts the raw `host:port` fields.
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", 65531);
        entry.metadata.insert(
            crate::gateway::http_registration::DISCOVERY_MCP_URL_METADATA_KEY.into(),
            "http://127.0.0.1:6001/mcp".into(),
        );
        entry.metadata.insert(
            crate::gateway::http_registration::MCP_URL_METADATA_KEY.into(),
            "http://127.0.0.1:6002/mcp".into(),
        );
        assert_eq!(
            probe_urls_for_entry(&entry),
            vec![
                "http://127.0.0.1:6001/mcp".to_string(),
                "http://127.0.0.1:6002/mcp".to_string(),
                "http://127.0.0.1:65531/mcp".to_string(),
            ]
        );

        // A plain FileRegistry row advertises nothing: one candidate only, so
        // the common path still costs a single request.
        let plain = ServiceEntry::new("blender", "127.0.0.1", 6003);
        assert_eq!(
            probe_urls_for_entry(&plain),
            vec!["http://127.0.0.1:6003/mcp".to_string()]
        );

        // A dispatch-only sidecar advertises no discovery endpoint at all.
        let mut sidecar = ServiceEntry::new("3dsmax", "127.0.0.1", 6004);
        sidecar.metadata.insert(
            crate::gateway::http_registration::ROLE_METADATA_KEY.into(),
            crate::gateway::http_registration::ROLE_PER_DCC_SIDECAR.into(),
        );
        sidecar.metadata.insert(
            crate::gateway::http_registration::MCP_URL_METADATA_KEY.into(),
            "http://127.0.0.1:6005/mcp".into(),
        );
        assert_eq!(
            probe_urls_for_entry(&sidecar),
            vec![
                "http://127.0.0.1:6005/mcp".to_string(),
                "http://127.0.0.1:6004/mcp".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn probe_reaches_an_advertised_endpoint_that_raw_host_port_misses() {
        // #4209: the row's `host:port` describes where it came from, not where
        // it listens. Probing the raw fields kept HTTP/relay/mDNS rows and
        // IPv6 binds pinned at not-ready while dispatch reached them fine.
        // A pre-#4209 gateway probes the dead raw port and stays not-ready.
        let live_port = spawn_probe_backend(true).await;
        let stale_port = dead_port().await;
        assert_ne!(live_port, stale_port);

        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", stale_port);
        entry.metadata.insert(
            crate::gateway::http_registration::MCP_URL_METADATA_KEY.into(),
            format!("http://127.0.0.1:{live_port}/mcp"),
        );
        let instance_id = entry.instance_id;
        registry.register(entry).unwrap();

        let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
        let handle = spawn_health_loop(registry, diagnostics.clone(), 9767, 1);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let snapshot = loop {
            if let Some(diag) = diagnostics.get(&instance_id)
                && diag.readiness.is_some()
            {
                break diag;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the health loop never probed the advertised endpoint"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        handle.abort();

        assert!(snapshot.readiness.unwrap().is_ready());
        assert!(
            snapshot.probe_failure.is_none(),
            "a reachable advertised endpoint must not report a probe failure"
        );
    }

    #[tokio::test]
    async fn unreachable_probe_names_every_candidate_endpoint_it_tried() {
        // #4209: when no candidate answers, the reason has to list them all —
        // the advertised one dispatch would use and the raw fallback alike.
        // The advertised endpoint answers 404 instead of refusing connections,
        // so the walk never waits on a transport timeout.
        let advertised_port = spawn_no_readiness_backend().await;
        let dead = dead_port().await;
        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let mut entry = ServiceEntry::new("nuke", "127.0.0.1", dead);
        entry.metadata.insert(
            crate::gateway::http_registration::MCP_URL_METADATA_KEY.into(),
            format!("http://127.0.0.1:{advertised_port}/mcp"),
        );
        let instance_id = entry.instance_id;
        registry.register(entry).unwrap();

        let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
        let handle = spawn_health_loop(registry, diagnostics.clone(), 9769, 1);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let snapshot = loop {
            if let Some(diag) = diagnostics.get(&instance_id)
                && diag.probe_failure.is_some()
            {
                break diag;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the health loop never recorded a probe failure reason"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        handle.abort();

        let failure = snapshot.probe_failure.expect("checked above");
        assert_eq!(
            failure.probed_url,
            format!("http://127.0.0.1:{advertised_port}/v1/readyz"),
            "the reason must start from the advertised endpoint dispatch uses"
        );
        assert!(
            failure
                .message
                .contains("1 other candidate endpoint(s) also unreachable")
                && failure
                    .message
                    .contains(&format!("http://127.0.0.1:{dead}/mcp")),
            "the reason must name the raw fallback that was also tried: {}",
            failure.message
        );
    }

    #[tokio::test]
    async fn legacy_health_fallback_clears_a_stale_probe_failure() {
        // #4209: a pre-#660 backend answers `GET /health` but has no
        // `/v1/readyz` report. The probe comes back Ready with no report, so
        // nothing replaced the failure an earlier round recorded and
        // `GET /v1/readyz` kept calling a healthy instance "unreachable".
        let port = spawn_probe_backend(false).await;

        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let entry = ServiceEntry::new("houdini", "127.0.0.1", port);
        let instance_id = entry.instance_id;
        registry.register(entry).unwrap();

        let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
        diagnostics.record_probe_failure(
            instance_id,
            crate::gateway::backend_client::probe::ProbeFailure {
                kind: "unreachable".into(),
                message: "GET http://127.0.0.1:9/v1/readyz failed: connection refused".into(),
                probed_url: "http://127.0.0.1:9/v1/readyz".into(),
            },
        );
        assert!(
            diagnostics
                .get(&instance_id)
                .unwrap()
                .probe_failure
                .is_some()
        );

        let handle = spawn_health_loop(registry, diagnostics.clone(), 9768, 1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if diagnostics
                .get(&instance_id)
                .is_some_and(|diag| diag.probe_failure.is_none())
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "a green legacy /health probe left the stale failure in place"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        handle.abort();
    }

    #[tokio::test]
    async fn legacy_health_fallback_drops_a_stale_readiness_report() {
        // #4209: the same branch must not keep a readiness report from an
        // earlier epoch. Stamping `probed_at_unix_secs` on it presented stale
        // bits as "just probed" for a backend that no longer exposes any
        // readiness surface.
        let port = spawn_probe_backend(false).await;

        let dir = tempdir().unwrap();
        let registry = Arc::new(FileRegistry::new(dir.path()).unwrap());
        let entry = ServiceEntry::new("houdini", "127.0.0.1", port);
        let instance_id = entry.instance_id;
        registry.register(entry).unwrap();

        let diagnostics = Arc::new(InstanceDiagnosticsStore::new());
        diagnostics.record_readiness(
            instance_id,
            dcc_mcp_skill_rest::ReadinessReport {
                process: true,
                dcc: true,
                skill_catalog: true,
                dispatcher: true,
                host_execution_bridge: true,
                main_thread_executor: true,
            },
        );
        assert!(diagnostics.get(&instance_id).unwrap().readiness.is_some());

        let handle = spawn_health_loop(registry, diagnostics.clone(), 9770, 1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let snapshot = loop {
            if let Some(diag) = diagnostics.get(&instance_id)
                && diag.readiness.is_none()
            {
                break diag;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "a green legacy /health probe left a stale readiness report in place"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        handle.abort();

        assert!(
            snapshot.probe_failure.is_none(),
            "a successful legacy probe must not invent a failure"
        );
        assert!(
            snapshot.probed_at_unix_secs.is_some(),
            "the row must still record when it was last probed"
        );
    }
}

#[cfg(test)]
#[path = "health_scaling_tests.rs"]
mod scaling_tests;
