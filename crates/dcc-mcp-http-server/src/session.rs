//! MCP session management per the 2025-03-26 spec.
//!
//! Sessions are identified by a cryptographically random UUID.
//! Each session owns an SSE broadcast channel so multiple GET connections
//! can receive server-pushed notifications.
//!
//! Sessions carry a `last_active` timestamp that is updated on every request
//! via [`SessionManager::touch`].  The background eviction task in
//! `McpHttpServer::start` calls [`SessionManager::evict_stale`] every 60 s to
//! remove idle sessions older than `McpHttpConfig::session_ttl_secs`.

use dashmap::DashMap;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::dynamic_tools::SessionDynamicTools;
pub use dcc_mcp_http_types::session::{SessionLogLevel, SessionLogMessage};
use dcc_mcp_jsonrpc::{ClientRoot, McpTool};

/// Maximum number of recent log messages retained per session.
const SESSION_LOG_BUFFER_CAP: usize = 200;

/// Cached snapshot of the `tools/list` result for a session (issue #438).
///
/// Stores the full list of [`McpTool`] definitions and the registry generation
/// at which the snapshot was taken. When the registry generation changes
/// (skill load/unload, group activation/deactivation), the cache is
/// considered stale and rebuilt on the next `tools/list` call.
///
/// This avoids redundant per-request registry scans, bare-name resolution,
/// and `McpTool` construction in a typical agent loop where the tool set
/// does not change between sequential calls.
#[derive(Debug, Clone, Default)]
pub struct ToolListSnapshot {
    /// The cached tool definitions.
    pub tools: Vec<McpTool>,
    /// The registry generation at which this snapshot was built.
    pub generation: u64,
    /// The total tool count (before pagination) at snapshot time.
    pub total: usize,
}

/// Internal, zero-clone companion to [`ToolListSnapshot`].
///
/// The public struct keeps its original three-field shape for source
/// compatibility with downstream crates (struct literals and exhaustive
/// destructuring must keep compiling). The richer cache key and immutable
/// shared slice live in this crate-private type instead, tracked per session
/// alongside the public snapshot.
#[derive(Debug, Clone)]
pub(crate) struct ToolListSnapshotExt {
    pub tools: Arc<[McpTool]>,
    pub server_generation: u64,
    pub registry_generation: u64,
    pub catalog_generation: u64,
    pub include_output_schema: bool,
    /// Host DCC the listing was built for; cloned states may change it.
    pub host_dcc_type: Option<String>,
}

/// A single MCP session.
#[derive(Debug)]
pub struct McpSession {
    /// Unique session identifier (sent as `Mcp-Session-Id` header).
    pub id: String,
    /// Whether the session has been initialized (i.e. `initialize` was called).
    pub initialized: bool,
    /// The negotiated MCP protocol version for this session (e.g. "2025-03-26").
    ///
    /// Set during `initialize` via [`SessionManager::set_protocol_version`].
    /// Later handlers can branch on this to enable version-specific behaviour.
    pub protocol_version: Option<String>,
    /// Whether the client opted into delta tools notifications.
    pub supports_delta_tools: bool,
    /// Current minimum log level for MCP `notifications/message`.
    pub log_level: SessionLogLevel,
    /// Recent retained log lines emitted for this session.
    pub recent_logs: VecDeque<SessionLogMessage>,
    /// Whether the client advertised MCP roots capability.
    pub supports_roots: bool,
    /// Cached client-advertised roots from `roots/list`.
    pub client_roots: Vec<ClientRoot>,
    /// Broadcast channel for server-push SSE events.
    pub sse_tx: broadcast::Sender<String>,
    /// Wall-clock time of the last request handled for this session.
    /// Used by the TTL eviction logic.
    pub last_active: Instant,
    /// Cached `tools/list` snapshot for this session (issue #438).
    ///
    /// `None` means no cache has been built yet (first call or after
    /// invalidation). Rebuilt on the next `tools/list` call. Invalidated
    /// when the registry generation changes (skill load/unload, group
    /// activation/deactivation).
    pub tool_list_snapshot: Option<ToolListSnapshot>,
    /// Session-scoped dynamically registered tools (issue #462).
    ///
    /// Tools in this registry are visible only to this session and are
    /// automatically discarded when the session expires.
    pub dynamic_tools: SessionDynamicTools,
}

impl Default for McpSession {
    fn default() -> Self {
        Self::new()
    }
}

impl McpSession {
    #[must_use]
    pub fn new() -> Self {
        let id = Uuid::new_v4().to_string();
        let (sse_tx, _) = broadcast::channel(256);
        Self {
            id,
            initialized: false,
            protocol_version: None,
            supports_delta_tools: false,
            log_level: SessionLogLevel::default(),
            recent_logs: VecDeque::with_capacity(SESSION_LOG_BUFFER_CAP),
            supports_roots: false,
            client_roots: Vec::new(),
            sse_tx,
            last_active: Instant::now(),
            tool_list_snapshot: None,
            dynamic_tools: SessionDynamicTools::new(),
        }
    }

    /// Refresh the last-active timestamp to the current instant.
    pub fn touch(&mut self) {
        self.last_active = Instant::now();
    }

    /// Subscribe to SSE events for this session.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.sse_tx.subscribe()
    }

    /// Broadcast an SSE event string to all current GET subscribers.
    pub fn push_event(&self, event: String) {
        // Ignore send errors — no active subscribers is fine.
        let _ = self.sse_tx.send(event);
    }
}

/// Thread-safe session store.
#[derive(Debug, Clone, Default)]
pub struct SessionManager {
    sessions: Arc<DashMap<String, McpSession>>,
    /// Zero-clone cache companion kept separate from the public snapshot so
    /// `ToolListSnapshot` retains its source-compatible three-field shape.
    tool_list_ext: Arc<DashMap<String, ToolListSnapshotExt>>,
    /// Monotonic invalidation epoch per session. Bumped by every cache
    /// invalidation so a builder that assembled a list concurrently with a
    /// dynamic-tool change can detect its result is stale and skip the
    /// write-back instead of resurrecting an outdated snapshot.
    tool_list_epoch: Arc<DashMap<String, u64>>,
}

impl SessionManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(DashMap::new()),
            tool_list_ext: Arc::new(DashMap::new()),
            tool_list_epoch: Arc::new(DashMap::new()),
        }
    }

    /// Create a new session and return its ID.
    #[must_use]
    pub fn create(&self) -> String {
        let session = McpSession::new();
        let id = session.id.clone();
        self.sessions.insert(id.clone(), session);
        tracing::debug!("session created: {id}");
        id
    }

    /// Mark a session as initialized.
    #[must_use]
    pub fn mark_initialized(&self, session_id: &str) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.initialized = true;
            true
        } else {
            false
        }
    }

    /// Whether the session exists and is initialized.
    #[must_use]
    pub fn is_initialized(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.initialized)
            .unwrap_or(false)
    }

    /// Store the negotiated protocol version on a session.
    ///
    /// Called during `initialize` after version negotiation.
    #[must_use]
    pub fn set_protocol_version(&self, session_id: &str, version: &str) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.protocol_version = Some(version.to_owned());
            true
        } else {
            false
        }
    }

    /// Retrieve the negotiated protocol version for a session.
    #[must_use]
    pub fn get_protocol_version(&self, session_id: &str) -> Option<String> {
        self.sessions
            .get(session_id)
            .and_then(|s| s.protocol_version.clone())
    }

    /// Record whether the client opted into delta-tools notifications.
    #[must_use]
    pub fn set_supports_delta_tools(&self, session_id: &str, enabled: bool) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.supports_delta_tools = enabled;
            true
        } else {
            false
        }
    }

    /// Whether the client for `session_id` opted into delta-tools notifications.
    #[must_use]
    pub fn supports_delta_tools(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.supports_delta_tools)
            .unwrap_or(false)
    }

    /// Update the session's MCP message log threshold.
    #[must_use]
    pub fn set_log_level(&self, session_id: &str, level: SessionLogLevel) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.log_level = level;
            true
        } else {
            false
        }
    }

    /// Return the session's effective log threshold.
    #[must_use]
    pub fn get_log_level(&self, session_id: &str) -> SessionLogLevel {
        self.sessions
            .get(session_id)
            .map(|s| s.log_level)
            .unwrap_or_default()
    }

    /// Retain a log message for later `details.log_tail` correlation.
    #[must_use]
    pub fn push_log_message(&self, session_id: &str, entry: SessionLogMessage) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.recent_logs.push_back(entry);
            if s.recent_logs.len() > SESSION_LOG_BUFFER_CAP {
                s.recent_logs.pop_front();
            }
            true
        } else {
            false
        }
    }

    /// Return up to `limit` recent log entries correlated to `request_id`.
    #[must_use]
    pub fn tail_logs_for_request(
        &self,
        session_id: &str,
        request_id: &str,
        limit: usize,
    ) -> Vec<Value> {
        if request_id.is_empty() || limit == 0 {
            return Vec::new();
        }
        let Some(s) = self.sessions.get(session_id) else {
            return Vec::new();
        };

        let mut out: Vec<Value> = s
            .recent_logs
            .iter()
            .rev()
            .filter(|line| line.request_id.as_deref() == Some(request_id))
            .take(limit)
            .map(|line| {
                serde_json::json!({
                    "level": line.level.as_str(),
                    "logger": line.logger,
                    "data": line.data,
                    "request_id": line.request_id,
                })
            })
            .collect();
        out.reverse();
        out
    }

    /// Record whether the client advertised roots capability.
    #[must_use]
    pub fn set_supports_roots(&self, session_id: &str, enabled: bool) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.supports_roots = enabled;
            true
        } else {
            false
        }
    }

    /// Whether the client for `session_id` supports roots/list.
    #[must_use]
    pub fn supports_roots(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.supports_roots)
            .unwrap_or(false)
    }

    /// Replace cached roots for the session.
    #[must_use]
    pub fn set_client_roots(&self, session_id: &str, roots: Vec<ClientRoot>) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.client_roots = roots;
            true
        } else {
            false
        }
    }

    /// Get cached roots for a session.
    #[must_use]
    pub fn get_client_roots(&self, session_id: &str) -> Vec<ClientRoot> {
        self.sessions
            .get(session_id)
            .map(|s| s.client_roots.clone())
            .unwrap_or_default()
    }

    // ── Tool-list cache (issue #438) ──────────────────────────────────────

    /// Retrieve the cached `tools/list` snapshot for a session.
    ///
    /// Returns `None` if no cache exists or the session is unknown.
    /// The caller should also check whether `snapshot.generation` matches
    /// the current `AppState::registry_generation`; if not, the cache is
    /// stale and must be rebuilt.
    #[must_use]
    pub fn get_tool_list_snapshot(&self, session_id: &str) -> Option<ToolListSnapshot> {
        self.sessions
            .get(session_id)
            .and_then(|s| s.tool_list_snapshot.clone())
    }

    /// Retrieve the internal zero-clone cache companion for a session.
    pub(crate) fn get_tool_list_snapshot_ext(
        &self,
        session_id: &str,
    ) -> Option<ToolListSnapshotExt> {
        self.tool_list_ext
            .get(session_id)
            .map(|entry| entry.clone())
    }

    /// Current cache invalidation epoch for a session (0 when unseen).
    pub(crate) fn tool_list_epoch(&self, session_id: &str) -> u64 {
        self.tool_list_epoch
            .get(session_id)
            .map(|entry| *entry)
            .unwrap_or(0)
    }

    /// Bump the epoch whenever the cached tool list becomes stale.
    fn bump_tool_list_epoch(&self, session_id: &str) {
        *self
            .tool_list_epoch
            .entry(session_id.to_string())
            .or_insert(0) += 1;
    }

    /// Atomically publish both the public compatibility snapshot and the
    /// internal zero-clone companion for a session.
    ///
    /// The `sessions` entry is held across both writes so a concurrent
    /// invalidation (`with_dynamic_tools_mut`, `invalidate_*`, eviction, or
    /// removal) cannot interleave between them and leave a stale ext behind.
    /// The public setter intentionally clears the ext so an external caller
    /// cannot fork the served cache away from the snapshot it just set.
    pub(crate) fn set_tool_list_cache(
        &self,
        session_id: &str,
        expected_epoch: u64,
        snapshot: ToolListSnapshot,
        ext: ToolListSnapshotExt,
    ) -> bool {
        // Hold the sessions entry across the epoch check and both writes so
        // an invalidation cannot interleave and leave a stale snapshot/ext.
        if let Some(mut session) = self.sessions.get_mut(session_id) {
            if self.tool_list_epoch(session_id) != expected_epoch {
                // A dynamic-tool change invalidated the cache while we were
                // assembling: drop the stale result so the next call rebuilds.
                return false;
            }
            session.tool_list_snapshot = Some(snapshot);
            self.tool_list_ext.insert(session_id.to_string(), ext);
            true
        } else {
            // No orphan ext: never insert for a session that does not exist.
            self.tool_list_ext.remove(session_id);
            false
        }
    }

    /// Store a `tools/list` snapshot for a session (issue #438).
    ///
    /// Call this after building the full tool list in `handle_tools_list`.
    /// The snapshot includes the registry generation at build time so that
    /// subsequent calls can detect staleness.
    ///
    /// Returns `false` if the session does not exist.
    #[must_use]
    pub fn set_tool_list_snapshot(&self, session_id: &str, snapshot: ToolListSnapshot) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.tool_list_snapshot = Some(snapshot);
            // The public snapshot is a compatibility view; the builder reads
            // the internal ext. Clear the ext and bump the epoch so the next
            // tools/list call rebuilds from authoritative state instead of
            // serving a cache that diverged from what was just set.
            self.tool_list_ext.remove(session_id);
            self.bump_tool_list_epoch(session_id);
            true
        } else {
            false
        }
    }

    /// Invalidate the `tools/list` cache for a specific session (issue #438).
    ///
    /// Returns `false` if the session does not exist.
    #[must_use]
    pub fn invalidate_tool_list_snapshot(&self, session_id: &str) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.tool_list_snapshot = None;
            self.tool_list_ext.remove(session_id);
            self.bump_tool_list_epoch(session_id);
            true
        } else {
            false
        }
    }

    /// Invalidate the `tools/list` cache for **all** sessions (issue #438).
    ///
    /// Called when a global registry change occurs (skill load/unload,
    /// group activation/deactivation) that affects every session.
    pub fn invalidate_all_tool_list_snapshots(&self) {
        for mut entry in self.sessions.iter_mut() {
            entry.value_mut().tool_list_snapshot = None;
            self.bump_tool_list_epoch(entry.key());
        }
        self.tool_list_ext.clear();
    }

    /// Get an SSE subscriber for the session.
    #[must_use]
    pub fn subscribe(&self, session_id: &str) -> Option<broadcast::Receiver<String>> {
        self.sessions.get(session_id).map(|s| s.subscribe())
    }

    /// Push an event to all SSE subscribers of the session.
    pub fn push_event(&self, session_id: &str, event: String) {
        if let Some(s) = self.sessions.get(session_id) {
            s.push_event(event);
        }
    }

    /// Refresh the last-active timestamp for `session_id`.
    ///
    /// Returns `false` if the session does not exist.
    #[must_use]
    pub fn touch(&self, session_id: &str) -> bool {
        if let Some(mut s) = self.sessions.get_mut(session_id) {
            s.touch();
            true
        } else {
            false
        }
    }

    /// Evict sessions that have been idle for longer than `ttl`.
    ///
    /// Called periodically by the background task in `McpHttpServer::start`.
    /// Returns the number of sessions removed.
    #[must_use]
    pub fn evict_stale(&self, ttl: std::time::Duration) -> usize {
        let now = Instant::now();
        let stale: Vec<String> = self
            .sessions
            .iter()
            .filter(|e| now.duration_since(e.value().last_active) >= ttl)
            .map(|e| e.key().clone())
            .collect();
        let count = stale.len();
        for id in &stale {
            self.sessions.remove(id);
            self.tool_list_ext.remove(id);
            self.tool_list_epoch.remove(id);
            tracing::debug!(session_id = %id, "session evicted (TTL expired)");
        }
        if count > 0 {
            tracing::info!(evicted = count, "evicted stale MCP sessions");
        }
        count
    }

    /// Remove and drop a session.
    #[must_use]
    pub fn remove(&self, session_id: &str) -> bool {
        let removed = self.sessions.remove(session_id).is_some();
        if removed {
            self.tool_list_ext.remove(session_id);
            self.tool_list_epoch.remove(session_id);
            tracing::debug!("session removed: {session_id}");
        }
        removed
    }

    /// Whether a session exists.
    #[must_use]
    pub fn exists(&self, session_id: &str) -> bool {
        self.sessions.contains_key(session_id)
    }

    /// Total number of active sessions.
    #[must_use]
    pub fn count(&self) -> usize {
        self.sessions.len()
    }

    /// Snapshot of every active session id.
    ///
    /// Used by broadcast-style notifications (`prompts/list_changed`,
    /// `tools/list_changed`) that fan out to every subscriber. The
    /// returned vector is owned so the caller can iterate without
    /// holding a shard lock.
    #[must_use]
    pub fn all_ids(&self) -> Vec<String> {
        self.sessions.iter().map(|e| e.key().clone()).collect()
    }

    /// Apply `f` to the session's [`SessionDynamicTools`] and return its result.
    ///
    /// Invalidates the session's cached `tools/list` snapshot so dynamic tool
    /// registrations/deregistrations are immediately visible.
    ///
    /// Returns `None` if the session does not exist.
    #[must_use]
    pub fn with_dynamic_tools_mut<F, T>(&self, session_id: &str, f: F) -> Option<T>
    where
        F: FnOnce(&mut crate::dynamic_tools::SessionDynamicTools) -> T,
    {
        self.sessions.get_mut(session_id).map(|mut s| {
            s.tool_list_snapshot = None;
            self.tool_list_ext.remove(session_id);
            self.bump_tool_list_epoch(session_id);
            f(&mut s.dynamic_tools)
        })
    }

    /// Build a `Vec<McpTool>` from the session's dynamic tools.
    ///
    /// Returns an empty vec if the session does not exist.
    #[must_use]
    pub fn dynamic_tools_for_list(&self, session_id: &str) -> Vec<dcc_mcp_jsonrpc::McpTool> {
        self.sessions
            .get_mut(session_id)
            .map(|mut s| s.dynamic_tools.to_mcp_tools())
            .unwrap_or_default()
    }
}
