//! Audit logging for sandbox action execution.
//!
//! Every action dispatched through the sandbox produces an [`AuditEntry`]
//! regardless of success or failure.  The [`AuditLog`] stores entries
//! in-memory and allows filtering / export.  For production use the caller
//! can flush entries to a persistent store at any time.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Default maximum number of audit entries retained in [`AuditLog`].
pub const DEFAULT_MAX_ENTRIES: usize = 4096;

// ── Outcome ───────────────────────────────────────────────────────────────────

/// Whether an audited action succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    /// Action completed without error.
    Success,
    /// Action was blocked by policy (denied action, path, read-only, etc.).
    Denied {
        /// Human-readable reason from the policy engine.
        reason: String,
    },
    /// Action was allowed but returned an execution error.
    Error {
        /// Error description.
        message: String,
    },
    /// Action was terminated due to timeout.
    Timeout,
}

// ── AuditEntry ────────────────────────────────────────────────────────────────

/// A single audit record produced by the sandbox for one action invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Monotonic timestamp: milliseconds since the Unix epoch.
    pub timestamp_ms: u64,
    /// Optional caller identity (e.g., agent ID, username).
    pub actor: Option<String>,
    /// Name of the action that was invoked.
    pub action: String,
    /// Snapshot of the input parameters (serialised JSON).
    pub params_json: String,
    /// How long the action ran before finishing or being cancelled.
    pub duration_ms: u64,
    /// Final outcome.
    pub outcome: AuditOutcome,
}

impl AuditEntry {
    /// Create a new entry stamped at the current wall-clock time.
    pub fn new(
        actor: Option<String>,
        action: impl Into<String>,
        params_json: impl Into<String>,
        duration: Duration,
        outcome: AuditOutcome,
    ) -> Self {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Self {
            timestamp_ms,
            actor,
            action: action.into(),
            params_json: params_json.into(),
            duration_ms: duration.as_millis() as u64,
            outcome,
        }
    }

    /// Return `true` if this entry records a successful execution.
    pub fn is_success(&self) -> bool {
        self.outcome == AuditOutcome::Success
    }

    /// Return `true` if this entry records a policy denial.
    pub fn is_denied(&self) -> bool {
        matches!(self.outcome, AuditOutcome::Denied { .. })
    }
}

// ── AuditLog ──────────────────────────────────────────────────────────────────

#[derive(Debug)]
struct AuditLogInner {
    entries: VecDeque<AuditEntry>,
    max_entries: usize,
}

/// Thread-safe bounded in-memory audit log.
///
/// Wrap with `Arc<AuditLog>` to share across threads / tasks.
///
/// An optional Tokio `broadcast` channel is exposed via [`AuditLog::watch`]
/// so observers (e.g. the MCP `audit://` resource producer introduced in
/// issue #350) can receive a notification each time [`AuditLog::record`]
/// appends an entry.
#[derive(Debug, Clone)]
pub struct AuditLog {
    inner: Arc<Mutex<AuditLogInner>>,
    append_tx: broadcast::Sender<()>,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditLog {
    /// Create an empty audit log with [`DEFAULT_MAX_ENTRIES`] capacity.
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_MAX_ENTRIES)
    }

    /// Create an empty audit log bounded to `max_entries` (FIFO eviction).
    pub fn with_capacity(max_entries: usize) -> Self {
        let (append_tx, _) = broadcast::channel(16);
        Self {
            inner: Arc::new(Mutex::new(AuditLogInner {
                entries: VecDeque::with_capacity(max_entries.min(DEFAULT_MAX_ENTRIES)),
                max_entries,
            })),
            append_tx,
        }
    }

    /// Return the configured maximum number of entries retained in this log.
    pub fn max_entries(&self) -> usize {
        self.inner.lock().max_entries
    }

    /// Append a new audit entry, evicting the oldest entries if full.
    ///
    /// Fires a notification on the broadcast channel returned by
    /// [`AuditLog::watch`] (best-effort — dropped when there are no
    /// subscribers).
    pub fn record(&self, entry: AuditEntry) {
        {
            let mut guard = self.inner.lock();
            if guard.max_entries == 0 {
                return;
            }
            while guard.entries.len() >= guard.max_entries {
                guard.entries.pop_front();
            }
            guard.entries.push_back(entry);
        }
        // Best-effort: ignore send error when no subscribers are attached.
        let _ = self.append_tx.send(());
    }

    /// Subscribe to append events.
    ///
    /// Each successful [`AuditLog::record`] call fires a `()` on the
    /// returned receiver. Useful for the MCP `audit://recent` resource
    /// producer which emits `notifications/resources/updated` when a new
    /// entry lands. The channel has a bounded capacity — slow consumers
    /// see lagged recv errors which they should treat as a hint to poll.
    pub fn watch(&self) -> broadcast::Receiver<()> {
        self.append_tx.subscribe()
    }

    /// Return all recorded entries (cloned).
    pub fn entries(&self) -> Vec<AuditEntry> {
        self.inner.lock().entries.iter().cloned().collect()
    }

    /// Return the most recent `limit` entries (cloned in chronological order).
    pub fn recent(&self, limit: usize) -> Vec<AuditEntry> {
        let guard = self.inner.lock();
        let skip = guard.entries.len().saturating_sub(limit);
        guard.entries.iter().skip(skip).cloned().collect()
    }

    /// Return the total number of recorded entries.
    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    /// Return `true` when no entries have been recorded.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drain and return all entries, leaving the log empty.
    pub fn drain(&self) -> Vec<AuditEntry> {
        let mut guard = self.inner.lock();
        std::mem::take(&mut guard.entries).into_iter().collect()
    }

    /// Return only the entries whose outcome is [`AuditOutcome::Success`].
    pub fn successes(&self) -> Vec<AuditEntry> {
        self.inner
            .lock()
            .entries
            .iter()
            .filter(|e| e.is_success())
            .cloned()
            .collect()
    }

    /// Return only the entries whose outcome is [`AuditOutcome::Denied`].
    pub fn denials(&self) -> Vec<AuditEntry> {
        self.inner
            .lock()
            .entries
            .iter()
            .filter(|e| e.is_denied())
            .cloned()
            .collect()
    }

    /// Return entries for a specific action name.
    pub fn entries_for_action(&self, action: &str) -> Vec<AuditEntry> {
        self.inner
            .lock()
            .entries
            .iter()
            .filter(|e| e.action == action)
            .cloned()
            .collect()
    }

    /// Serialise all entries to a JSON array string.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        let guard = self.inner.lock();
        serde_json::to_string(&guard.entries)
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(action: &str, outcome: AuditOutcome) -> AuditEntry {
        AuditEntry::new(
            Some("test-actor".to_string()),
            action,
            "{}",
            Duration::from_millis(10),
            outcome,
        )
    }

    mod test_audit_entry {
        use super::*;

        #[test]
        fn is_success_returns_true_for_success_outcome() {
            let e = make_entry("op", AuditOutcome::Success);
            assert!(e.is_success());
            assert!(!e.is_denied());
        }

        #[test]
        fn is_denied_returns_true_for_denied_outcome() {
            let e = make_entry(
                "op",
                AuditOutcome::Denied {
                    reason: "policy".to_string(),
                },
            );
            assert!(e.is_denied());
            assert!(!e.is_success());
        }

        #[test]
        fn timestamp_is_nonzero() {
            let e = make_entry("op", AuditOutcome::Success);
            assert!(e.timestamp_ms > 0);
        }

        #[test]
        fn duration_is_recorded() {
            let e = AuditEntry::new(
                None,
                "op",
                "{}",
                Duration::from_millis(42),
                AuditOutcome::Success,
            );
            assert_eq!(e.duration_ms, 42);
        }
    }

    mod test_audit_log {
        use super::*;

        #[test]
        fn new_log_is_empty() {
            let log = AuditLog::new();
            assert!(log.is_empty());
            assert_eq!(log.len(), 0);
        }

        #[test]
        fn record_increases_len() {
            let log = AuditLog::new();
            log.record(make_entry("op_a", AuditOutcome::Success));
            log.record(make_entry("op_b", AuditOutcome::Timeout));
            assert_eq!(log.len(), 2);
        }

        #[test]
        fn successes_filters_correctly() {
            let log = AuditLog::new();
            log.record(make_entry("op_a", AuditOutcome::Success));
            log.record(make_entry(
                "op_b",
                AuditOutcome::Denied {
                    reason: "x".to_string(),
                },
            ));
            assert_eq!(log.successes().len(), 1);
            assert_eq!(log.denials().len(), 1);
        }

        #[test]
        fn entries_for_action_filters_by_name() {
            let log = AuditLog::new();
            log.record(make_entry("op_a", AuditOutcome::Success));
            log.record(make_entry("op_b", AuditOutcome::Success));
            log.record(make_entry("op_a", AuditOutcome::Timeout));
            let a_entries = log.entries_for_action("op_a");
            assert_eq!(a_entries.len(), 2);
        }

        #[test]
        fn drain_empties_log() {
            let log = AuditLog::new();
            log.record(make_entry("op", AuditOutcome::Success));
            let drained = log.drain();
            assert_eq!(drained.len(), 1);
            assert!(log.is_empty());
        }

        #[test]
        fn to_json_produces_valid_json() {
            let log = AuditLog::new();
            log.record(make_entry("op", AuditOutcome::Success));
            let json = log.to_json().expect("serialization failed");
            assert!(json.starts_with('['));
            assert!(json.contains("op"));
        }

        #[test]
        fn clone_shares_underlying_data() {
            let log = AuditLog::new();
            let cloned = log.clone();
            log.record(make_entry("op", AuditOutcome::Success));
            // Both the original and the clone reference the same Arc
            assert_eq!(cloned.len(), 1);
        }

        #[test]
        fn with_capacity_evicts_oldest_entries_fifo() {
            let log = AuditLog::with_capacity(3);
            assert_eq!(log.max_entries(), 3);
            for action in [
                "maya__open",
                "blender__export",
                "unreal__cook",
                "houdini__sim",
                "nuke__render",
            ] {
                log.record(make_entry(action, AuditOutcome::Success));
            }
            assert_eq!(log.len(), 3);
            let names: Vec<String> = log.entries().into_iter().map(|e| e.action).collect();
            assert_eq!(names, vec!["unreal__cook", "houdini__sim", "nuke__render"]);

            let tail = log.recent(2);
            assert_eq!(
                tail.into_iter().map(|e| e.action).collect::<Vec<_>>(),
                vec!["houdini__sim", "nuke__render"]
            );

            let parsed: Vec<serde_json::Value> =
                serde_json::from_str(&log.to_json().unwrap()).unwrap();
            assert_eq!(parsed.len(), 3);
        }

        #[test]
        fn bounded_log_concurrent_writers_and_readers_stress() {
            let log = Arc::new(AuditLog::with_capacity(128));
            let mut handles = Vec::new();
            for tid in 0..8 {
                let l = Arc::clone(&log);
                handles.push(std::thread::spawn(move || {
                    for i in 0..1000 {
                        let action = match (tid + i) % 3 {
                            0 => "maya__export_fbx",
                            1 => "blender__render_frame",
                            _ => "unreal__import_usd",
                        };
                        let outcome = if i % 5 == 0 {
                            AuditOutcome::Denied {
                                reason: "policy".to_string(),
                            }
                        } else {
                            AuditOutcome::Success
                        };
                        l.record(make_entry(action, outcome));
                    }
                }));
            }
            for _ in 0..2 {
                let l = Arc::clone(&log);
                handles.push(std::thread::spawn(move || {
                    for _ in 0..200 {
                        assert!(l.len() <= 128);
                        let _ = l.successes();
                        let _ = l.denials();
                        let _ = l.entries_for_action("maya__export_fbx");
                        let _ = l.recent(16);
                        let raw = l.to_json().unwrap();
                        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
                        assert!(parsed.as_array().unwrap().len() <= 128);
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            assert_eq!(log.len(), 128);
        }
    }
}
