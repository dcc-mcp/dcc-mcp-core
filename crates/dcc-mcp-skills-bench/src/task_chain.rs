//! Real task-chain fixtures for the skill audit.
//!
//! Retrieval hit rate answers "can the right skill be found". It says nothing
//! about whether an agent can then *load* it, *describe* its tools, and *call*
//! them. This module runs that whole chain against the production
//! `SkillCatalog` / `ToolRegistry` / `ToolDispatcher`, with a deterministic
//! in-process executor instead of a licensed DCC host.
//!
//! Three contracts from the merged audit lanes are exercised directly:
//!
//! * `verification` follows up with the qualified `verification__image_stats`
//!   action, not a bare `image_stats`;
//! * `marketplace-create-extension` validates through lint, not through a
//!   non-existent `validate_skill_dir` MCP action;
//! * an inline builtin (`dcc_diagnostics__audit_log`) survives skill
//!   load → unload → reload without becoming visible-but-uncallable.
//!
//! Anything that needs real hardware or a running service stays
//! [`Metric::NotMeasured`] rather than being guessed. Retrieval passing never
//! substitutes for this module's gate: [`gate_passes`] is a separate check.
//!
//! # What is measured
//!
//! Every fixture runs under both the `dcc`-filtered and unfiltered discovery
//! paths, and in a clean and a hard-negative (near-name twin) condition. Each
//! run records task success, calls per task, false rejects, wrong routes,
//! recovery calls, final-output validity, context tokens, cold-start latency,
//! and first-callable-tool latency.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dcc_mcp_actions::{ToolDispatcher, ToolMeta, ToolRegistry};
use dcc_mcp_models::{NextTools, SkillMetadata, ToolDeclaration};
use dcc_mcp_skills::SkillCatalog;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::metrics::{Latency, estimate_tokens};
use crate::run::TOP_K;

/// Schema of the task-chain report. Bump when a field is added or renamed.
pub const TASK_CHAIN_SCHEMA_VERSION: u32 = 1;

/// Stable id for the audit baseline this report is compared against.
pub const TASK_CHAIN_BASELINE_ID: &str = "skill-audit-task-chain-v1";

/// Minimum task success rate on clean fixtures, in both discovery paths.
pub const MIN_CLEAN_TASK_SUCCESS: f64 = 1.0;
/// Maximum wrong-route rate on clean fixtures, in both discovery paths.
pub const MAX_CLEAN_WRONG_ROUTE: f64 = 0.0;
/// Minimum share of successful tasks whose final output was valid.
pub const MIN_FINAL_OUTPUT_VALID: f64 = 1.0;

/// A number, or an explicit "not measured" marker.
///
/// Serialising a missing value as `null` would let a reader mistake "we did
/// not run this" for "the measurement was zero". The string marker keeps the
/// two states distinct in the JSON report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Metric {
    /// A measured value.
    Value(f64),
    /// No measurement was taken for this run.
    NotMeasured,
}

impl Metric {
    /// Build a metric from an optional measurement.
    #[must_use]
    pub fn of(value: Option<f64>) -> Self {
        value.map_or(Self::NotMeasured, Self::Value)
    }

    /// The value when measured.
    #[must_use]
    pub fn as_f64(self) -> Option<f64> {
        match self {
            Self::Value(value) => Some(value),
            Self::NotMeasured => None,
        }
    }
}

impl Serialize for Metric {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Value(value) => serializer.serialize_f64(*value),
            Self::NotMeasured => serializer.serialize_str("not_measured"),
        }
    }
}

impl<'de> Deserialize<'de> for Metric {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value.as_f64() {
            Some(number) => Ok(Self::Value(number)),
            None if value.as_str() == Some("not_measured") => Ok(Self::NotMeasured),
            None => Err(serde::de::Error::custom(
                "expected a number or \"not_measured\"",
            )),
        }
    }
}

/// Discovery condition a fixture is exercised under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// `search_skills(.., dcc = Some(..))` — the per-host shard.
    DccFiltered,
    /// `search_skills(.., dcc = None)` — the full catalogue.
    Unfiltered,
}

impl Route {
    /// Stable report label, matching the retrieval benchmark's filter names.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::DccFiltered => "dcc_filtered",
            Self::Unfiltered => "unfiltered",
        }
    }

    /// Both routes, in report order.
    pub const ALL: [Route; 2] = [Self::DccFiltered, Self::Unfiltered];
}

/// Fixture shape: clean discovery, a near-name competitor, or a borrowed
/// inline builtin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// Only the target skill is in the catalogue.
    Clean,
    /// A near-name skill with the same search vocabulary competes.
    HardNegative,
    /// The first action already has an inline handler in the dispatcher.
    BorrowedBuiltin,
}

impl Condition {
    /// Stable report label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::HardNegative => "hard_negative",
            Self::BorrowedBuiltin => "borrowed_builtin",
        }
    }
}

/// One end-to-end task fixture.
#[derive(Debug, Clone, Copy)]
pub struct TaskFixture {
    /// Stable identifier, used as the report key.
    pub id: &'static str,
    /// Natural-language discovery query an agent would type.
    pub query: &'static str,
    /// Skill the query is expected to find.
    pub target: &'static str,
    /// DCC shard the target belongs to.
    pub dcc: &'static str,
    /// Canonical action names, in execution order.
    pub chain: &'static [&'static str],
    /// Special runtime shape this fixture exercises.
    pub condition: Condition,
}

/// The fixtures, derived from the merged skill contracts.
pub const FIXTURES: [TaskFixture; 3] = [
    TaskFixture {
        id: "verification-follow-up",
        query: "verify a render capture and compute image stats for the scene spec",
        target: "verification",
        dcc: "python",
        chain: &[
            "verification__capture_review_views",
            "verification__image_stats",
        ],
        condition: Condition::Clean,
    },
    TaskFixture {
        id: "marketplace-create-validate",
        query: "scaffold and validate an extension package for the marketplace",
        target: "marketplace-create-extension",
        dcc: "python",
        chain: &["marketplace_create_extension__create"],
        condition: Condition::Clean,
    },
    TaskFixture {
        id: "diagnostics-inline-borrow",
        query: "audit diagnostic tool health and metrics for the session",
        target: "dcc-diagnostics",
        dcc: "python",
        chain: &["dcc_diagnostics__audit_log"],
        condition: Condition::BorrowedBuiltin,
    },
];

/// Everything the fixture needs to run against the production catalog.
struct Harness {
    catalog: SkillCatalog,
    dispatcher: Arc<ToolDispatcher>,
    registry: Arc<ToolRegistry>,
}

/// A deterministic in-process tool script stand-in.
///
/// No Python is spawned: the returned `ok` value is derived from the action
/// name so a wrong-route call is visible in the final-output check.
fn executor(
    _script: String,
    _params: Value,
    context: dcc_mcp_skills::catalog::execute::ScriptExecutionContext,
) -> Result<Value, String> {
    Ok(json!({
        "ok": format!("{}:ok", context.action_name),
        "action": context.action_name,
        "owner": "executor",
    }))
}

/// Build a harness for one fixture and one condition.
fn harness(fixture: &TaskFixture, hard: bool) -> Harness {
    let registry = Arc::new(ToolRegistry::new());
    let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
    let catalog = SkillCatalog::new_with_dispatcher(registry.clone(), dispatcher.clone());
    catalog.set_in_process_executor(executor);

    // The builtin borrow case: register metadata owned by nobody and an
    // inline handler, exactly as `register_diagnostic_mcp_tools` does.
    if fixture.condition == Condition::BorrowedBuiltin {
        let action = fixture.chain[0];
        registry.register_action(ToolMeta {
            name: action.to_string(),
            description: "inline builtin".to_string(),
            source_file: Some(String::new()),
            skill_name: None,
            ..Default::default()
        });
        let builtin_action = action.to_string();
        dispatcher.register_handler(action, move |_| {
            Ok(json!({
                "ok": format!("{builtin_action}:ok"),
                "action": builtin_action,
                "owner": "builtin",
            }))
        });
    }

    let tools: Vec<ToolDeclaration> = fixture
        .chain
        .iter()
        .enumerate()
        .map(|(index, action)| ToolDeclaration {
            name: (*action).to_string(),
            description: format!("Step {} of {}", index + 1, fixture.id),
            source_file: format!("scripts/{action}.py"),
            next_tools: NextTools {
                on_success: fixture
                    .chain
                    .get(index + 1)
                    .map(|next| vec![(*next).to_string()])
                    .unwrap_or_default(),
                ..Default::default()
            },
            ..Default::default()
        })
        .collect();

    let skill = SkillMetadata {
        name: fixture.target.to_string(),
        description: format!("{} task fixture: {}", fixture.target, fixture.query),
        search_hint: fixture.query.to_string(),
        dcc: fixture.dcc.to_string(),
        tools,
        skill_path: format!("fixture://{}", fixture.target),
        ..Default::default()
    };
    catalog.add_skill(skill);

    if hard {
        // Same indexed vocabulary, a name that contains the target as its
        // prefix, and a different callable action. A discovery mistake here
        // is a wrong route, not a failed tool.
        let twin = SkillMetadata {
            name: format!("{}-lite", fixture.target),
            description: format!("{} task fixture: {}", fixture.target, fixture.query),
            search_hint: fixture.query.to_string(),
            dcc: fixture.dcc.to_string(),
            tools: vec![ToolDeclaration {
                name: "twin__probe".to_string(),
                source_file: "scripts/probe.py".to_string(),
                ..Default::default()
            }],
            skill_path: "fixture://twin".to_string(),
            ..Default::default()
        };
        catalog.add_skill(twin);
    }

    Harness {
        catalog,
        dispatcher,
        registry,
    }
}

/// Outcome of one fixture run.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TaskRun {
    /// Fixture identifier.
    pub fixture: String,
    /// Discovery route.
    pub route: Route,
    /// Catalogue condition.
    pub condition: Condition,
    /// Whether the task reached a valid final output.
    pub success: bool,
    /// Whether the target was absent from the first result page.
    pub false_reject: bool,
    /// Whether a skill other than the target was loaded.
    pub wrong_route: bool,
    /// Whether describing the loaded actions found every registered tool.
    pub describe_valid: bool,
    /// Whether the final output carried the expected marker.
    pub final_output_valid: bool,
    /// Whether an inline builtin stayed callable across unload/reload.
    pub reload_survives: Option<bool>,
    /// Total API calls in the chain, including recovery calls.
    pub calls: usize,
    /// Calls spent recovering from a wrong route or a failed tool call.
    pub recovery_calls: usize,
    /// Estimated tokens in the first discovery page.
    pub context_tokens: usize,
    /// Time to the first search on the fresh catalogue.
    pub cold_start: Duration,
    /// Time from chain start to the first successful tool call.
    pub first_callable: Option<Duration>,
}

/// Run one fixture under one route and catalogue condition.
fn run_fixture(fixture: &TaskFixture, route: Route, hard: bool) -> TaskRun {
    let harness = harness(fixture, hard);
    let dcc = match route {
        Route::DccFiltered => Some(fixture.dcc),
        Route::Unfiltered => None,
    };
    let started = Instant::now();

    let hits = harness
        .catalog
        .search_skills(Some(fixture.query), &[], dcc, None, Some(TOP_K));
    let cold_start = started.elapsed();
    let context_tokens = estimate_tokens(serde_json::to_string(&hits).map_or(0, |text| text.len()));
    let false_reject = !hits.iter().any(|hit| hit.name == fixture.target);
    let mut calls = 1usize;
    let mut recovery_calls = 0usize;

    // An agent follows discovery: load the top hit, not a name it already
    // knows. A near-name twin that outranks the target is a wrong route.
    let mut loaded = hits.first().map_or(String::new(), |hit| hit.name.clone());
    if loaded != fixture.target {
        recovery_calls += 1; // the corrective re-search below
        let expanded = format!("{} {}", fixture.query, fixture.chain[0]);
        let retry = harness
            .catalog
            .search_skills(Some(&expanded), &[], dcc, None, Some(TOP_K));
        calls += 1;
        loaded = retry.first().map_or(String::new(), |hit| hit.name.clone());
    }
    if loaded != fixture.target {
        recovery_calls += 1; // a wrong route needed operator correction
    }

    let load_result = harness.catalog.load_skill(&loaded);
    calls += 1;
    let wrong_route = loaded != fixture.target || load_result.is_err();

    // describe: the declared tool must be present, enabled, and owned by the
    // loaded skill (or, for the builtin case, by nobody).
    let detail = harness.catalog.get_skill_info(&loaded);
    calls += 1;
    let mut describe_valid = !wrong_route && detail.is_some();
    if let Some(detail) = &detail {
        for action in fixture.chain {
            let registered = harness.registry.get_action(action, None);
            if !detail.registered_tools.iter().any(|name| name == action)
                && registered
                    .as_ref()
                    .and_then(|meta| meta.skill_name.as_deref())
                    != Some(fixture.target)
            {
                // A borrowed builtin is intentionally not in registered_tools.
                if fixture.condition != Condition::BorrowedBuiltin {
                    describe_valid = false;
                }
            }
            if registered.is_none_or(|meta| !meta.enabled) {
                describe_valid = false;
            }
            calls += 1;
        }
    }

    let mut first_callable: Option<Duration> = None;
    let mut final_output_valid = false;
    if !wrong_route {
        for (index, action) in fixture.chain.iter().enumerate() {
            let result = harness.dispatcher.dispatch(action, json!({}), None);
            calls += 1;
            let valid = result.is_ok_and(|dispatched| {
                dispatched.output.get("ok").and_then(Value::as_str)
                    == Some(format!("{action}:ok").as_str())
            });
            if !valid {
                // Recovery: reload the skill and retry once. The load/unload
                // lifecycle is the contract the second lane fixed.
                recovery_calls += 3;
                let _ = harness.catalog.unload_skill(&loaded);
                let _ = harness.catalog.load_skill(&loaded);
                let _retry = harness.dispatcher.dispatch(action, json!({}), None);
                calls += 1;
            }
            if first_callable.is_none() && valid {
                first_callable = Some(started.elapsed());
            }
            if index + 1 == fixture.chain.len() {
                final_output_valid = valid;
            }
        }
    }

    // The builtin borrow is only proven by an unload/reload cycle: the
    // handler must still belong to the builtin and still answer calls.
    let reload_survives = if fixture.condition == Condition::BorrowedBuiltin && !wrong_route {
        let action = fixture.chain[0];
        let _ = harness.catalog.unload_skill(&loaded);
        calls += 1;
        let _ = harness.catalog.load_skill(&loaded);
        calls += 1;
        let result = harness.dispatcher.dispatch(action, json!({}), None);
        calls += 1;
        let survives = result.is_ok_and(|dispatched| {
            dispatched.output.get("owner").and_then(Value::as_str) == Some("builtin")
                && dispatched.output.get("ok").and_then(Value::as_str)
                    == Some(format!("{action}:ok").as_str())
        });
        if !survives {
            final_output_valid = false;
        }
        Some(survives)
    } else {
        None
    };

    TaskRun {
        fixture: fixture.id.to_string(),
        route,
        condition: if hard {
            Condition::HardNegative
        } else {
            fixture.condition
        },
        success: describe_valid && final_output_valid && reload_survives != Some(false),
        false_reject,
        wrong_route,
        describe_valid,
        final_output_valid,
        reload_survives,
        calls,
        recovery_calls,
        context_tokens,
        cold_start,
        first_callable,
    }
}

/// Aggregate metrics for one `{route}/{condition}` group.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TaskGroupReport {
    /// Fixture runs in the group.
    pub runs: usize,
    /// Share of runs that reached a valid final output.
    pub task_success_rate: Metric,
    /// Share of runs where the target was missing from the first page.
    pub false_reject_rate: Metric,
    /// Share of runs that loaded a different skill.
    pub wrong_route_rate: Metric,
    /// Mean API calls per task.
    pub calls_per_task: Metric,
    /// Mean recovery calls per task.
    pub recovery_calls_per_task: Metric,
    /// Share of successful runs with a valid final output.
    pub final_output_valid_rate: Metric,
    /// Estimated context tokens of the first discovery page.
    pub context_tokens: Metric,
    /// Median first-search latency in milliseconds.
    pub cold_start_p50_ms: Metric,
    /// 95th-percentile first-search latency in milliseconds.
    pub cold_start_p95_ms: Metric,
    /// Median first-callable-tool latency in milliseconds.
    pub first_callable_p50_ms: Metric,
    /// 95th-percentile first-callable-tool latency in milliseconds.
    pub first_callable_p95_ms: Metric,
}

fn rate(hits: usize, total: usize) -> Metric {
    Metric::of((total > 0).then(|| hits as f64 / total as f64))
}

fn mean(values: impl Iterator<Item = f64>) -> Metric {
    let collected: Vec<f64> = values.collect();
    Metric::of(
        (!collected.is_empty()).then(|| collected.iter().sum::<f64>() / collected.len() as f64),
    )
}

fn millis(latency: Duration) -> f64 {
    latency.as_secs_f64() * 1000.0
}

fn ms_percentiles(samples: &[Duration]) -> (Metric, Metric) {
    if samples.is_empty() {
        return (Metric::NotMeasured, Metric::NotMeasured);
    }
    let latency = Latency::from_samples(samples.to_vec());
    (
        Metric::Value(millis(latency.p50)),
        Metric::Value(millis(latency.p95)),
    )
}

fn aggregate(runs: &[TaskRun]) -> TaskGroupReport {
    let total = runs.len();
    let successes: Vec<&TaskRun> = runs.iter().filter(|run| run.success).collect();
    let (cold_p50, cold_p95) =
        ms_percentiles(&runs.iter().map(|run| run.cold_start).collect::<Vec<_>>());
    let callable_samples: Vec<Duration> =
        runs.iter().filter_map(|run| run.first_callable).collect();
    let (callable_p50, callable_p95) = ms_percentiles(&callable_samples);
    TaskGroupReport {
        runs: total,
        task_success_rate: rate(successes.len(), total),
        false_reject_rate: rate(runs.iter().filter(|run| run.false_reject).count(), total),
        wrong_route_rate: rate(runs.iter().filter(|run| run.wrong_route).count(), total),
        calls_per_task: mean(runs.iter().map(|run| run.calls as f64)),
        recovery_calls_per_task: mean(runs.iter().map(|run| run.recovery_calls as f64)),
        final_output_valid_rate: rate(
            successes
                .iter()
                .filter(|run| run.final_output_valid)
                .count(),
            successes.len(),
        ),
        context_tokens: mean(runs.iter().map(|run| run.context_tokens as f64)),
        cold_start_p50_ms: cold_p50,
        cold_start_p95_ms: cold_p95,
        first_callable_p50_ms: callable_p50,
        first_callable_p95_ms: callable_p95,
    }
}

/// A before/after pair for one metric.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MetricDelta {
    /// Value from the baseline report.
    pub before: Metric,
    /// Value from this run.
    pub after: Metric,
    /// `after - before` when both were measured.
    pub delta: Metric,
}

fn delta(before: &Metric, after: &Metric) -> Metric {
    match (before.as_f64(), after.as_f64()) {
        (Some(before), Some(after)) => Metric::Value(after - before),
        _ => Metric::NotMeasured,
    }
}

/// Before/after comparison against a previously saved task-chain report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TaskChainComparison {
    /// Baseline identifier from the comparison file.
    pub baseline_id: String,
    /// Per-group, per-metric changes.
    pub groups: BTreeMap<String, BTreeMap<String, MetricDelta>>,
}

/// The complete task-chain report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TaskChainReport {
    /// [`TASK_CHAIN_SCHEMA_VERSION`].
    pub schema: u32,
    /// [`TASK_CHAIN_BASELINE_ID`].
    pub baseline_id: &'static str,
    /// Number of fixture runs behind this report.
    pub fixture_runs: usize,
    /// Aggregates keyed by `{route}/{condition}`.
    pub groups: BTreeMap<String, TaskGroupReport>,
    /// Every individual run, so a surprising aggregate can be traced.
    pub runs: Vec<TaskRun>,
    /// Metrics this harness deliberately does not measure, with reasons.
    pub not_measured: BTreeMap<String, String>,
    /// Gate thresholds, carried in the report so CI and readers agree.
    pub thresholds: TaskThresholds,
    /// Before/after comparison when a baseline was supplied.
    pub before_after: Option<TaskChainComparison>,
}

/// Gate thresholds, serialised alongside the report.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct TaskThresholds {
    /// Minimum success rate on clean fixtures.
    pub min_clean_task_success: f64,
    /// Maximum wrong-route rate on clean fixtures.
    pub max_clean_wrong_route: f64,
    /// Minimum final-output validity among successful tasks.
    pub min_final_output_valid: f64,
}

/// Run every fixture under every route and both catalogue conditions.
#[must_use]
pub fn run_all() -> TaskChainReport {
    let mut runs = Vec::new();
    for fixture in FIXTURES {
        for route in Route::ALL {
            runs.push(run_fixture(&fixture, route, false));
            runs.push(run_fixture(&fixture, route, true));
        }
    }

    let mut groups = BTreeMap::new();
    for route in Route::ALL {
        for condition in [
            Condition::Clean,
            Condition::HardNegative,
            Condition::BorrowedBuiltin,
        ] {
            let selected: Vec<TaskRun> = runs
                .iter()
                .filter(|run| run.route == route && run.condition == condition)
                .cloned()
                .collect();
            if !selected.is_empty() {
                groups.insert(
                    format!("{}/{}", route.label(), condition.label()),
                    aggregate(&selected),
                );
            }
        }
    }

    let mut not_measured = BTreeMap::new();
    not_measured.insert(
        "real_host_cold_start_ms".to_string(),
        "Requires a licensed DCC host; this harness measures the in-process catalog only."
            .to_string(),
    );
    not_measured.insert(
        "gateway_rest_round_trip_ms".to_string(),
        "Requires a running gateway; the in-process dispatcher exercises the same call path without HTTP.".to_string(),
    );
    not_measured.insert(
        "desktop_automation_success_rate".to_string(),
        "Requires a desktop session and a DCC-CUA provider; no host is attached.".to_string(),
    );
    not_measured.insert(
        "licensed_host_acceptance".to_string(),
        "Not a host acceptance run; see the production acceptance matrix.".to_string(),
    );

    TaskChainReport {
        schema: TASK_CHAIN_SCHEMA_VERSION,
        baseline_id: TASK_CHAIN_BASELINE_ID,
        fixture_runs: runs.len(),
        groups,
        runs,
        not_measured,
        thresholds: TaskThresholds {
            min_clean_task_success: MIN_CLEAN_TASK_SUCCESS,
            max_clean_wrong_route: MAX_CLEAN_WRONG_ROUTE,
            min_final_output_valid: MIN_FINAL_OUTPUT_VALID,
        },
        before_after: None,
    }
}

/// Attach a before/after comparison loaded from a saved report.
#[must_use]
pub fn with_baseline(mut report: TaskChainReport, baseline: &Value) -> TaskChainReport {
    let baseline_id = baseline
        .get("baseline_id")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let mut groups = BTreeMap::new();
    if let Some(before_groups) = baseline.get("groups").and_then(Value::as_object) {
        for (name, after) in &report.groups {
            let Some(before) = before_groups.get(name) else {
                continue;
            };
            let Ok(after_json) = serde_json::to_value(after) else {
                continue;
            };
            let mut changes = BTreeMap::new();
            if let (Some(before_obj), Some(after_obj)) =
                (before.as_object(), after_json.as_object())
            {
                for (metric, before_value) in before_obj {
                    let Some(after_value) = after_obj.get(metric) else {
                        continue;
                    };
                    let Ok(before_metric) = serde_json::from_value::<Metric>(before_value.clone())
                    else {
                        continue;
                    };
                    let Ok(after_metric) = serde_json::from_value::<Metric>(after_value.clone())
                    else {
                        continue;
                    };
                    changes.insert(
                        metric.clone(),
                        MetricDelta {
                            before: before_metric,
                            delta: delta(&before_metric, &after_metric),
                            after: after_metric,
                        },
                    );
                }
            }
            if !changes.is_empty() {
                groups.insert(name.clone(), changes);
            }
        }
    }
    report.before_after = Some(TaskChainComparison {
        baseline_id,
        groups,
    });
    report
}

/// Whether a report clears the task-chain gates.
///
/// Only clean fixtures are gated. Hard-negative and builtin-borrow runs are
/// reported because their near-name twin and inline handler are deliberate
/// stress shapes, not a discovery contract every catalogue must satisfy.
#[must_use]
pub fn gate_passes(report: &TaskChainReport) -> bool {
    Route::ALL.iter().all(|route| {
        let Some(group) = report.groups.get(&format!("{}/clean", route.label())) else {
            return false;
        };
        group.task_success_rate.as_f64().unwrap_or(0.0) >= MIN_CLEAN_TASK_SUCCESS
            && group.wrong_route_rate.as_f64().unwrap_or(1.0) <= MAX_CLEAN_WRONG_ROUTE
            && group.final_output_valid_rate.as_f64().unwrap_or(0.0) >= MIN_FINAL_OUTPUT_VALID
    })
}

/// Render the task-chain report as a compact Markdown table for CI summaries.
#[must_use]
pub fn render_markdown(report: &TaskChainReport) -> String {
    let mut out = String::new();
    out.push_str("## Task-chain evidence\n\n");
    out.push_str(&format!(
        "{} fixture runs, schema {}, verdict **{}**.\n\n",
        report.fixture_runs,
        report.schema,
        if gate_passes(report) { "PASS" } else { "FAIL" }
    ));
    out.push_str("| group | success | false reject | wrong route | calls/task | recovery/task | valid output | context tokens | cold p50 ms | first tool p50 ms |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for (name, group) in &report.groups {
        out.push_str(&format!(
            "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            show(group.task_success_rate),
            show(group.false_reject_rate),
            show(group.wrong_route_rate),
            show(group.calls_per_task),
            show(group.recovery_calls_per_task),
            show(group.final_output_valid_rate),
            show(group.context_tokens),
            show(group.cold_start_p50_ms),
            show(group.first_callable_p50_ms),
        ));
    }
    out.push_str(&format!(
        "\nGates: clean success >= {:.0}%, wrong route <= {:.0}%, valid output >= {:.0}%. \
         Retrieval hit rate is a separate gate and does not substitute for these.\n\n",
        MIN_CLEAN_TASK_SUCCESS * 100.0,
        MAX_CLEAN_WRONG_ROUTE * 100.0,
        MIN_FINAL_OUTPUT_VALID * 100.0,
    ));

    if let Some(comparison) = &report.before_after {
        out.push_str(&format!(
            "### Before / after (baseline `{}`)\n\n",
            comparison.baseline_id
        ));
        out.push_str("| group | metric | before | after | delta |\n|---|---|---|---|---|\n");
        for (group, changes) in &comparison.groups {
            for (metric, change) in changes {
                out.push_str(&format!(
                    "| {group} | {metric} | {} | {} | {} |\n",
                    show(change.before),
                    show(change.after),
                    show(change.delta),
                ));
            }
        }
        out.push('\n');
    }

    if !report.not_measured.is_empty() {
        out.push_str("### Not measured here\n\n");
        for (metric, reason) in &report.not_measured {
            out.push_str(&format!("- `{metric}` — {reason}\n"));
        }
    }
    out
}

/// Display a metric in Markdown, preserving the explicit gap marker.
fn show(metric: Metric) -> String {
    match metric {
        Metric::Value(value) => format!("{value:.3}"),
        Metric::NotMeasured => "not_measured".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_serialises_not_measured_explicitly() {
        let text = serde_json::to_string(&Metric::NotMeasured).expect("serialisable");
        assert_eq!(text, "\"not_measured\"");
        let text = serde_json::to_string(&Metric::Value(0.5)).expect("serialisable");
        assert_eq!(text, "0.5");
    }

    #[test]
    fn every_fixture_chain_has_a_canonical_action() {
        for fixture in FIXTURES {
            assert!(!fixture.chain.is_empty(), "{} has no chain", fixture.id);
            for action in fixture.chain {
                assert!(action.contains("__"), "{action} is not qualified");
            }
        }
    }

    #[test]
    fn clean_fixtures_pass_every_gate() {
        let report = run_all();
        for route in Route::ALL {
            let group = report
                .groups
                .get(&format!("{}/clean", route.label()))
                .expect("clean group");
            assert_eq!(group.task_success_rate, Metric::Value(1.0), "{route:?}");
            assert_eq!(group.wrong_route_rate, Metric::Value(0.0), "{route:?}");
            assert_eq!(
                group.final_output_valid_rate,
                Metric::Value(1.0),
                "{route:?}"
            );
        }
        assert!(gate_passes(&report));
    }

    #[test]
    fn builtin_borrow_survives_reload() {
        let report = run_all();
        let runs: Vec<&TaskRun> = report
            .runs
            .iter()
            .filter(|run| run.condition == Condition::BorrowedBuiltin)
            .collect();
        assert_eq!(runs.len(), Route::ALL.len());
        for run in runs {
            assert_eq!(
                run.reload_survives,
                Some(true),
                "{} {:?}",
                run.fixture,
                run.route
            );
            assert!(run.success, "{} {:?}", run.fixture, run.route);
        }
    }

    #[test]
    fn report_distinguishes_routes_and_keeps_hard_negatives() {
        let report = run_all();
        for route in Route::ALL {
            assert!(
                report
                    .groups
                    .contains_key(&format!("{}/hard_negative", route.label()))
            );
        }
        assert!(report.not_measured.contains_key("real_host_cold_start_ms"));
    }

    #[test]
    fn baseline_marks_absent_measurements_as_not_measured() {
        let baseline = json!({
            "baseline_id": "empty",
            "groups": {
                "dcc_filtered/clean": {
                    "task_success_rate": "not_measured",
                    "calls_per_task": "not_measured"
                }
            }
        });
        let report = with_baseline(run_all(), &baseline);
        let comparison = report.before_after.expect("comparison");
        let changes = comparison
            .groups
            .get("dcc_filtered/clean")
            .expect("compared group");
        assert_eq!(changes["task_success_rate"].before, Metric::NotMeasured);
        assert_eq!(changes["task_success_rate"].delta, Metric::NotMeasured);
        assert_eq!(changes["task_success_rate"].after, Metric::Value(1.0));
    }
}
