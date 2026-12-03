//! Skills benchmark CLI (PIP-3408, PIP-3703).

use std::path::PathBuf;

use dcc_mcp_skills_bench::corpus::{SCALE_300, SCALE_1000};
use dcc_mcp_skills_bench::{Corpus, adapters, context, recall, run, seeds, task_chain, trend};

fn main() {
    let Some(command) = std::env::args().nth(1) else {
        eprintln!(
            "usage: skills-bench <report [--json] [--output <path>] \
             [--trend-history <path>] [--trend-report <path>] [--trend-alerts <path>]|\
             task-chain [--output <path>] [--baseline <path>] [--markdown <path>]|\
             regenerate-seeds|harvest-adapters>"
        );
        std::process::exit(2);
    };

    match command.as_str() {
        "regenerate-seeds" => regenerate_seeds(),
        "harvest-adapters" => harvest_adapters(),
        "report" => report(),
        "task-chain" => task_chain(),
        other => {
            eprintln!(
                "unknown command {other}; expected `report`, `task-chain`, `regenerate-seeds` or `harvest-adapters`"
            );
            std::process::exit(2);
        }
    }
}

/// Re-harvest the pinned adapter repositories into the committed snapshot.
///
/// Needs network and `git`; nothing in the benchmark itself does.
fn harvest_adapters() {
    let root = seeds::workspace_root()
        .join("target")
        .join("adapter-harvest");
    if let Err(error) = std::fs::create_dir_all(&root) {
        eprintln!("failed to create {}: {error}", root.display());
        std::process::exit(1);
    }
    let sources = adapters::adapter_sources();
    for source in &sources {
        println!("fetching {} at {}", source.repo, source.commit);
        if let Err(error) = adapters::checkout(source, &root) {
            eprintln!("failed to check out {}: {error}", source.repo);
            std::process::exit(1);
        }
    }
    let set = adapters::build_adapter_set(&root, &sources);
    match adapters::write_committed(&set) {
        Ok(()) => println!(
            "wrote {} adapter seeds from {} repositories to {}",
            set.skills.len(),
            set.sources.len(),
            adapters::adapters_path().display()
        ),
        Err(error) => {
            eprintln!("failed to write adapter seeds: {error}");
            std::process::exit(1);
        }
    }
    let coverage = recall::RecallCoverage::measure(&set.skills);
    println!(
        "recall-context coverage: {:.1}% of field slots, {:.1}% of skills carry a block",
        coverage.field_coverage() * 100.0,
        coverage.context_coverage() * 100.0
    );
}

/// Run the real task-chain fixtures and emit their evidence.
///
/// This is deliberately a separate command from `report`: retrieval hit rate
/// passing must never be read as task-chain acceptance. The two reports are
/// consumed by different gates in `skills-bench.yml`.
fn task_chain() {
    let args: Vec<String> = std::env::args().collect();
    let output = flag_value(&args, "--output");
    let baseline_path = flag_value(&args, "--baseline");
    let markdown_path = flag_value(&args, "--markdown");

    let report = task_chain::run_all();
    let report = match baseline_path {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(baseline) => task_chain::with_baseline(report, &baseline),
                Err(error) => {
                    eprintln!("failed to parse baseline {}: {error}", path.display());
                    std::process::exit(2);
                }
            },
            Err(error) => {
                eprintln!("failed to read baseline {}: {error}", path.display());
                std::process::exit(2);
            }
        },
        None => report,
    };

    let markdown = task_chain::render_markdown(&report);
    if let Some(path) = &markdown_path {
        if let Err(error) = write_text(path, &markdown) {
            eprintln!(
                "failed to write task-chain markdown {}: {error}",
                path.display()
            );
            std::process::exit(1);
        }
    } else {
        print!("{markdown}");
    }

    if let Some(path) = &output {
        let text = serde_json::to_string_pretty(&report).expect("report is serialisable");
        if let Err(error) = write_text(path, &format!("{text}\n")) {
            eprintln!(
                "failed to write task-chain JSON {}: {error}",
                path.display()
            );
            std::process::exit(1);
        }
    }

    if !task_chain::gate_passes(&report) {
        eprintln!("task-chain gate FAILED");
        std::process::exit(1);
    }
}

fn regenerate_seeds() {
    let set = seeds::build_seed_set(&seeds::workspace_root());
    match seeds::write_committed(&set) {
        Ok(()) => println!(
            "wrote {} seeds to {}",
            set.skills.len(),
            seeds::seeds_path().display()
        ),
        Err(error) => {
            eprintln!("failed to write seeds: {error}");
            std::process::exit(1);
        }
    }
}

/// Look up a `--flag <value>` pair, so flag order does not matter.
fn flag_value(args: &[String], name: &str) -> Option<PathBuf> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| PathBuf::from(&pair[1]))
}

/// Write `text` to `path`.
///
/// Callers decide what a failed write means: the `report` command treats its
/// derived artifacts as non-fatal, while `task-chain` must not report success
/// when its evidence artifact could not be written — CI publishes the gates
/// from that file.
fn write_text(path: &PathBuf, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

fn report() {
    let args: Vec<String> = std::env::args().collect();
    let json = args.iter().any(|arg| arg == "--json");
    // `--output <path>` always writes JSON, whatever the console format is.
    let output = flag_value(&args, "--output");
    let history_path = flag_value(&args, "--trend-history");
    let trend_report_path = flag_value(&args, "--trend-report");
    let alerts_path = flag_value(&args, "--trend-alerts");

    let seeds = seeds::all_seeds();
    let coverage = recall::RecallCoverage::measure(&seeds);

    let corpus_300 = Corpus::build(SCALE_300);
    let corpus_1000 = Corpus::build(SCALE_1000);
    let evaluations = vec![run::evaluate(&corpus_300), run::evaluate(&corpus_1000)];
    let curve = context::scan();

    // The trend point is recorded against the gated 300-skill corpus: that is
    // the only scale the latency baseline is tracked at, because a baseline
    // over the 1000-skill corpus would measure filler vocabulary.
    let mut history = history_path
        .as_ref()
        .map(|path| (path, trend::TrendHistory::load(path)));

    let trend_report = match &mut history {
        Some((path, history)) => {
            let point = trend::TrendPoint::record(&corpus_300, &evaluations, &curve);
            let report = trend::compare(history, &point);

            // Rendered before the point is pushed, so "recent runs" reads as a
            // list of predecessors with the current run on top, rather than
            // showing the current run twice.
            if let Some(report_path) = &trend_report_path {
                let text = trend::render_trend_markdown(history, &point, &report);
                if let Err(error) = write_text(report_path, &text) {
                    eprintln!(
                        "failed to write trend report {}: {error}",
                        report_path.display()
                    );
                }
                if !json {
                    println!("{text}");
                }
            }

            history.push(point);
            if let Some(error_path) = history.save(path).err() {
                eprintln!(
                    "failed to write the trend history to {}: {error_path}",
                    path.display()
                );
            }
            Some(report)
        }
        None => None,
    };

    if let Some(path) = &output {
        let text =
            serde_json::to_string_pretty(&dcc_mcp_skills_bench::report::render_json_with_trend(
                &evaluations,
                &curve,
                &coverage,
                trend_report.as_ref(),
            ))
            .expect("report is serialisable");
        if let Err(error) = write_text(path, &format!("{text}\n")) {
            eprintln!("failed to write report {}: {error}", path.display());
        }
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&dcc_mcp_skills_bench::report::render_json_with_trend(
                &evaluations,
                &curve,
                &coverage,
                trend_report.as_ref(),
            ))
            .expect("report is serialisable")
        );
    } else {
        print!(
            "{}",
            dcc_mcp_skills_bench::report::render_text(&evaluations, &curve, &coverage)
        );
    }

    // Alerts are surfaced, never enforced. `::warning` puts them in the GitHub
    // job UI where a human will see them; the exit code below stays reserved
    // for the hit-rate gate, which is the only gate this crate has.
    if let Some(report) = &trend_report {
        for alert in &report.alerts {
            let ratio = alert.ratio.unwrap_or(0.0) * 100.0;
            let baseline = alert
                .baseline_p95_us
                .map_or_else(|| "none".to_string(), |us| format!("{us}us"));
            eprintln!(
                "::warning::skills benchmark latency regression in {}: p95 {}us vs \
                 rolling median {} ({:+.1}%, alert at {:+.0}%)",
                alert.group,
                alert.current_p95_us,
                baseline,
                ratio,
                trend::LATENCY_REGRESSION_RATIO * 100.0
            );
        }
        if let Some(path) = &alerts_path {
            let text = serde_json::to_string_pretty(&trend::render_alerts_json(report))
                .expect("alerts are serialisable");
            if let Err(error) = write_text(path, &format!("{text}\n")) {
                eprintln!("failed to write alerts {}: {error}", path.display());
            }
        }
    }

    if !dcc_mcp_skills_bench::report::gate_passes(
        evaluations[0]
            .gate_group()
            .expect("the gated group is always measured"),
    ) {
        eprintln!("hit-rate gate FAILED");
        std::process::exit(1);
    }
}
