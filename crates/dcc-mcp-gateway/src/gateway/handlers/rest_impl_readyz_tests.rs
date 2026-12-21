//! `GET /v1/readyz` — the readiness counters must not stand alone (#4209).

use super::rest_impl_tests::{response_json, test_gateway_state};
use super::*;

#[tokio::test]
async fn gateway_readyz_reports_why_an_instance_is_not_ready() {
    // `live=1 / ready=0` with no per-instance reason forced operators to
    // reverse-engineer the probe. The reason must ride along in the same
    // payload as the counters.
    let gs = test_gateway_state("1.2.3");
    let mut entry = ServiceEntry::new("blender", "127.0.0.1", 18777);
    entry.status = ServiceStatus::Available;
    let instance_id = entry.instance_id;
    {
        let registry = &gs.registry;
        registry.register(entry).unwrap();
    }
    gs.instance_diagnostics.record_probe_failure(
        instance_id,
        crate::gateway::backend_client::probe::ProbeFailure {
            kind: "no-readiness-surface".to_string(),
            message: "http://127.0.0.1:18777/v1/readyz answered HTTP 404".to_string(),
            probed_url: "http://127.0.0.1:18777/v1/readyz".to_string(),
        },
    );

    let (status, body) = response_json(handle_v1_readyz(State(gs)).await.into_response()).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["live_instance_count"], 1);
    assert_eq!(body["ready_instance_count"], 0);
    assert_eq!(body["not_ready_instance_count"], 1);

    let instance = &body["instances"][0];
    assert_eq!(
        instance["probe_failure"]["kind"], "no-readiness-surface",
        "the counter alone is not enough — the reason must be readable: {body:#}"
    );
    assert_eq!(
        instance["probe_failure"]["probed_url"],
        "http://127.0.0.1:18777/v1/readyz"
    );
    assert!(
        instance["probe_failure"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("404")),
        "the message must carry the HTTP status: {body:#}"
    );
}

#[tokio::test]
async fn readyz_dispatch_state_agrees_with_probe_across_failure_and_recovery() {
    // #3119: discovery, diagnostics and tool-dispatch must agree on both
    // transitions. A declared dispatch_status=ready row whose HTTP readiness
    // probe failed must leave the dispatch usable set, then re-enter it when
    // the probe recovers — without any registry mutation.
    use dcc_mcp_skill_rest::ReadinessReport;

    let gs = test_gateway_state("1.2.3");
    let mut entry = ServiceEntry::new("painter", "127.0.0.1", 18778);
    entry.status = ServiceStatus::Available;
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());
    entry
        .metadata
        .insert("mcp_url".into(), "http://127.0.0.1:18778/mcp".into());
    let instance_id = entry.instance_id;
    gs.registry.register(entry).unwrap();

    // Transition 1: registered, process alive, but readiness probe unreachable.
    gs.instance_diagnostics.record_probe_failure(
        instance_id,
        crate::gateway::backend_client::probe::ProbeFailure {
            kind: "unreachable".to_string(),
            message: "GET http://127.0.0.1:18778/v1/readyz failed: connection refused".to_string(),
            probed_url: "http://127.0.0.1:18778/v1/readyz".to_string(),
        },
    );
    let (_, red) = response_json(handle_v1_readyz(State(gs.clone())).await.into_response()).await;
    assert_eq!(red["live_instance_count"], 1);
    // Registration still counts as live; readiness and dispatch do not.
    assert_eq!(red["ready_instance_count"], 0);
    assert_eq!(red["dispatch_ready_instance_count"], 0);
    let row = &red["instances"][0];
    assert_eq!(row["status"], "available");
    assert_eq!(row["dispatch"]["status"], "ready");
    assert_eq!(row["dispatch"]["ready"], false);
    assert_eq!(row["dispatch"]["readiness_status"], "not_ready");
    assert!(row["probe_failure"].is_object());

    // Transition 2: the probe recovers green; dispatch becomes usable again.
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
    let (_, green) = response_json(handle_v1_readyz(State(gs)).await.into_response()).await;
    assert_eq!(green["ready_instance_count"], 1);
    assert_eq!(green["dispatch_ready_instance_count"], 1);
    let row = &green["instances"][0];
    assert_eq!(row["dispatch"]["ready"], true);
    assert_eq!(row["dispatch"]["readiness_status"], "ready");
    assert!(row["probe_failure"].is_null());
}
