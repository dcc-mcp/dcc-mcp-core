#![cfg(feature = "prometheus")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dcc_mcp_telemetry::{PrometheusExporter, ToolRecorder};

#[test]
fn concurrent_workers_and_prometheus_scrape_stress() {
    let recorder = ToolRecorder::new("stress-test");
    let exporter = Arc::new(PrometheusExporter::new().with_recorder(recorder.clone()));
    let done = Arc::new(AtomicBool::new(false));

    let actions = [
        ("maya__create_sphere", "maya"),
        ("blender__export_fbx", "blender"),
        ("unreal__build_lighting", "unreal"),
    ];
    let per_thread_iters = 600usize;
    let num_workers = 8usize;

    let scraper_exp = Arc::clone(&exporter);
    let scraper_done = Arc::clone(&done);
    let scraper = std::thread::spawn(move || {
        let mut scrapes = 0usize;
        while !scraper_done.load(Ordering::Acquire) {
            let body = scraper_exp
                .render()
                .expect("prometheus render must succeed");
            assert!(!body.is_empty());
            scrapes += 1;
        }
        // Final scrape after workers complete.
        let final_body = scraper_exp.render().expect("final render must succeed");
        (scrapes, final_body)
    });

    let mut workers = Vec::with_capacity(num_workers);
    for tid in 0..num_workers {
        let rec = recorder.clone();
        workers.push(std::thread::spawn(move || {
            for i in 0..per_thread_iters {
                let (action, dcc) = actions[(tid + i) % actions.len()];
                let guard = rec.start(action, dcc);
                guard.finish((tid + i) % 10 != 0);
            }
        }));
    }

    for w in workers {
        w.join().expect("worker thread panicked");
    }
    done.store(true, Ordering::Release);
    let (scrapes, final_body) = scraper.join().expect("scraper thread panicked");
    assert!(scrapes >= 1);

    let all = recorder.all_metrics();
    assert_eq!(all.len(), actions.len());
    let total_invocations: u64 = all.iter().map(|m| m.invocation_count).sum();
    assert_eq!(total_invocations, (num_workers * per_thread_iters) as u64);

    for m in &all {
        assert_eq!(m.invocation_count, m.success_count + m.failure_count);
        assert!(
            m.invocation_count > 1024,
            "expected >1024 samples for {}",
            m.action_name
        );
        assert!(m.avg_duration_ms.is_finite() && m.avg_duration_ms >= 0.0);
        assert!(m.p95_duration_ms.is_finite() && m.p95_duration_ms <= m.p99_duration_ms);
        assert!(
            final_body.contains(&m.action_name),
            "expected {} in prometheus output",
            m.action_name
        );
    }

    // Verify action_counts agrees with all_metrics totals.
    let counts = recorder.action_counts();
    let counts_total: u64 = counts.iter().map(|c| c.invocation_count).sum();
    assert_eq!(counts_total, total_invocations);
}

#[test]
fn concurrent_scrapers_reconcile_recorder_exactly_once() {
    // Regression: two simultaneous scrapes must not both observe the same
    // un-reconciled counter and each add the delta. Record calls BEFORE the
    // exporter is attached so every scrape has reconciliation work to do.
    const SUCCESS: u64 = 7;
    const FAILURE: u64 = 3;
    const TOOL: &str = "dual_scraper__tool";

    let recorder = ToolRecorder::new("dual-scraper-test");
    for _ in 0..SUCCESS {
        recorder.start(TOOL, "maya").finish(true);
    }
    for _ in 0..FAILURE {
        recorder.start(TOOL, "maya").finish(false);
    }
    let exporter = Arc::new(PrometheusExporter::new().with_recorder(recorder.clone()));

    // Barrier makes both scrapers hit reconciliation at the same instant.
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let mut scrapers = Vec::new();
    for _ in 0..2 {
        let exp = Arc::clone(&exporter);
        let bar = Arc::clone(&barrier);
        scrapers.push(std::thread::spawn(move || {
            bar.wait();
            exp.render().expect("render must succeed")
        }));
    }
    for s in scrapers {
        s.join().expect("scraper thread panicked");
    }

    // Final render must report exactly the recorder's counts — not doubled.
    let body = exporter.render().expect("final render must succeed");
    assert!(
        body.contains(&format!(
            "dcc_mcp_tool_calls_total{{status=\"success\",tool=\"{TOOL}\"}} {SUCCESS}"
        )),
        "success counter was double-incremented or lost:\n{body}"
    );
    assert!(
        body.contains(&format!(
            "dcc_mcp_tool_calls_total{{status=\"error\",tool=\"{TOOL}\"}} {FAILURE}"
        )),
        "error counter was double-incremented or lost:\n{body}"
    );
}
