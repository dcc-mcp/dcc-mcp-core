//! SQLite helpers for `tool_calls` token column migration and hourly/daily rollup tables.

use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};

use crate::domain::gateway_admin_audit::GatewayAdminAuditPersistedJson;
use crate::domain::gateway_admin_rollup::{DailyRollupRow, HourlyRollupRow};

const TOOL_CALLS_TOKEN_COLUMNS: &[&str] = &[
    "input_tokens",
    "output_tokens",
    "saved_tokens",
    "schema_tokens_saved",
    "llm_prompt_tokens",
    "llm_completion_tokens",
    "estimated_cost_micro_usd",
];

const HOUR_MS: i64 = 3_600_000;
const DAY_SECS: i64 = 86_400;

/// Idempotently add token, cost, and schema-savings columns to pre-existing `tool_calls` tables.
pub(super) fn migrate_tool_calls_token_columns(conn: &Connection) {
    let Ok(mut stmt) = conn.prepare("PRAGMA table_info(tool_calls)") else {
        return;
    };
    let existing: HashSet<String> = match stmt.query_map([], |row| row.get::<_, String>(1)) {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => return,
    };
    for col in TOOL_CALLS_TOKEN_COLUMNS {
        if !existing.contains(*col) {
            let sql = format!("ALTER TABLE tool_calls ADD COLUMN {col} INTEGER");
            if let Err(e) = conn.execute_batch(&sql) {
                tracing::debug!(error = %e, column = col, "admin sqlite: add tool_calls column failed");
            }
        }
    }
}

/// Upsert one persisted audit record into both hourly and daily analytics rollup tables.
pub(super) fn upsert_audit_rollups(conn: &Connection, audit: &GatewayAdminAuditPersistedJson) {
    let ts_ms = audit.timestamp_ms.min(i64::MAX as u64) as i64;
    let bucket_start_ms = ts_ms - ts_ms.rem_euclid(HOUR_MS);
    let bucket_date = utc_date_from_ms(ts_ms);
    let dcc_type = audit
        .dcc_type
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("unknown");
    let tool_name = audit.action.as_str();

    let calls_success: i64 = i64::from(audit.success);
    let calls_failed: i64 = i64::from(!audit.success);
    let duration_ms = audit.duration_ms.unwrap_or(0).min(i64::MAX as u64) as i64;

    let original_tokens = json_u64(audit.token_accounting.as_ref(), "original_tokens");
    let returned_tokens = json_u64(audit.token_accounting.as_ref(), "returned_tokens");
    let saved_tokens = json_u64(audit.token_accounting.as_ref(), "saved_tokens");
    let tokens_input = audit.payload_input_tokens.unwrap_or(0).min(i64::MAX as u64) as i64;
    let tokens_output = audit
        .payload_output_tokens
        .unwrap_or(returned_tokens)
        .min(i64::MAX as u64) as i64;
    let llm_prompt =
        json_u64(audit.llm_usage.as_ref(), "prompt_tokens").min(i64::MAX as u64) as i64;
    let llm_completion =
        json_u64(audit.llm_usage.as_ref(), "completion_tokens").min(i64::MAX as u64) as i64;
    let llm_total = json_u64(audit.llm_usage.as_ref(), "total_tokens").min(i64::MAX as u64) as i64;

    if let Err(e) = conn.execute(
        "INSERT INTO metrics_rollup_hourly ( \
           bucket_start_ms, dcc_type, tool_name, calls_total, calls_success, calls_failed, \
           duration_ms_sum, duration_ms_min, duration_ms_max, tokens_input, tokens_output, \
           tokens_response_original, tokens_response_returned, tokens_saved, \
           llm_prompt_tokens, llm_completion_tokens, llm_total_tokens \
         ) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?6, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
         ON CONFLICT(bucket_start_ms, dcc_type, tool_name) DO UPDATE SET \
           calls_total = calls_total + 1, \
           calls_success = calls_success + excluded.calls_success, \
           calls_failed = calls_failed + excluded.calls_failed, \
           duration_ms_sum = duration_ms_sum + excluded.duration_ms_sum, \
           duration_ms_min = MIN(COALESCE(duration_ms_min, excluded.duration_ms_min), excluded.duration_ms_min), \
           duration_ms_max = MAX(duration_ms_max, excluded.duration_ms_max), \
           tokens_input = tokens_input + excluded.tokens_input, \
           tokens_output = tokens_output + excluded.tokens_output, \
           tokens_response_original = tokens_response_original + excluded.tokens_response_original, \
           tokens_response_returned = tokens_response_returned + excluded.tokens_response_returned, \
           tokens_saved = tokens_saved + excluded.tokens_saved, \
           llm_prompt_tokens = llm_prompt_tokens + excluded.llm_prompt_tokens, \
           llm_completion_tokens = llm_completion_tokens + excluded.llm_completion_tokens, \
           llm_total_tokens = llm_total_tokens + excluded.llm_total_tokens",
        params![
            bucket_start_ms,
            dcc_type,
            tool_name,
            calls_success,
            calls_failed,
            duration_ms,
            tokens_input,
            tokens_output,
            original_tokens.min(i64::MAX as u64) as i64,
            returned_tokens.min(i64::MAX as u64) as i64,
            saved_tokens.min(i64::MAX as u64) as i64,
            llm_prompt,
            llm_completion,
            llm_total,
        ],
    ) {
        tracing::debug!(error = %e, "admin sqlite: hourly rollup upsert failed");
    }

    if let Err(e) = conn.execute(
        "INSERT INTO metrics_rollup_daily ( \
           bucket_date, dcc_type, calls_total, calls_success, calls_failed, \
           duration_ms_sum, duration_ms_min, duration_ms_max, tokens_input, tokens_output, \
           tokens_response_original, tokens_response_returned, tokens_saved, \
           llm_prompt_tokens, llm_completion_tokens, llm_total_tokens \
         ) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?5, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
         ON CONFLICT(bucket_date, dcc_type) DO UPDATE SET \
           calls_total = calls_total + 1, \
           calls_success = calls_success + excluded.calls_success, \
           calls_failed = calls_failed + excluded.calls_failed, \
           duration_ms_sum = duration_ms_sum + excluded.duration_ms_sum, \
           duration_ms_min = MIN(COALESCE(duration_ms_min, excluded.duration_ms_min), excluded.duration_ms_min), \
           duration_ms_max = MAX(duration_ms_max, excluded.duration_ms_max), \
           tokens_input = tokens_input + excluded.tokens_input, \
           tokens_output = tokens_output + excluded.tokens_output, \
           tokens_response_original = tokens_response_original + excluded.tokens_response_original, \
           tokens_response_returned = tokens_response_returned + excluded.tokens_response_returned, \
           tokens_saved = tokens_saved + excluded.tokens_saved, \
           llm_prompt_tokens = llm_prompt_tokens + excluded.llm_prompt_tokens, \
           llm_completion_tokens = llm_completion_tokens + excluded.llm_completion_tokens, \
           llm_total_tokens = llm_total_tokens + excluded.llm_total_tokens",
        params![
            bucket_date,
            dcc_type,
            calls_success,
            calls_failed,
            duration_ms,
            tokens_input,
            tokens_output,
            original_tokens.min(i64::MAX as u64) as i64,
            returned_tokens.min(i64::MAX as u64) as i64,
            saved_tokens.min(i64::MAX as u64) as i64,
            llm_prompt,
            llm_completion,
            llm_total,
        ],
    ) {
        tracing::debug!(error = %e, "admin sqlite: daily rollup upsert failed");
    }
}

/// Query hourly rollup rows since `since_ms` (inclusive), ascending by bucket timestamp.
pub(super) fn query_hourly_rollups(conn: &Connection, since_ms: i64) -> Vec<HourlyRollupRow> {
    let mut stmt = match conn.prepare_cached(
        "SELECT bucket_start_ms, dcc_type, tool_name, calls_total, calls_success, calls_failed, \
                duration_ms_sum, COALESCE(duration_ms_min, 0), duration_ms_max, \
                tokens_input, tokens_output, tokens_response_original, tokens_response_returned, \
                tokens_saved, llm_prompt_tokens, llm_completion_tokens, llm_total_tokens \
         FROM metrics_rollup_hourly \
         WHERE bucket_start_ms >= ?1 \
         ORDER BY bucket_start_ms ASC, dcc_type ASC, tool_name ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let Ok(rows) = stmt.query_map(params![since_ms], |row| {
        Ok(HourlyRollupRow {
            bucket_start_ms: row.get(0)?,
            dcc_type: row.get(1)?,
            tool_name: row.get(2)?,
            calls_total: row.get::<_, i64>(3)?.max(0) as u64,
            calls_success: row.get::<_, i64>(4)?.max(0) as u64,
            calls_failed: row.get::<_, i64>(5)?.max(0) as u64,
            duration_ms_sum: row.get::<_, i64>(6)?.max(0) as u64,
            duration_ms_min: row.get::<_, i64>(7)?.max(0) as u64,
            duration_ms_max: row.get::<_, i64>(8)?.max(0) as u64,
            tokens_input: row.get::<_, i64>(9)?.max(0) as u64,
            tokens_output: row.get::<_, i64>(10)?.max(0) as u64,
            tokens_response_original: row.get::<_, i64>(11)?.max(0) as u64,
            tokens_response_returned: row.get::<_, i64>(12)?.max(0) as u64,
            tokens_saved: row.get::<_, i64>(13)?.max(0) as u64,
            llm_prompt_tokens: row.get::<_, i64>(14)?.max(0) as u64,
            llm_completion_tokens: row.get::<_, i64>(15)?.max(0) as u64,
            llm_total_tokens: row.get::<_, i64>(16)?.max(0) as u64,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Query daily rollup rows with `bucket_date >= since_date`, ascending by date.
pub(super) fn query_daily_rollups(conn: &Connection, since_date: &str) -> Vec<DailyRollupRow> {
    let mut stmt = match conn.prepare_cached(
        "SELECT bucket_date, dcc_type, calls_total, calls_success, calls_failed, \
                duration_ms_sum, COALESCE(duration_ms_min, 0), duration_ms_max, \
                tokens_input, tokens_output, tokens_response_original, tokens_response_returned, \
                tokens_saved, llm_prompt_tokens, llm_completion_tokens, llm_total_tokens \
         FROM metrics_rollup_daily \
         WHERE bucket_date >= ?1 \
         ORDER BY bucket_date ASC, dcc_type ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let Ok(rows) = stmt.query_map(params![since_date], |row| {
        Ok(DailyRollupRow {
            bucket_date: row.get(0)?,
            dcc_type: row.get(1)?,
            calls_total: row.get::<_, i64>(2)?.max(0) as u64,
            calls_success: row.get::<_, i64>(3)?.max(0) as u64,
            calls_failed: row.get::<_, i64>(4)?.max(0) as u64,
            duration_ms_sum: row.get::<_, i64>(5)?.max(0) as u64,
            duration_ms_min: row.get::<_, i64>(6)?.max(0) as u64,
            duration_ms_max: row.get::<_, i64>(7)?.max(0) as u64,
            tokens_input: row.get::<_, i64>(8)?.max(0) as u64,
            tokens_output: row.get::<_, i64>(9)?.max(0) as u64,
            tokens_response_original: row.get::<_, i64>(10)?.max(0) as u64,
            tokens_response_returned: row.get::<_, i64>(11)?.max(0) as u64,
            tokens_saved: row.get::<_, i64>(12)?.max(0) as u64,
            llm_prompt_tokens: row.get::<_, i64>(13)?.max(0) as u64,
            llm_completion_tokens: row.get::<_, i64>(14)?.max(0) as u64,
            llm_total_tokens: row.get::<_, i64>(15)?.max(0) as u64,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Scalar count of distinct non-empty `instance_id` and `agent_id` values since `since_ms`.
pub(super) fn count_distinct_audits_meta(conn: &Connection, since_ms: i64) -> (u64, u64) {
    conn.query_row(
        "SELECT \
           COUNT(DISTINCT NULLIF(json_extract(audit_json, '$.instance_id'), '')), \
           COUNT(DISTINCT NULLIF(json_extract(audit_json, '$.agent_id'), '')) \
         FROM audits WHERE ts_ms >= ?1",
        params![since_ms],
        |row| {
            Ok((
                row.get::<_, i64>(0)?.max(0) as u64,
                row.get::<_, i64>(1)?.max(0) as u64,
            ))
        },
    )
    .unwrap_or((0, 0))
}

/// Retain at least 365 days of pre-aggregated rollups so 1y dashboards remain intact.
pub(super) fn prune_old_rollups(conn: &Connection, retention_days: u32) {
    let keep_days = u64::from(retention_days.clamp(365, 3650));
    let cutoff_ms = SystemTime::now()
        .checked_sub(Duration::from_secs(keep_days * 86_400))
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let cutoff_date = utc_date_from_ms(cutoff_ms);
    let _ = conn.execute(
        "DELETE FROM metrics_rollup_hourly WHERE bucket_start_ms < ?1",
        params![cutoff_ms],
    );
    let _ = conn.execute(
        "DELETE FROM metrics_rollup_daily WHERE bucket_date < ?1",
        params![cutoff_date],
    );
}

fn json_u64(val: Option<&serde_json::Value>, key: &str) -> u64 {
    val.and_then(|v| v.get(key))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

pub(super) fn utc_date_from_ms(ts_ms: i64) -> String {
    let days = ts_ms.div_euclid(1000).div_euclid(DAY_SECS);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(mut days: i64) -> (i64, u32, u32) {
    days += 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::gateway_admin_schema::GATEWAY_ADMIN_SQLITE_DDL;
    use serde_json::json;

    #[test]
    fn migrate_legacy_tool_calls_table_adds_token_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tool_calls (
               request_id TEXT PRIMARY KEY NOT NULL,
               session_id TEXT NOT NULL,
               tool_name TEXT NOT NULL,
               started_at_ms INTEGER NOT NULL,
               duration_ms INTEGER NOT NULL,
               success INTEGER NOT NULL
             );",
        )
        .unwrap();
        migrate_tool_calls_token_columns(&conn);
        // Second call must stay idempotent.
        migrate_tool_calls_token_columns(&conn);

        let mut stmt = conn.prepare("PRAGMA table_info(tool_calls)").unwrap();
        let cols: HashSet<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for expected in TOOL_CALLS_TOKEN_COLUMNS {
            assert!(cols.contains(*expected), "missing column {expected}");
        }
    }

    #[test]
    fn upsert_and_query_multi_dcc_rollups() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(GATEWAY_ADMIN_SQLITE_DDL).unwrap();

        let base_ms = 1_767_225_600_000_u64; // 2026-01-01T00:00:00Z
        let maya_audit = GatewayAdminAuditPersistedJson {
            timestamp_ms: base_ms + 1_000,
            request_id: "r-maya-1".into(),
            trace_id: None,
            span_id: None,
            parent_span_id: None,
            method: Some("tools/call".into()),
            instance_id: Some("inst-maya".into()),
            session_id: Some("sess-1".into()),
            transport: Some("rest".into()),
            agent_id: Some("agent-1".into()),
            agent_name: None,
            agent_model: None,
            actor_id: None,
            actor_name: None,
            actor_email_hash: None,
            client_platform: None,
            client_os: None,
            client_host: None,
            auth_subject: None,
            source_ip: None,
            attribution_trust: None,
            parent_request_id: None,
            action: "create_sphere".into(),
            dcc_type: Some("maya".into()),
            success: true,
            error: None,
            duration_ms: Some(15),
            script_execution: None,
            token_accounting: Some(json!({
                "original_tokens": 120,
                "returned_tokens": 50,
                "saved_tokens": 70
            })),
            llm_usage: Some(json!({
                "prompt_tokens": 100,
                "completion_tokens": 20,
                "total_tokens": 120
            })),
            payload_input_tokens: Some(12),
            payload_output_tokens: Some(50),
        };
        let mut blender_audit = maya_audit.clone();
        blender_audit.request_id = "r-blender-1".into();
        blender_audit.dcc_type = Some("blender".into());
        blender_audit.action = "add_mesh".into();
        blender_audit.success = false;
        blender_audit.duration_ms = Some(40);
        blender_audit.payload_input_tokens = Some(10);
        blender_audit.payload_output_tokens = Some(30);

        upsert_audit_rollups(&conn, &maya_audit);
        upsert_audit_rollups(&conn, &blender_audit);

        let hourly = query_hourly_rollups(&conn, 0);
        assert_eq!(hourly.len(), 2);
        let maya_h = hourly.iter().find(|r| r.dcc_type == "maya").unwrap();
        assert_eq!(maya_h.tokens_input, 12);
        assert_eq!(maya_h.tokens_output, 50);
        assert_eq!(maya_h.tokens_saved, 70);
        assert_eq!(maya_h.llm_total_tokens, 120);

        let daily = query_daily_rollups(&conn, "2026-01-01");
        assert_eq!(daily.len(), 2);
        let blender_d = daily.iter().find(|r| r.dcc_type == "blender").unwrap();
        assert_eq!(blender_d.calls_failed, 1);
        assert_eq!(blender_d.duration_ms_max, 40);
    }
}
