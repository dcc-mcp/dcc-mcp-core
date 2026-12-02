//! Gateway admin SQLite reader + writer thread (traces, audits, custom skill paths).
//!
//! JSON blobs for traces/audits are opaque at this layer; the gateway deserialises
//! into its own trace/audit types.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::SystemTime;

use rusqlite::{Connection, ToSql, params, params_from_iter};
use serde_json::json;

use crate::domain::error::DbError;
use crate::domain::feedback_finding::{FeedbackFindingInsert, FeedbackFindingRow};
use crate::domain::gateway_admin_rollup::{DailyRollupRow, HourlyRollupRow};
use crate::infra::feedback_finding_sqlite as finding;
use crate::infra::feedback_report_sqlite::list_feedback_reports_json;
use crate::infra::gateway_admin_reader_pool::{PooledConnection, SqliteReadPool};
use crate::infra::gateway_admin_rollup_sqlite as rollup;
use crate::infra::gateway_admin_schema::GATEWAY_ADMIN_SQLITE_DDL;
use crate::infra::gateway_admin_session_sqlite as session;
use crate::infra::gateway_admin_writer::{PersistMsg, sqlite_like_prefix, writer_main};
use crate::infra::script_promotion_sqlite::{
    get_script_promotion_counter_json, list_script_promotion_counters_json,
};

const SCHEMA: &str = GATEWAY_ADMIN_SQLITE_DDL;
pub const ADMIN_SQLITE_QUEUE_CAPACITY: usize = 8_192;

#[derive(Clone)]
pub struct GatewayAdminSqliteReader {
    pool: Arc<SqliteReadPool>,
}

impl GatewayAdminSqliteReader {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            pool: Arc::new(SqliteReadPool::new(path)),
        }
    }

    fn open_ro(&self) -> Option<PooledConnection<'_>> {
        self.pool.checkout()
    }

    /// Aggregate 24-hour session crashes, reconnects, and active recoveries in SQL.
    #[must_use]
    pub fn session_stability_24h(&self, since_ms: i64) -> (i64, i64, i64) {
        let Some(conn) = self.open_ro() else {
            return (0, 0, 0);
        };
        session::session_stability_24h(&conn, since_ms)
    }

    /// Read pre-aggregated hourly analytics buckets since `since_ms` (inclusive).
    #[must_use]
    pub fn list_hourly_rollups(&self, since_ms: i64) -> Vec<HourlyRollupRow> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        rollup::query_hourly_rollups(&conn, since_ms)
    }

    /// Read pre-aggregated daily analytics buckets with `bucket_date >= since_date`.
    #[must_use]
    pub fn list_daily_rollups(&self, since_date: &str) -> Vec<DailyRollupRow> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        rollup::query_daily_rollups(&conn, since_date)
    }

    /// Scalar distinct counts of non-empty `(instance_id, agent_id)` in audits since `since_ms`.
    #[must_use]
    pub fn count_distinct_audits_meta(&self, since_ms: i64) -> (u64, u64) {
        let Some(conn) = self.open_ro() else {
            return (0, 0);
        };
        rollup::count_distinct_audits_meta(&conn, since_ms)
    }

    /// Raw `trace_json` rows, newest first, bounded by `limit`.
    pub fn list_traces_since_json(&self, cutoff: Option<SystemTime>, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let cutoff_ms = cutoff
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut stmt = match conn.prepare_cached(
            "SELECT trace_json FROM traces WHERE started_ms >= ?1 ORDER BY started_ms DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![cutoff_ms, limit as i64], |row| {
            let s: String = row.get(0)?;
            Ok(s)
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    /// Raw `trace_json` rows for one session, oldest first, bounded by `limit`.
    pub fn list_session_traces_json(&self, session_id: &str, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let mut stmt = match conn.prepare_cached(
            "SELECT trace_json FROM traces WHERE json_extract(trace_json, '$.session_id') = ?1 ORDER BY started_ms ASC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![session_id, limit as i64], |row| {
            let s: String = row.get(0)?;
            Ok(s)
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }
    pub fn get_trace_json(&self, request_id: &str) -> Option<String> {
        let conn = self.open_ro()?;
        conn.query_row(
            "SELECT trace_json FROM traces WHERE request_id = ?1",
            params![request_id],
            |row| row.get(0),
        )
        .ok()
    }

    pub fn list_audits_recent_json(&self, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let mut stmt = match conn
            .prepare_cached("SELECT audit_json FROM audits ORDER BY ts_ms DESC LIMIT ?1")
        {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![limit as i64], |row| {
            let s: String = row.get(0)?;
            Ok(s)
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    /// Raw `audit_json` rows with `ts_ms >= cutoff_ms`, newest first, bounded by `limit`.
    pub fn list_audits_since_json(&self, cutoff: Option<SystemTime>, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let cutoff_ms = cutoff
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut stmt = match conn.prepare_cached(
            "SELECT audit_json FROM audits WHERE ts_ms >= ?1 ORDER BY ts_ms DESC LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![cutoff_ms, limit as i64], |row| {
            let s: String = row.get(0)?;
            Ok(s)
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn list_custom_skill_paths(&self) -> Vec<(i64, String)> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let mut stmt =
            match conn.prepare_cached("SELECT id, path FROM skill_paths_custom ORDER BY id ASC") {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn list_deregistered_instances_json(&self, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let mut stmt = match conn.prepare_cached(
            "SELECT entry_json FROM deregistered_instances ORDER BY ts_ms DESC, id DESC LIMIT ?1",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![limit as i64], |row| {
            let s: String = row.get(0)?;
            Ok(s)
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    /// PIP-2751: List sessions, newest first, with optional filters.
    pub fn list_sessions_json(
        &self,
        limit: usize,
        dcc_type: Option<&str>,
        status: Option<&str>,
    ) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_sessions_json(&conn, limit, dcc_type, status)
    }

    /// PIP-2751: Get a single session by id.
    pub fn get_session_json(&self, session_id: &str) -> Option<String> {
        let conn = self.open_ro()?;
        session::get_session_json(&conn, session_id)
    }

    /// PIP-2751: List session events for a given session, newest first.
    pub fn list_session_events_json(&self, session_id: &str, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_session_events_json(&conn, session_id, limit)
    }

    /// Read one recording's ordered projection from the shared session timeline.
    pub fn list_recording_events_json(
        &self,
        session_id: &str,
        recording_id: &str,
        limit: usize,
    ) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_recording_events_json(&conn, session_id, recording_id, limit)
    }

    /// Return recording starts whose latest lifecycle event is still `started`.
    pub fn list_unfinished_recording_starts_json(&self, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_unfinished_recording_starts_json(&conn, limit)
    }

    /// List experiment definitions from the existing session event timeline.
    pub fn list_experiments_json(&self, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_experiments_json(&conn, limit)
    }

    /// Project all events for one experiment from the shared session timeline.
    pub fn list_experiment_events_json(&self, experiment_id: &str, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_experiment_events_json(&conn, experiment_id, limit)
    }

    /// PIP-2751: List tool calls for a given session, newest first.
    pub fn list_tool_calls_json(&self, session_id: &str, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_tool_calls_json(&conn, session_id, limit)
    }

    /// PIP-2751: List all tool calls, newest first, with optional session filter.
    pub fn list_all_tool_calls_json(&self, limit: usize, session_id: Option<&str>) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        session::list_all_tool_calls_json(&conn, limit, session_id)
    }

    /// Look up one report by its `(repo, fingerprint)` dedup key.
    pub fn get_feedback_finding(
        &self,
        repo: &str,
        fingerprint: &str,
    ) -> Option<FeedbackFindingRow> {
        let conn = self.open_ro()?;
        finding::select_feedback_finding(&conn, repo, fingerprint).ok()
    }

    /// Most recently seen reports, newest first, bounded by `limit`.
    pub fn list_feedback_findings(&self, limit: usize) -> Vec<FeedbackFindingRow> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        finding::list_feedback_findings(&conn, limit)
    }

    pub fn list_agent_memory_json(
        &self,
        layer: Option<&str>,
        dcc_name: Option<&str>,
        session_id: Option<&str>,
        key_prefix: Option<&str>,
        limit: usize,
    ) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        let mut sql = String::from(
            "SELECT id, layer, key, session_id, dcc_name, score, created_unix_secs, payload_json \
             FROM agent_memory WHERE 1 = 1",
        );
        let mut values: Vec<Box<dyn ToSql>> = Vec::new();
        if let Some(value) = non_empty(layer) {
            sql.push_str(" AND layer = ?");
            values.push(Box::new(value.to_owned()));
        }
        if let Some(value) = non_empty(dcc_name) {
            sql.push_str(" AND dcc_name = ?");
            values.push(Box::new(value.to_owned()));
        }
        if let Some(value) = non_empty(session_id) {
            sql.push_str(" AND session_id = ?");
            values.push(Box::new(value.to_owned()));
        }
        if let Some(value) = non_empty(key_prefix) {
            sql.push_str(r" AND key LIKE ? ESCAPE '\'");
            values.push(Box::new(sqlite_like_prefix(value)));
        }
        sql.push_str(" ORDER BY created_unix_secs DESC, score DESC, id DESC LIMIT ?");
        values.push(Box::new(limit.clamp(1, 1_000) as i64));
        let refs: Vec<&dyn ToSql> = values.iter().map(|value| value.as_ref()).collect();
        let mut stmt = match conn.prepare_cached(&sql) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params_from_iter(refs), |row| {
            let payload_json: String = row.get(7)?;
            let payload =
                serde_json::from_str::<serde_json::Value>(&payload_json).unwrap_or_default();
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "layer": row.get::<_, String>(1)?,
                "key": row.get::<_, String>(2)?,
                "session_id": row.get::<_, String>(3)?,
                "dcc_name": row.get::<_, String>(4)?,
                "score": row.get::<_, f64>(5)?,
                "created_unix_secs": row.get::<_, f64>(6)?,
                "payload": payload,
            })
            .to_string())
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(|row| row.ok()).collect()
    }

    /// #2297-A3: Read one persisted repeat counter as JSON.
    #[must_use]
    pub fn get_script_promotion_counter_json(
        &self,
        sha256: &str,
        dcc_type: &str,
        tool_name: &str,
    ) -> Option<String> {
        let conn = self.open_ro()?;
        get_script_promotion_counter_json(&conn, sha256, dcc_type, tool_name)
            .ok()
            .flatten()
    }

    /// #2297-A3: Read repeat counters as JSON, most recently bumped first.
    #[must_use]
    pub fn list_script_promotion_counters_json(&self, limit: usize) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        list_script_promotion_counters_json(&conn, limit).unwrap_or_default()
    }
    /// Raw `report_json` rows for persisted feedback, newest first, bounded by `limit`.
    ///
    /// `cutoff_ms` filters on `occurred_at_ms`; `dcc` / `severity` are
    /// case-insensitive equality filters, matching the JSONL fallback path.
    /// See [`crate::infra::feedback_report_sqlite`] for the SQL.
    #[must_use]
    pub fn list_feedback_reports_json(
        &self,
        cutoff_ms: Option<i64>,
        dcc: Option<&str>,
        severity: Option<&str>,
        limit: usize,
    ) -> Vec<String> {
        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };
        list_feedback_reports_json(&conn, cutoff_ms, dcc, severity, limit).unwrap_or_default()
    }
}

struct LaneShared {
    reader: GatewayAdminSqliteReader,
    tx: Mutex<Option<SyncSender<PersistMsg>>>,
    join: Mutex<Option<JoinHandle<()>>>,
    dropped_writes: AtomicU64,
}

impl Drop for LaneShared {
    fn drop(&mut self) {
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Ok(mut jg) = self.join.lock()
            && let Some(j) = jg.take()
        {
            let _ = j.join();
        }
    }
}

#[derive(Clone)]
pub struct GatewayAdminSqliteLane {
    inner: Arc<LaneShared>,
}

impl GatewayAdminSqliteLane {
    pub fn spawn(path: PathBuf, retention_days: u32) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        {
            let conn = Connection::open(&path).map_err(|e| e.to_string())?;
            conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
            rollup::migrate_tool_calls_token_columns(&conn);
        }

        let (tx, rx) = sync_channel::<PersistMsg>(ADMIN_SQLITE_QUEUE_CAPACITY);
        let path_thread = path.clone();
        let join = std::thread::Builder::new()
            .name("dcc-mcp-admin-sqlite".into())
            .spawn(move || writer_main(path_thread, retention_days, rx))
            .map_err(|e| e.to_string())?;

        Ok(Self {
            inner: Arc::new(LaneShared {
                reader: GatewayAdminSqliteReader::new(path),
                tx: Mutex::new(Some(tx)),
                join: Mutex::new(Some(join)),
                dropped_writes: AtomicU64::new(0),
            }),
        })
    }

    fn send_nonblocking(&self, msg: PersistMsg) -> bool {
        let Ok(guard) = self.inner.tx.lock() else {
            self.inner.dropped_writes.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        let Some(tx) = guard.as_ref() else {
            self.inner.dropped_writes.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        if tx.try_send(msg).is_ok() {
            true
        } else {
            self.inner.dropped_writes.fetch_add(1, Ordering::Relaxed);
            false
        }
    }

    #[must_use]
    pub fn dropped_writes(&self) -> u64 {
        self.inner.dropped_writes.load(Ordering::Relaxed)
    }

    #[must_use]
    pub const fn queue_capacity(&self) -> usize {
        ADMIN_SQLITE_QUEUE_CAPACITY
    }

    #[must_use]
    pub fn reader(&self) -> GatewayAdminSqliteReader {
        self.inner.reader.clone()
    }

    pub fn try_persist_trace_json(&self, trace_json: &str) {
        self.send_nonblocking(PersistMsg::TraceJson(trace_json.to_owned()));
    }

    /// Wait until all writes queued before this call have been applied.
    pub fn flush(&self) -> bool {
        let tx = self
            .inner
            .tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned());
        let Some(tx) = tx else {
            return false;
        };
        let (ack_tx, ack_rx) = channel();
        if tx.send(PersistMsg::Flush(ack_tx)).is_err() {
            return false;
        }
        ack_rx.recv().is_ok()
    }

    pub fn try_persist_audit_json(&self, audit_json: &str) {
        self.send_nonblocking(PersistMsg::AuditJson(audit_json.to_owned()));
    }

    pub fn try_persist_deregistered_instance_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::DeregisteredInstanceJson(json.to_owned()));
    }

    pub fn try_add_skill_path(&self, path: String) -> bool {
        self.send_nonblocking(PersistMsg::AddSkillPath(path))
    }

    pub fn try_delete_skill_path(&self, id: i64) -> bool {
        self.send_nonblocking(PersistMsg::DeleteSkillPath(id))
    }

    pub fn try_delete_agent_memory(
        &self,
        id: Option<i64>,
        layer: Option<String>,
        dcc_name: Option<String>,
        session_id: Option<String>,
        key_prefix: Option<String>,
    ) -> bool {
        self.send_nonblocking(PersistMsg::DeleteAgentMemory {
            id,
            layer,
            dcc_name,
            session_id,
            key_prefix,
        })
    }

    /// PIP-2751: Persist a structured tool-call event.
    pub fn try_persist_tool_call_event_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::ToolCallEventJson(json.to_owned()));
    }

    /// PIP-2751: Upsert a session record.
    pub fn try_upsert_session_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::SessionUpsertJson(json.to_owned()));
    }

    /// PIP-2751: Persist a session lifecycle event.
    pub fn try_persist_session_event_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::SessionEventJson(json.to_owned()));
    }

    /// #2253-E1: Persist an agent feedback report.
    pub fn try_persist_feedback_report_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::FeedbackReportJson(json.to_owned()));
    }

    /// #2297-A3: Record one repeat observation of a materialised script.
    ///
    /// Fire-and-forget: the bump is applied by the writer thread, so the
    /// caller must not block on the resulting count.
    pub fn try_bump_script_promotion_counter_json(&self, json: &str) {
        self.send_nonblocking(PersistMsg::ScriptPromotionBumpJson(json.to_owned()));
    }

    /// Insert or collapse one feedback report and return the resulting row.
    ///
    /// Unlike the `try_persist_*` helpers this is **synchronous**: the gateway
    /// needs `occurrence_count` and the row id to build its HTTP response, and
    /// reading them back over the async lane would race the writer thread.
    /// Opens its own connection to the same file (WAL permits concurrent
    /// writers; SQLite serialises them).
    pub fn upsert_feedback_finding(
        &self,
        row: &FeedbackFindingInsert,
    ) -> Result<FeedbackFindingRow, DbError> {
        let path = self.path();
        let mut conn =
            Connection::open(path).map_err(|error| DbError::Backend(error.to_string()))?;
        conn.execute_batch(SCHEMA)
            .map_err(|error| DbError::Backend(error.to_string()))?;
        finding::upsert_feedback_finding(&mut conn, row)
    }

    /// Filesystem path of the admin SQLite database.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.inner.reader.pool.path()
    }

    /// Look up one report by its dedup key without writing.
    #[must_use]
    pub fn get_feedback_finding(
        &self,
        repo: &str,
        fingerprint: &str,
    ) -> Option<FeedbackFindingRow> {
        self.inner.reader.get_feedback_finding(repo, fingerprint)
    }

    /// Most recently seen reports, newest first, bounded by `limit`.
    #[must_use]
    pub fn list_feedback_findings(&self, limit: usize) -> Vec<FeedbackFindingRow> {
        self.inner.reader.list_feedback_findings(limit)
    }
}

pub fn read_custom_skill_paths_for_startup(db_path: &Path) -> Vec<PathBuf> {
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let mut stmt = match conn.prepare_cached("SELECT path FROM skill_paths_custom ORDER BY id ASC")
    {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        let s: String = row.get(0)?;
        Ok(PathBuf::from(s))
    });
    let Ok(rows) = rows else {
        return Vec::new();
    };
    rows.filter_map(|r| r.ok()).collect()
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

#[cfg(all(test, feature = "gateway-admin-sqlite"))]
mod tests {
    use super::*;
    use crate::domain::gateway_admin_audit::GatewayAdminAuditPersistedJson;
    use crate::domain::gateway_admin_deregistered::GatewayDeregisteredInstanceJson;
    use crate::infra::gateway_admin_writer::prune_old_rows;
    use std::time::UNIX_EPOCH;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_trace_json() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("t.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        let json = r#"{"request_id":"r1","method":"tools/call","started_at":1700000000000,"total_ms":12,"ok":true,"spans":[]}"#;
        lane.try_persist_trace_json(json);
        drop(lane);
        let r = GatewayAdminSqliteReader::new(db);
        let list = r.list_traces_since_json(None, 10);
        assert!(list.iter().any(|s| s.contains("r1")));
    }

    #[test]
    fn flush_makes_queued_trace_visible() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("flush.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        lane.try_persist_trace_json(
            r#"{"request_id":"flush-r1","method":"tools/call","started_at":1700000000000,"total_ms":12,"ok":true,"spans":[]}"#,
        );

        assert!(lane.flush());
        let reader = GatewayAdminSqliteReader::new(db);
        let list = reader.list_traces_since_json(None, 10);
        assert!(list.iter().any(|s| s.contains("flush-r1")));
    }

    #[test]
    fn roundtrip_audit_json() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("a.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        let row = GatewayAdminAuditPersistedJson {
            timestamp_ms: 1_700_000_000_000,
            request_id: "rid".into(),
            trace_id: Some("trace-rid".into()),
            span_id: None,
            parent_span_id: None,
            method: Some("call".into()),
            instance_id: None,
            session_id: None,
            transport: Some("rest".into()),
            agent_id: Some("agent-1".into()),
            agent_name: Some("Test Agent".into()),
            agent_model: Some("gpt-test".into()),
            actor_id: Some("artist-1".into()),
            actor_name: Some("Layout Artist".into()),
            actor_email_hash: Some("sha256:actor".into()),
            client_platform: Some("custom-http".into()),
            client_os: Some("windows".into()),
            client_host: Some("workstation-7".into()),
            auth_subject: Some("user:artist-1".into()),
            source_ip: Some("192.0.2.44".into()),
            attribution_trust: Some(serde_json::json!({
                "actor_id": "self_reported",
                "auth_subject": "auth",
                "source_ip": "server_derived",
            })),
            parent_request_id: None,
            action: "x".into(),
            dcc_type: Some("maya".into()),
            success: true,
            error: None,
            duration_ms: Some(5),
            script_execution: Some(serde_json::json!({
                "sha256": "a".repeat(64),
                "reused": true,
                "reuse_key": "asset-builder",
            })),
            token_accounting: Some(serde_json::json!({
                "response_format": "toon",
                "saved_tokens": 12,
            })),
            llm_usage: None,
            payload_input_tokens: Some(15),
            payload_output_tokens: Some(25),
        };
        lane.try_persist_audit_json(&serde_json::to_string(&row).unwrap());
        drop(lane);
        let r = GatewayAdminSqliteReader::new(db);
        let list = r.list_audits_recent_json(10);
        assert_eq!(list.len(), 1);
        let back: GatewayAdminAuditPersistedJson = serde_json::from_str(&list[0]).unwrap();
        assert_eq!(back.request_id, "rid");
        assert_eq!(back.transport.as_deref(), Some("rest"));
        assert_eq!(back.agent_id.as_deref(), Some("agent-1"));
        assert_eq!(back.actor_id.as_deref(), Some("artist-1"));
        assert_eq!(back.client_platform.as_deref(), Some("custom-http"));
        assert_eq!(back.source_ip.as_deref(), Some("192.0.2.44"));
        assert_eq!(back.attribution_trust.unwrap()["auth_subject"], "auth");
        assert_eq!(back.script_execution.unwrap()["reuse_key"], "asset-builder");
        assert_eq!(back.token_accounting.unwrap()["saved_tokens"], 12);
    }

    #[test]
    fn roundtrip_skill_path_add_list_delete() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("sp.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        assert!(lane.try_add_skill_path("/tmp/skills/maya".to_string()));
        assert!(lane.try_add_skill_path("/tmp/skills/houdini".to_string()));
        // Wait for writer to process
        drop(lane);

        let r = GatewayAdminSqliteReader::new(db.clone());
        let paths = r.list_custom_skill_paths();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().any(|(_, p)| p == "/tmp/skills/maya"));
        assert!(paths.iter().any(|(_, p)| p == "/tmp/skills/houdini"));

        // Delete the first path
        let id_maya = paths
            .iter()
            .find(|(_, p)| p == "/tmp/skills/maya")
            .unwrap()
            .0;
        let lane2 = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        assert!(lane2.try_delete_skill_path(id_maya));
        drop(lane2);

        let r2 = GatewayAdminSqliteReader::new(db);
        let paths2 = r2.list_custom_skill_paths();
        assert_eq!(paths2.len(), 1);
        assert_eq!(paths2[0].1, "/tmp/skills/houdini");
    }

    #[test]
    fn roundtrip_deregistered_instance_json_keeps_latest_100() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("deregistered.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        for i in 0..105 {
            let row = GatewayDeregisteredInstanceJson {
                timestamp_ms: 1_700_000_000_000 + i,
                reason: "probe failure".into(),
                dcc_type: "maya".into(),
                instance_id: format!("instance-{i:03}"),
                entry: serde_json::json!({ "port": 18800 + i }),
            };
            lane.try_persist_deregistered_instance_json(&serde_json::to_string(&row).unwrap());
        }
        drop(lane);

        let rows = GatewayAdminSqliteReader::new(db).list_deregistered_instances_json(150);
        assert_eq!(rows.len(), 100);
        assert!(rows[0].contains("instance-104"));
        assert!(!rows.iter().any(|row| row.contains("instance-000")));
    }

    #[test]
    fn list_and_delete_agent_memory_rows() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("memory.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        drop(lane);

        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let insert_memory = |key: &str, score: f64, payload: &str| {
            conn.execute(
                "INSERT INTO agent_memory \
                 (layer, key, session_id, dcc_name, score, created_unix_secs, payload_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params!["longterm", key, "longterm", "maya", score, 10.0f64, payload],
            )
            .unwrap();
        };
        insert_memory(
            "pattern:tool_call:create_cube:ok",
            2.0,
            r#"{"tool_name":"create_cube","ok_count":2,"fail_count":0}"#,
        );
        insert_memory(
            "pattern:tool_call:maya_python__execute:fail",
            -1.0,
            r#"{"tool_name":"maya_python__execute","ok_count":0,"fail_count":1}"#,
        );
        insert_memory(
            "pattern:tool_call:mayaXpython__execute:fail",
            -1.0,
            r#"{"tool_name":"mayaXpython__execute","ok_count":0,"fail_count":1}"#,
        );
        insert_memory(
            "pattern:tool_call:maya%python__execute:ok",
            1.0,
            r#"{"tool_name":"maya%python__execute","ok_count":1,"fail_count":0}"#,
        );
        insert_memory(
            "pattern:tool_call:mayaZpython__execute:ok",
            1.0,
            r#"{"tool_name":"mayaZpython__execute","ok_count":1,"fail_count":0}"#,
        );
        drop(conn);

        let reader = GatewayAdminSqliteReader::new(db.clone());
        let rows = reader.list_agent_memory_json(
            Some("longterm"),
            Some("maya"),
            None,
            Some("pattern:"),
            10,
        );
        assert_eq!(rows.len(), 5);
        assert!(rows[0].contains("create_cube"));
        let rows = reader.list_agent_memory_json(
            Some("longterm"),
            Some("maya"),
            None,
            Some("pattern:tool_call:maya_python"),
            10,
        );
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("maya_python__execute"));
        let rows = reader.list_agent_memory_json(
            Some("longterm"),
            Some("maya"),
            None,
            Some("pattern:tool_call:maya%python"),
            10,
        );
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("maya%python__execute"));
        assert!(
            reader
                .list_agent_memory_json(None, None, Some("missing-session"), None, 10)
                .is_empty()
        );

        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        assert!(lane.try_delete_agent_memory(
            None,
            Some("longterm".into()),
            Some("maya".into()),
            None,
            Some("pattern:tool_call:maya_python".into()),
        ));
        assert!(lane.try_delete_agent_memory(
            None,
            Some("longterm".into()),
            Some("maya".into()),
            None,
            Some("pattern:tool_call:maya%python".into()),
        ));
        drop(lane);

        let rows =
            GatewayAdminSqliteReader::new(db).list_agent_memory_json(None, None, None, None, 10);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|row| row.contains("create_cube")));
        assert!(rows.iter().any(|row| row.contains("mayaXpython__execute")));
        assert!(rows.iter().any(|row| row.contains("mayaZpython__execute")));
        assert!(!rows.iter().any(|row| row.contains("maya_python__execute")));
        assert!(!rows.iter().any(|row| row.contains("maya%python__execute")));
    }

    #[test]
    fn duplicate_path_insert_is_noop() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("dup.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        assert!(lane.try_add_skill_path("/tmp/dup".to_string()));
        assert!(lane.try_add_skill_path("/tmp/dup".to_string())); // INSERT OR IGNORE
        drop(lane);

        let r = GatewayAdminSqliteReader::new(db);
        let paths = r.list_custom_skill_paths();
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn read_custom_skill_paths_for_startup_works() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("startup.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        assert!(lane.try_add_skill_path("/opt/skills/blender".to_string()));
        drop(lane);

        let paths = read_custom_skill_paths_for_startup(&db);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], PathBuf::from("/opt/skills/blender"));
    }

    #[test]
    fn list_traces_for_session_includes_early_rows() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("session-traces.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        for (index, session_id) in ["maya-session", "houdini-session", "maya-session"]
            .iter()
            .enumerate()
        {
            let request_id = format!("req-{index}");
            let trace = json!({
                "request_id": request_id,
                "trace_id": "trace",
                "method": "tools/call",
                "session_id": session_id,
                "started_at": index + 1,
                "total_ms": 0,
                "ok": true,
                "spans": []
            });
            lane.try_persist_trace_json(&trace.to_string());
        }
        drop(lane);

        let reader = GatewayAdminSqliteReader::new(db);
        let traces = reader.list_session_traces_json("maya-session", 10);
        assert_eq!(traces.len(), 2);
        assert!(traces[0].contains("req-0"));
        assert!(traces[1].contains("req-2"));
        assert!(
            reader
                .list_session_traces_json("photoshop-session", 10)
                .is_empty()
        );
    }
    #[test]
    fn prune_old_rows_removes_expired() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("prune.sqlite");
        // Open and create schema
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        // Insert a trace with a very old timestamp (1 ms)
        conn.execute(
            "INSERT INTO traces (request_id, started_ms, trace_json) VALUES (?1, ?2, ?3)",
            params![
                "old-req",
                1i64,
                r#"{"request_id":"old-req","started_at":1}"#
            ],
        )
        .unwrap();
        // Insert a recent trace
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        conn.execute(
            "INSERT INTO traces (request_id, started_ms, trace_json) VALUES (?1, ?2, ?3)",
            params![
                "new-req",
                now_ms,
                r#"{"request_id":"new-req","started_at":0}"#
            ],
        )
        .unwrap();

        // Prune with retention = 1 day (old trace should be removed)
        let mut conn = conn;
        prune_old_rows(&mut conn, 1);

        let r = GatewayAdminSqliteReader::new(db);
        let traces = r.list_traces_since_json(None, 100);
        assert_eq!(traces.len(), 1);
        assert!(traces[0].contains("new-req"));
    }

    #[test]
    fn experiment_events_are_projected_from_the_existing_session_timeline() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("experiments.sqlite");
        let lane = GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn");
        for event in [
            json!({
                "session_id": "maya-run-a",
                "event_type": "experiment.created",
                "created_at_ms": 10,
                "experiment_id": "exp-a",
                "name": "Maya scene validation"
            }),
            json!({
                "session_id": "maya-run-a",
                "event_type": "experiment.run.running",
                "created_at_ms": 20,
                "experiment_id": "exp-a",
                "run_id": "run-a"
            }),
            json!({
                "session_id": "maya-run-a",
                "event_type": "experiment.run.passed",
                "created_at_ms": 20,
                "experiment_id": "exp-a",
                "run_id": "run-a"
            }),
            json!({
                "session_id": "houdini-run-b",
                "event_type": "experiment.created",
                "created_at_ms": 30,
                "experiment_id": "exp-b",
                "name": "Houdini render validation"
            }),
        ] {
            lane.try_persist_session_event_json(&event.to_string());
        }
        drop(lane);

        let reader = GatewayAdminSqliteReader::new(db);
        let experiments = reader.list_experiments_json(10);
        assert_eq!(experiments.len(), 2);
        assert!(experiments[0].contains("exp-b"));

        let events = reader.list_experiment_events_json("exp-a", 10);
        assert_eq!(events.len(), 3);
        assert!(events.iter().all(|event| event.contains("exp-a")));
        assert!(events.last().unwrap().contains("experiment.run.passed"));
    }

    /// The `experiment_id` predicate must be applied in SQL ahead of `LIMIT`.
    ///
    /// Filtering in Rust after a bounded scan silently drops an experiment's
    /// newest events once other experiments contribute more rows than the scan
    /// window, which made a live experiment look empty.
    #[test]
    fn experiment_events_survive_a_flood_of_newer_foreign_events() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("experiments.sqlite");
        // Spawn the lane only to lay down the schema, then seed directly: the
        // async lane uses a bounded try_send channel and drops events once it
        // fills, which would mask the query behaviour under test.
        drop(GatewayAdminSqliteLane::spawn(db.clone(), 30).expect("spawn"));

        let mut conn = Connection::open(&db).expect("open");
        let tx = conn.transaction().expect("transaction");
        let seed = |tx: &rusqlite::Transaction<'_>,
                    session: &str,
                    event_type: &str,
                    created_at_ms: i64,
                    experiment_id: &str|
         -> rusqlite::Result<()> {
            let event_json = json!({
                "session_id": session,
                "event_type": event_type,
                "created_at_ms": created_at_ms,
                "experiment_id": experiment_id,
            })
            .to_string();
            tx.execute(
                "INSERT INTO session_events (session_id, event_type, created_at_ms, event_json)                  VALUES (?1, ?2, ?3, ?4)",
                params![session, event_type, created_at_ms, event_json],
            )?;
            Ok(())
        };

        // The experiment under test is the oldest row in the timeline.
        seed(&tx, "run-old", "experiment.created", 1, "exp-old").expect("seed");
        // A second experiment floods the timeline with newer rows, far past any
        // bounded scan window.
        for index in 0..12_000_i64 {
            seed(
                &tx,
                "run-noise",
                "experiment.run.running",
                100 + index,
                "exp-noise",
            )
            .expect("seed noise");
        }
        tx.commit().expect("commit");

        let reader = GatewayAdminSqliteReader::new(db);
        let events = reader.list_experiment_events_json("exp-old", 10);
        assert_eq!(
            events.len(),
            1,
            "an experiment must stay visible regardless of newer foreign events"
        );
        assert!(events[0].contains("exp-old"));
    }
}
