//! Task-chain gate: a separate acceptance from retrieval hit rate.
//!
//! Retrieval can find the right skill and still fail to load, describe, or
//! call it. This gate runs the full chain for the fixture set in both
//! discovery paths and checks the hard contracts from the merged audit lanes.

use dcc_mcp_skills_bench::task_chain::{Condition, Metric, Route, gate_passes, run_all};

#[test]
fn every_discovery_route_passes_the_task_chain_gate() {
    let report = run_all();
    assert!(
        gate_passes(&report),
        "task-chain gate failed; groups: {:?}",
        report.groups.keys().collect::<Vec<_>>()
    );
}

#[test]
fn clean_groups_meet_every_threshold() {
    let report = run_all();
    for route in Route::ALL {
        let group = report
            .groups
            .get(&format!("{}/clean", route.label()))
            .unwrap_or_else(|| panic!("missing clean group for {}", route.label()));
        assert_eq!(
            group.task_success_rate,
            Metric::Value(1.0),
            "{} task success",
            route.label()
        );
        assert_eq!(
            group.wrong_route_rate,
            Metric::Value(0.0),
            "{} wrong route",
            route.label()
        );
        assert_eq!(
            group.final_output_valid_rate,
            Metric::Value(1.0),
            "{} final output",
            route.label()
        );
    }
}

#[test]
fn borrowed_builtin_stays_callable_after_reload() {
    let report = run_all();
    let builtin_runs: Vec<_> = report
        .runs
        .iter()
        .filter(|run| run.condition == Condition::BorrowedBuiltin)
        .collect();
    assert_eq!(builtin_runs.len(), Route::ALL.len());
    for run in builtin_runs {
        assert_eq!(
            run.reload_survives,
            Some(true),
            "{} under {}: reload lost the inline handler",
            run.fixture,
            run.route.label()
        );
    }
}

#[test]
fn report_distinguishes_measured_from_not_measured() {
    let report = run_all();
    assert!(!report.not_measured.is_empty());
    assert!(
        report
            .not_measured
            .values()
            .all(|reason| !reason.trim().is_empty())
    );
    for group in report.groups.values() {
        assert!(matches!(
            group.cold_start_p50_ms,
            Metric::Value(_) | Metric::NotMeasured
        ));
    }
}
