//! Dedicated SQLite writer thread with micro-batched transactions and throttled retention pruning.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ToSql, params, params_from_iter};
use serde::Deserialize;

use crate::domain::gateway_admin_audit::GatewayAdminAuditPersistedJson;
use crate::domain::gateway_admin_deregistered::GatewayDeregisteredInstanceJson;
use crate::domain::script_promotion::ScriptPromotionBumpJson;
use crate::infra::feedback_report_sqlite::{insert_feedback_report, prune_feedback_reports};
use crate::infra::gateway_admin_rollup_sqlite::{
    migrate_tool_calls_token_columns, prune_old_rollups, upsert_audit_rollups,
};
use crate::infra::gateway_admin_schema::GATEWAY_ADMIN_SQLITE_DDL;
use crate::infra::script_promotion_sqlite::bump_script_promotion_counter;

const WRITER_BATCH_LIMIT: usize = 128;
const WRITER_BUSY_TIMEOUT_MS: u64 = 5_000;
const PRUNE_INTERVAL: Duration = Duration::from_secs(60);
const MAX_FEEDBACK_FINDINGS_ROWS: i64 = 50_000;

#[derive(Deserialize)]
struct TraceInsertMeta {
    request_id: String,
    started_at: u64,
}

pub(super) enum PersistMsg {
    TraceJson(String),
    AuditJson(String),
    DeregisteredInstanceJson(String),
    AddSkillPath(String),
    DeleteSkillPath(i64),
    DeleteAgentMemory {
        id: Option<i64>,
        layer: Option<String>,
        dcc_name: Option<String>,
        session_id: Option<String>,
        key_prefix: Option<String>,
    },
    /// PIP-2751: Structured tool-call event (JSON-serialized ToolCallEvent).
    ToolCallEventJson(String),
    /// PIP-2751: Session upsert (JSON-serialized Session).
    SessionUpsertJson(String),
    /// PIP-2751: Session lifecycle event (JSON-serialized).
    SessionEventJson(String),
    /// #2253-E1: Agent feedback report (JSON-serialized).
    FeedbackReportJson(String),
    /// #2297-A3: Repeat-counter bump (JSON-serialized ScriptPromotionBumpJson).
    ScriptPromotionBumpJson(String),
    /// A read-after-write barrier for callers that need durable visibility.
    Flush(Sender<()>),
}

pub(super) fn writer_main(path: PathBuf, retention_days: u32, rx: Receiver<PersistMsg>) {
    let Ok(mut conn) = Connection::open(&path) else {
        tracing::error!(path = %path.display(), "admin sqlite writer: failed to open DB");
        return;
    };
    let _ = conn.busy_timeout(Duration::from_millis(WRITER_BUSY_TIMEOUT_MS));
    let _ = conn.execute_batch(GATEWAY_ADMIN_SQLITE_DDL);
    migrate_tool_calls_token_columns(&conn);

    let mut last_prune = Instant::now();
    let mut batch = Vec::with_capacity(WRITER_BATCH_LIMIT);
    let mut acks = Vec::new();

    while let Ok(first) = rx.recv() {
        batch.push(first);
        while batch.len() < WRITER_BATCH_LIMIT {
            match rx.try_recv() {
                Ok(msg) => batch.push(msg),
                Err(_) => break,
            }
        }

        let mut has_writes = false;
        for msg in &batch {
            if !matches!(msg, PersistMsg::Flush(_)) {
                has_writes = true;
                break;
            }
        }

        if has_writes && conn.execute_batch("BEGIN IMMEDIATE").is_ok() {
            for msg in batch.drain(..) {
                match msg {
                    PersistMsg::Flush(ack) => acks.push(ack),
                    other => apply_persist_msg(&mut conn, other),
                }
            }
            if let Err(e) = conn.execute_batch("COMMIT") {
                tracing::debug!(error = %e, "admin sqlite: batch commit failed, rolling back");
                let _ = conn.execute_batch("ROLLBACK");
            }
        } else {
            for msg in batch.drain(..) {
                match msg {
                    PersistMsg::Flush(ack) => acks.push(ack),
                    other => apply_persist_msg(&mut conn, other),
                }
            }
        }

        for ack in acks.drain(..) {
            let _ = ack.send(());
        }

        if last_prune.elapsed() >= PRUNE_INTERVAL {
            prune_old_rows(&mut conn, retention_days);
            last_prune = Instant::now();
        }
    }
    let _ = conn.execute("PRAGMA optimize", []);
}

fn apply_persist_msg(conn: &mut Connection, msg: PersistMsg) {
    match msg {
        PersistMsg::TraceJson(json) => {
            if let Ok(meta) = serde_json::from_str::<TraceInsertMeta>(&json) {
                let ms = meta.started_at.min(i64::MAX as u64) as i64;
                if let Err(e) = conn.execute(
                    "INSERT OR REPLACE INTO traces (request_id, started_ms, trace_json) VALUES (?1, ?2, ?3)",
                    params![meta.request_id, ms, json],
                ) {
                    tracing::debug!(error = %e, request_id = %meta.request_id, "admin sqlite: trace insert failed");
                }
            }
        }
        PersistMsg::AuditJson(json) => {
            if let Ok(p) = serde_json::from_str::<GatewayAdminAuditPersistedJson>(&json) {
                let already_exists = conn
                    .query_row(
                        "SELECT 1 FROM audits WHERE request_id = ?1",
                        params![p.request_id],
                        |_| Ok(()),
                    )
                    .is_ok();
                if let Err(e) = conn.execute(
                    "INSERT OR REPLACE INTO audits (request_id, ts_ms, audit_json) VALUES (?1, ?2, ?3)",
                    params![p.request_id, p.timestamp_ms as i64, json],
                ) {
                    tracing::debug!(error = %e, request_id = %p.request_id, "admin sqlite: audit insert failed");
                } else if !already_exists {
                    upsert_audit_rollups(conn, &p);
                }
            }
        }
        PersistMsg::DeregisteredInstanceJson(json) => {
            if let Ok(p) = serde_json::from_str::<GatewayDeregisteredInstanceJson>(&json) {
                if let Err(e) = conn.execute(
                    "INSERT INTO deregistered_instances (ts_ms, dcc_type, instance_id, reason, entry_json) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        p.timestamp_ms.min(i64::MAX as u64) as i64,
                        p.dcc_type,
                        p.instance_id,
                        p.reason,
                        json,
                    ],
                ) {
                    tracing::debug!(error = %e, "admin sqlite: deregistered instance insert failed");
                } else {
                    prune_deregistered_instances(conn, 100);
                }
            }
        }
        PersistMsg::AddSkillPath(p) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            if let Err(e) = conn.execute(
                "INSERT OR IGNORE INTO skill_paths_custom (path, created_ms) VALUES (?1, ?2)",
                params![p, now],
            ) {
                tracing::debug!(error = %e, path = %p, "admin sqlite: skill path insert failed");
            }
        }
        PersistMsg::DeleteSkillPath(id) => {
            if let Err(e) = conn.execute("DELETE FROM skill_paths_custom WHERE id = ?1", params![id]) {
                tracing::debug!(error = %e, id = id, "admin sqlite: skill path delete failed");
            }
        }
        PersistMsg::DeleteAgentMemory {
            id,
            layer,
            dcc_name,
            session_id,
            key_prefix,
        } => {
            if let Err(e) =
                delete_agent_memory_rows(conn, id, layer, dcc_name, session_id, key_prefix)
            {
                tracing::debug!(error = %e, "admin sqlite: agent memory delete failed");
            }
        }
        PersistMsg::ToolCallEventJson(json) => {
            if let Ok(event) = serde_json::from_str::<dcc_mcp_models::ToolCallEvent>(&json)
                && let Err(e) = conn.execute(
                    "INSERT OR REPLACE INTO tool_calls \
                     (request_id, session_id, parent_request_id, batch_id, tool_name, skill_name, \
                      dcc_type, instance_id, agent_id, transport, via_gateway, started_at_ms, \
                      duration_ms, success, error_message, error_kind, mcp_method, trace_id, span_id, \
                      input_tokens, output_tokens, saved_tokens, schema_tokens_saved, \
                      llm_prompt_tokens, llm_completion_tokens, estimated_cost_micro_usd) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
                    params![
                        event.request_id,
                        event.session_id,
                        event.parent_request_id,
                        event.batch_id,
                        event.tool_name,
                        event.skill_name,
                        event.dcc_type,
                        event.instance_id,
                        event.agent_id,
                        event.transport,
                        event.via_gateway.map(|v| v as i64),
                        event.started_at_ms,
                        event.duration_ms,
                        event.success as i64,
                        event.error_message,
                        event.error_kind,
                        event.mcp_method,
                        event.trace_id,
                        event.span_id,
                        event.input_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                        event.output_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                        event.saved_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                        event.schema_tokens_saved.map(|v| v.min(i64::MAX as u64) as i64),
                        event.llm_prompt_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                        event.llm_completion_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                        event.estimated_cost_micro_usd.map(|v| v.min(i64::MAX as u64) as i64),
                    ],
                )
            {
                tracing::debug!(error = %e, "admin sqlite: tool call event insert failed");
            }
        }
        PersistMsg::SessionUpsertJson(json) => {
            if let Ok(session) = serde_json::from_str::<dcc_mcp_models::Session>(&json) {
                let end_reason_json = session
                    .end_reason
                    .as_ref()
                    .and_then(|r| serde_json::to_string(r).ok());
                if let Err(e) = conn.execute(
                    "INSERT OR REPLACE INTO sessions \
                     (session_id, parent_session_id, dcc_type, instance_id, status, \
                      started_at_ms, last_activity_at_ms, ended_at_ms, end_reason_json, \
                      tool_call_count, error_count, core_version, adapter_version, build_sha) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        session.session_id,
                        session.parent_session_id,
                        session.dcc_type,
                        session.instance_id,
                        serde_json::to_string(&session.status).unwrap_or_default(),
                        session.started_at_ms,
                        session.last_activity_at_ms,
                        session.ended_at_ms,
                        end_reason_json,
                        session.tool_call_count as i64,
                        session.error_count as i64,
                        session.core_version,
                        session.adapter_version,
                        session.build_sha,
                    ],
                ) {
                    tracing::debug!(error = %e, session_id = %session.session_id, "admin sqlite: session upsert failed");
                }
            }
        }
        PersistMsg::FeedbackReportJson(json) => {
            if let Err(e) = insert_feedback_report(conn, &json) {
                tracing::debug!(error = %e, "admin sqlite: feedback report insert failed");
            }
        }
        PersistMsg::SessionEventJson(json) => {
            if let Ok(event) = serde_json::from_str::<serde_json::Value>(&json)
                && let (Some(session_id), Some(event_type), Some(created_at_ms)) = (
                    event
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    event
                        .get("event_type")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    event.get("created_at_ms").and_then(|v| v.as_i64()),
                )
                && let Err(e) = conn.execute(
                    "INSERT INTO session_events (session_id, event_type, event_json, created_at_ms) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![session_id, event_type, json, created_at_ms],
                )
            {
                tracing::debug!(error = %e, "admin sqlite: session event insert failed");
            }
        }
        PersistMsg::ScriptPromotionBumpJson(json) => {
            if let Ok(bump) = serde_json::from_str::<ScriptPromotionBumpJson>(&json)
                && let Err(e) = bump_script_promotion_counter(conn, &bump)
            {
                tracing::debug!(error = %e, "admin sqlite: script promotion bump failed");
            }
        }
        PersistMsg::Flush(ack) => {
            let _ = ack.send(());
        }
    }
}

pub(super) fn prune_old_rows(conn: &mut Connection, retention_days: u32) {
    let days = u64::from(retention_days.clamp(1, 3650));
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(days * 86_400))
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let _ = conn.execute("DELETE FROM traces WHERE started_ms < ?1", params![cutoff]);
    let _ = conn.execute("DELETE FROM audits WHERE ts_ms < ?1", params![cutoff]);
    let _ = conn.execute(
        "DELETE FROM sessions WHERE ended_at_ms IS NOT NULL AND ended_at_ms < ?1",
        params![cutoff],
    );
    let _ = conn.execute(
        "DELETE FROM session_events WHERE created_at_ms < ?1",
        params![cutoff],
    );
    let _ = conn.execute(
        "DELETE FROM tool_calls WHERE started_at_ms < ?1",
        params![cutoff],
    );
    let _ = prune_feedback_reports(conn, cutoff);
    prune_old_rollups(conn, retention_days);

    if let Ok(count) = conn.query_row("SELECT COUNT(*) FROM feedback_findings", [], |r| {
        r.get::<_, i64>(0)
    }) && count > MAX_FEEDBACK_FINDINGS_ROWS
    {
        let _ = conn.execute(
            "DELETE FROM feedback_findings WHERE id NOT IN ( \
             SELECT id FROM feedback_findings ORDER BY last_seen_ms DESC, id DESC LIMIT ?1 )",
            params![MAX_FEEDBACK_FINDINGS_ROWS],
        );
    }
}

fn prune_deregistered_instances(conn: &mut Connection, keep: usize) {
    let keep = keep.max(1) as i64;
    let _ = conn.execute(
        "DELETE FROM deregistered_instances WHERE id NOT IN (
            SELECT id FROM deregistered_instances ORDER BY ts_ms DESC, id DESC LIMIT ?1
        )",
        params![keep],
    );
}

fn delete_agent_memory_rows(
    conn: &mut Connection,
    id: Option<i64>,
    layer: Option<String>,
    dcc_name: Option<String>,
    session_id: Option<String>,
    key_prefix: Option<String>,
) -> rusqlite::Result<usize> {
    if let Some(id) = id {
        return conn.execute("DELETE FROM agent_memory WHERE id = ?1", params![id]);
    }
    let mut sql = String::from("DELETE FROM agent_memory WHERE 1 = 1");
    let mut values: Vec<Box<dyn ToSql>> = Vec::new();
    if let Some(value) = non_empty(layer.as_deref()) {
        sql.push_str(" AND layer = ?");
        values.push(Box::new(value.to_owned()));
    }
    if let Some(value) = non_empty(dcc_name.as_deref()) {
        sql.push_str(" AND dcc_name = ?");
        values.push(Box::new(value.to_owned()));
    }
    if let Some(value) = non_empty(session_id.as_deref()) {
        sql.push_str(" AND session_id = ?");
        values.push(Box::new(value.to_owned()));
    }
    if let Some(value) = non_empty(key_prefix.as_deref()) {
        sql.push_str(r" AND key LIKE ? ESCAPE '\'");
        values.push(Box::new(sqlite_like_prefix(value)));
    }
    let refs: Vec<&dyn ToSql> = values.iter().map(|value| value.as_ref()).collect();
    conn.execute(&sql, params_from_iter(refs))
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub(super) fn sqlite_like_prefix(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 1);
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}
