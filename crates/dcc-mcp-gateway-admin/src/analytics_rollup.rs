//! Rollup-backed analytics projections preserving parity with raw audit analytics.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_mcp_db::{DailyRollupRow, HourlyRollupRow};
use serde_json::{Value, json};

use crate::analytics::{
    TopEntry, analytics_range_duration, format_2dp, format_day, format_day_ms, hour_from_ms,
    weekday_from_ms,
};

#[derive(Default)]
struct DailyMerge {
    calls_total: u64,
    calls_failed: u64,
    tokens_input: u64,
    tokens_output: u64,
    tokens_response_original: u64,
    tokens_response_returned: u64,
    tokens_saved: u64,
    llm_total: u64,
    duration_ms_sum: u64,
    duration_ms_max: u64,
}

fn merge_daily_rows(rows: &[DailyRollupRow]) -> Vec<(String, DailyMerge)> {
    let mut by_day: HashMap<String, DailyMerge> = HashMap::new();
    for row in rows {
        let acc = by_day.entry(row.bucket_date.clone()).or_default();
        acc.calls_total += row.calls_total;
        acc.calls_failed += row.calls_failed;
        acc.tokens_input += row.tokens_input;
        acc.tokens_output += row.tokens_output;
        acc.tokens_response_original += row.tokens_response_original;
        acc.tokens_response_returned += row.tokens_response_returned;
        acc.tokens_saved += row.tokens_saved;
        acc.llm_total += row.llm_total_tokens;
        acc.duration_ms_sum += row.duration_ms_sum;
        acc.duration_ms_max = acc.duration_ms_max.max(row.duration_ms_max);
    }
    let mut out: Vec<_> = by_day.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn compute_top_tools_from_hourly(hourly: &[HourlyRollupRow], top_n: usize) -> Vec<TopEntry> {
    let mut tools: HashMap<&str, (u64, u64, u64)> = HashMap::new();
    for row in hourly {
        let entry = tools.entry(row.tool_name.as_str()).or_insert((0, 0, 0));
        entry.0 += row.calls_total;
        entry.1 += row.calls_failed;
        entry.2 += row.duration_ms_sum;
    }
    let mut entries: Vec<TopEntry> = tools
        .into_iter()
        .map(|(name, (calls, failures, duration_sum))| TopEntry {
            name: name.to_string(),
            calls,
            failures,
            success_rate_pct: if calls > 0 {
                (calls - failures) as f64 / calls as f64 * 100.0
            } else {
                100.0
            },
            avg_duration_ms: if calls > 0 {
                duration_sum as f64 / calls as f64
            } else {
                0.0
            },
        })
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.calls));
    entries.truncate(top_n);
    entries
}

/// Build overview payload directly from pre-aggregated daily/hourly rollup tables.
#[must_use]
pub fn analytics_overview_from_rollups(
    daily: &[DailyRollupRow],
    hourly: &[HourlyRollupRow],
    unique_instances: u64,
    unique_agents: u64,
    range: &str,
    now: SystemTime,
) -> Value {
    let merged = merge_daily_rows(daily);
    let total_calls: u64 = merged.iter().map(|(_, d)| d.calls_total).sum();
    let total_failed: u64 = merged.iter().map(|(_, d)| d.calls_failed).sum();
    let total_input: u64 = merged.iter().map(|(_, d)| d.tokens_input).sum();
    let total_output: u64 = merged.iter().map(|(_, d)| d.tokens_output).sum();
    let total_response_original: u64 = merged.iter().map(|(_, d)| d.tokens_response_original).sum();
    let total_response_returned: u64 = merged.iter().map(|(_, d)| d.tokens_response_returned).sum();
    let total_saved: u64 = merged.iter().map(|(_, d)| d.tokens_saved).sum();
    let total_llm: u64 = merged.iter().map(|(_, d)| d.llm_total).sum();
    let total_duration_ms: u64 = merged.iter().map(|(_, d)| d.duration_ms_sum).sum();
    let period_start = now
        .checked_sub(analytics_range_duration(range))
        .map(|cutoff| {
            format_day_ms(
                cutoff
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            )
        })
        .unwrap_or_default();

    json!({
        "range": range,
        "data_source": "rollup",
        "period_start": period_start,
        "period_end": format_day(now),
        "kpi": {
            "calls_total": total_calls,
            "calls_failed": total_failed,
            "failure_rate_pct": format_2dp(if total_calls > 0 { total_failed as f64 / total_calls as f64 * 100.0 } else { 0.0 }),
            "success_rate_pct": format_2dp(if total_calls > 0 { (total_calls - total_failed) as f64 / total_calls as f64 * 100.0 } else { 100.0 }),
            "tokens_input_total": total_input,
            "tokens_output_total": total_output,
            "tokens_response_original": total_response_original,
            "tokens_response_returned": total_response_returned,
            "tokens_response_saved": total_saved,
            "tokens_total": total_input + total_output,
            "llm_tokens_total": total_llm,
            "avg_duration_ms": format!("{:.1}", if total_calls > 0 { total_duration_ms as f64 / total_calls as f64 } else { 0.0 }),
            "avg_tokens_per_call": format!("{:.1}", if total_calls > 0 { (total_input + total_output) as f64 / total_calls as f64 } else { 0.0 }),
            "unique_instances": unique_instances,
            "unique_agents": unique_agents,
        },
        "top_tools": compute_top_tools_from_hourly(hourly, 10),
        "daily_series": merged.iter().map(|(date, d)| json!({
            "date": date,
            "dcc_type": "all",
            "calls": d.calls_total,
            "failures": d.calls_failed,
            "tokens_input": d.tokens_input,
            "tokens_output": d.tokens_output,
            "avg_duration_ms": format!("{:.1}", if d.calls_total > 0 { d.duration_ms_sum as f64 / d.calls_total as f64 } else { 0.0 }),
            "max_duration_ms": d.duration_ms_max,
        })).collect::<Vec<_>>(),
    })
}

/// Build daily time-series response directly from `metrics_rollup_daily` rows.
#[must_use]
pub fn analytics_timeseries_from_daily_rollups(rows: &[DailyRollupRow], range: &str) -> Value {
    let merged = merge_daily_rows(rows);
    let series: Vec<Value> = merged
        .iter()
        .map(|(date, d)| {
            json!({
                "date": date,
                "calls": d.calls_total,
                "failures": d.calls_failed,
                "tokens_input": d.tokens_input,
                "tokens_output": d.tokens_output,
                "avg_duration_ms": format!("{:.1}", if d.calls_total > 0 { d.duration_ms_sum as f64 / d.calls_total as f64 } else { 0.0 }),
                "max_duration_ms": d.duration_ms_max,
            })
        })
        .collect();
    json!({
        "range": range,
        "granularity": "day",
        "data_source": "rollup",
        "series": series,
    })
}

/// Build hourly time-series response directly from `metrics_rollup_hourly` rows.
#[must_use]
pub fn analytics_timeseries_from_hourly_rollups(rows: &[HourlyRollupRow], range: &str) -> Value {
    let mut grouped: HashMap<(String, u32, String), DailyMerge> = HashMap::new();
    for row in rows {
        let date = format_day_ms(row.bucket_start_ms.max(0) as u64);
        let hour = hour_from_ms(row.bucket_start_ms);
        let acc = grouped
            .entry((date, hour, row.dcc_type.clone()))
            .or_default();
        acc.calls_total += row.calls_total;
        acc.calls_failed += row.calls_failed;
        acc.tokens_input += row.tokens_input;
        acc.tokens_output += row.tokens_output;
        acc.duration_ms_sum += row.duration_ms_sum;
        acc.duration_ms_max = acc.duration_ms_max.max(row.duration_ms_max);
    }
    let mut series: Vec<Value> = grouped
        .into_iter()
        .map(|((date, hour, dcc_type), acc)| {
            json!({
                "date": date,
                "hour": hour,
                "dcc_type": dcc_type,
                "calls": acc.calls_total,
                "failures": acc.calls_failed,
                "tokens_input": acc.tokens_input,
                "tokens_output": acc.tokens_output,
                "avg_duration_ms": format!("{:.1}", if acc.calls_total > 0 { acc.duration_ms_sum as f64 / acc.calls_total as f64 } else { 0.0 }),
                "max_duration_ms": acc.duration_ms_max,
            })
        })
        .collect();
    series.sort_by_key(|row| {
        format!(
            "{}|{:02}|{}",
            row["date"].as_str().unwrap_or(""),
            row["hour"].as_u64().unwrap_or(0),
            row["dcc_type"].as_str().unwrap_or("")
        )
    });
    json!({
        "range": range,
        "granularity": "hour",
        "data_source": "rollup",
        "series": series,
    })
}

#[derive(Default)]
struct HeatmapAcc {
    calls: u64,
    failures: u64,
    duration_ms_sum: u64,
    tokens_total: u64,
    llm_tokens_total: u64,
    tokens_saved: u64,
}

/// Build weekday-by-hour heatmap response directly from `metrics_rollup_hourly` rows.
#[must_use]
pub fn analytics_heatmap_from_hourly_rollups(rows: &[HourlyRollupRow], range: &str) -> Value {
    let mut cells: HashMap<(u32, u32), HeatmapAcc> = HashMap::new();
    for row in rows {
        let weekday = weekday_from_ms(row.bucket_start_ms);
        let hour = hour_from_ms(row.bucket_start_ms);
        let cell = cells.entry((weekday, hour)).or_default();
        cell.calls += row.calls_total;
        cell.failures += row.calls_failed;
        cell.duration_ms_sum += row.duration_ms_sum;
        cell.tokens_saved += row.tokens_saved;
        cell.llm_tokens_total += row.llm_total_tokens;
        let payload_tokens = row.tokens_input + row.tokens_output;
        cell.tokens_total += if payload_tokens > 0 {
            payload_tokens
        } else {
            row.llm_total_tokens
        };
    }
    let mut sorted: Vec<((u32, u32), HeatmapAcc)> = cells.into_iter().collect();
    sorted.sort_by_key(|((weekday, hour), _)| (*weekday, *hour));
    let heatmap: Vec<Value> = sorted
        .into_iter()
        .map(|((weekday, hour), cell)| {
            json!({
                "weekday": weekday,
                "hour": hour,
                "calls": cell.calls,
                "failures": cell.failures,
                "avg_duration_ms": if cell.calls > 0 { cell.duration_ms_sum as f64 / cell.calls as f64 } else { 0.0 },
                "tokens_total": cell.tokens_total,
                "llm_tokens_total": cell.llm_tokens_total,
                "tokens_saved": cell.tokens_saved,
            })
        })
        .collect();
    json!({
        "range": range,
        "data_source": "rollup",
        "heatmap": heatmap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rollup_projections_match_multi_dcc_kpi_and_series_contracts() {
        let ts_ms = 1_767_225_600_000_i64; // 2026-01-01T00:00:00Z (Thursday, hour 0)
        let now = UNIX_EPOCH + Duration::from_millis(ts_ms as u64);
        let daily = vec![
            DailyRollupRow {
                bucket_date: "2026-01-01".into(),
                dcc_type: "maya".into(),
                calls_total: 2,
                calls_success: 2,
                calls_failed: 0,
                duration_ms_sum: 30,
                duration_ms_min: 10,
                duration_ms_max: 20,
                tokens_input: 16,
                tokens_output: 80,
                tokens_response_original: 200,
                tokens_response_returned: 80,
                tokens_saved: 120,
                llm_prompt_tokens: 100,
                llm_completion_tokens: 20,
                llm_total_tokens: 120,
            },
            DailyRollupRow {
                bucket_date: "2026-01-01".into(),
                dcc_type: "photoshop".into(),
                calls_total: 1,
                calls_success: 0,
                calls_failed: 1,
                duration_ms_sum: 45,
                duration_ms_min: 45,
                duration_ms_max: 45,
                tokens_input: 12,
                tokens_output: 40,
                tokens_response_original: 100,
                tokens_response_returned: 40,
                tokens_saved: 60,
                llm_prompt_tokens: 50,
                llm_completion_tokens: 10,
                llm_total_tokens: 60,
            },
        ];
        let hourly = vec![
            HourlyRollupRow {
                bucket_start_ms: ts_ms,
                dcc_type: "maya".into(),
                tool_name: "create_sphere".into(),
                calls_total: 2,
                calls_success: 2,
                calls_failed: 0,
                duration_ms_sum: 30,
                duration_ms_min: 10,
                duration_ms_max: 20,
                tokens_input: 16,
                tokens_output: 80,
                tokens_response_original: 200,
                tokens_response_returned: 80,
                tokens_saved: 120,
                llm_prompt_tokens: 100,
                llm_completion_tokens: 20,
                llm_total_tokens: 120,
            },
            HourlyRollupRow {
                bucket_start_ms: ts_ms,
                dcc_type: "photoshop".into(),
                tool_name: "apply_filter".into(),
                calls_total: 1,
                calls_success: 0,
                calls_failed: 1,
                duration_ms_sum: 45,
                duration_ms_min: 45,
                duration_ms_max: 45,
                tokens_input: 12,
                tokens_output: 40,
                tokens_response_original: 100,
                tokens_response_returned: 40,
                tokens_saved: 60,
                llm_prompt_tokens: 50,
                llm_completion_tokens: 10,
                llm_total_tokens: 60,
            },
        ];

        let overview = analytics_overview_from_rollups(&daily, &hourly, 2, 1, "7d", now);
        assert_eq!(overview["data_source"], "rollup");
        assert_eq!(overview["kpi"]["calls_total"], 3);
        assert_eq!(overview["kpi"]["calls_failed"], 1);
        assert_eq!(overview["kpi"]["tokens_total"], 148);
        assert_eq!(overview["kpi"]["tokens_response_saved"], 180);
        assert_eq!(overview["kpi"]["unique_instances"], 2);
        assert_eq!(overview["top_tools"][0]["name"], "create_sphere");

        let heatmap = analytics_heatmap_from_hourly_rollups(&hourly, "7d");
        assert_eq!(heatmap["heatmap"][0]["calls"], 3);
        assert_eq!(heatmap["heatmap"][0]["tokens_total"], 148);
        assert_eq!(heatmap["heatmap"][0]["tokens_saved"], 180);

        let ts_day = analytics_timeseries_from_daily_rollups(&daily, "7d");
        assert_eq!(ts_day["series"][0]["calls"], 3);
        assert_eq!(ts_day["series"][0]["max_duration_ms"], 45);
    }
}
