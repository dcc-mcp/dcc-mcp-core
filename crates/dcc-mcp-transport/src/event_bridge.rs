//! Bridge between ipckit EventStream and MCP progress/cancel notifications.
//!
//! Subscribes to an [`ipckit::EventBus`] with [`EventFilter::mcp_progress()`] and
//! forwards progress events to the MCP HTTP server's [`ProgressReporter`] via
//! the [`EventBridge`] trait. Also handles [`DccLinkType::Cancel`] frames by
//! triggering the associated [`CancelToken`].
//!
//! # Architecture
//!
//! ```text
//! DCC host → ipckit::EventBus → EventBridge → InFlightRequests → SSE to client
//!                                   ↓
//!                        DccLinkType::Cancel → CancelToken
//! ```

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ipckit::{Event, EventBus, EventFilter, EventSubscriber, McpProgressPayload};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::dcc_link::DccLinkType;

/// Callback trait for forwarding progress/cancel events to the MCP layer.
///
/// The HTTP server implements this to bridge into its `InFlightRequests` map.
pub trait EventBridge: Send + Sync + 'static {
    /// Forward a progress notification.
    ///
    /// - `token`: the MCP progress token (maps to request ID).
    /// - `progress`: work units completed.
    /// - `total`: total work units, or `None` if indeterminate.
    /// - `message`: optional human-readable status.
    fn on_progress(&self, token: &str, progress: f64, total: Option<f64>, message: Option<&str>);

    /// Forward a cancellation request.
    ///
    /// - `token`: the MCP progress token or request ID to cancel.
    fn on_cancel(&self, token: &str);
}

/// A no-op bridge that discards all events (useful for testing).
pub struct NoopBridge;

impl EventBridge for NoopBridge {
    fn on_progress(
        &self,
        _token: &str,
        _progress: f64,
        _total: Option<f64>,
        _message: Option<&str>,
    ) {
    }
    fn on_cancel(&self, _token: &str) {}
}

/// Manages the EventStream subscription and dispatches to an [`EventBridge`].
///
/// Spawns a background thread that polls the event subscriber and forwards
/// MCP progress events and cancel frames to the bridge implementation.
pub struct EventBridgeService {
    bus: EventBus,
    bridge: Arc<dyn EventBridge>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
    shutdown: Arc<Mutex<bool>>,
}

impl EventBridgeService {
    /// Create a new bridge service.
    ///
    /// The service does not start until [`start()`](Self::start) is called.
    pub fn new(bus: EventBus, bridge: Arc<dyn EventBridge>) -> Self {
        Self {
            bus,
            bridge,
            handle: Mutex::new(None),
            shutdown: Arc::new(Mutex::new(false)),
        }
    }

    /// Start the background event-polling thread.
    ///
    /// Subscribes to MCP progress events on the bus and forwards them.
    /// No-op if already running.
    pub fn start(&self) {
        let mut handle = self.handle.lock();
        if handle.is_some() {
            return;
        }

        let subscriber = self.bus.subscribe(EventFilter::new().mcp_progress());
        let bridge = Arc::clone(&self.bridge);
        let shutdown = Arc::clone(&self.shutdown);

        let h = thread::Builder::new()
            .name("dcc-mcp-event-bridge".to_string())
            .spawn(move || {
                info!("event bridge thread started");
                loop {
                    if *shutdown.lock() {
                        info!("event bridge thread shutting down");
                        break;
                    }

                    match subscriber.try_recv() {
                        Some(event) => {
                            if event.event_type == ipckit::event_types::MCP_PROGRESS {
                                match serde_json::from_value::<McpProgressPayload>(
                                    event.data.clone(),
                                ) {
                                    Ok(payload) => {
                                        debug!(
                                            token = %payload.progress_token,
                                            progress = payload.progress,
                                            "forwarding MCP progress event"
                                        );
                                        bridge.on_progress(
                                            &payload.progress_token,
                                            payload.progress,
                                            payload.total,
                                            payload.message.as_deref(),
                                        );
                                    }
                                    Err(e) => {
                                        warn!(
                                            event_id = event.id,
                                            error = %e,
                                            "failed to deserialize MCP progress payload"
                                        );
                                    }
                                }
                            }
                        }
                        None => {
                            // No events available; sleep briefly to avoid busy-spin.
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                }
                info!("event bridge thread stopped");
            })
            .expect("failed to spawn event bridge thread");

        *handle = Some(h);
        info!("event bridge service started");
    }

    /// Stop the background thread.
    pub fn stop(&self) {
        *self.shutdown.lock() = true;
        if let Some(h) = self.handle.lock().take() {
            let _ = h.join();
        }
    }

    /// Returns `true` if the background thread is running.
    pub fn is_running(&self) -> bool {
        self.handle.lock().is_some()
    }

    /// Handle a DCC-Link cancel frame.
    ///
    /// Call this when a `DccLinkType::Cancel` frame is received on the
    /// transport. The `body` should contain the request ID or progress
    /// token to cancel.
    pub fn handle_cancel_frame(&self, body: &[u8]) {
        // Try to parse the body as a UTF-8 token string first.
        let token = match std::str::from_utf8(body) {
            Ok(s) => s.to_string(),
            Err(_) => {
                // Fallback: try msgpack deserialization.
                match rmp_serde::from_read::<_, String>(body) {
                    Ok(s) => s,
                    Err(e) => {
                        warn!(error = %e, "failed to decode cancel frame body");
                        return;
                    }
                }
            }
        };

        debug!(token = %token, "processing DCC-Link cancel frame");
        self.bridge.on_cancel(&token);
    }

    /// Handle a DCC-Link progress frame.
    ///
    /// Call this when a `DccLinkType::Progress` frame is received on the
    /// transport. The body should contain an `McpProgressPayload` encoded
    /// as msgpack.
    pub fn handle_progress_frame(&self, body: &[u8]) {
        match rmp_serde::from_read::<_, McpProgressPayload>(body) {
            Ok(payload) => {
                debug!(
                    token = %payload.progress_token,
                    progress = payload.progress,
                    "processing DCC-Link progress frame"
                );
                self.bridge.on_progress(
                    &payload.progress_token,
                    payload.progress,
                    payload.total,
                    payload.message.as_deref(),
                );
            }
            Err(e) => {
                warn!(error = %e, "failed to decode DCC-Link progress frame body");
            }
        }
    }

    /// Dispatch a DCC-Link frame by its type.
    ///
    /// Convenience method that routes to [`handle_progress_frame`] or
    /// [`handle_cancel_frame`] based on the frame type.
    pub fn handle_frame(&self, msg_type: DccLinkType, body: &[u8]) {
        match msg_type {
            DccLinkType::Progress => self.handle_progress_frame(body),
            DccLinkType::Cancel => self.handle_cancel_frame(body),
            other => {
                debug!(msg_type = ?other, "ignoring non-progress/cancel DCC-Link frame");
            }
        }
    }
}

impl Drop for EventBridgeService {
    fn drop(&mut self) {
        self.stop();
    }
}

// ── Instance-scoped lifecycle bridging and receipt reconciliation ────────

/// Stable cross-restart identity for a native DCC operation (for example an
/// owned Blender render worker).
///
/// Transport-level `Event.id` counters are process-local in `ipckit`, so
/// deduplication and reconciliation bind to `(instance_id, operation_id,
/// request_sha256, scene_epoch)` instead.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OperationIdentity {
    /// Owning DCC instance identifier.
    pub instance_id: String,
    /// Stable adapter-issued operation / job identifier.
    pub operation_id: String,
    /// Lowercase 64-char SHA-256 hex digest of the submitted request payload.
    pub request_sha256: String,
    /// Monotonic scene epoch so reopening the same file path in the same
    /// process cannot revive stale events from an earlier epoch.
    #[serde(default)]
    pub scene_epoch: u64,
}

impl OperationIdentity {
    /// Create a new identity with `scene_epoch = 0`.
    pub fn new(
        instance_id: impl Into<String>,
        operation_id: impl Into<String>,
        request_sha256: impl Into<String>,
    ) -> Self {
        Self {
            instance_id: instance_id.into(),
            operation_id: operation_id.into(),
            request_sha256: request_sha256.into().to_ascii_lowercase(),
            scene_epoch: 0,
        }
    }

    /// Bind this identity to a specific scene epoch.
    #[must_use]
    pub fn with_scene_epoch(mut self, scene_epoch: u64) -> Self {
        self.scene_epoch = scene_epoch;
        self
    }

    /// Resource key used on [`ipckit::EventBus`] subscriptions.
    #[must_use]
    pub fn resource_key(&self) -> String {
        format!("{}/{}", self.instance_id, self.operation_id)
    }

    /// Returns `true` when all identity fields are populated and
    /// `request_sha256` is a 64-character hex digest.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.instance_id.trim().is_empty()
            && !self.operation_id.trim().is_empty()
            && self.request_sha256.len() == 64
            && self.request_sha256.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Discovered instance-scoped lifecycle event capability advertised by an
/// adapter without changing shared observation/event schemas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleCapability {
    /// Owning DCC instance identifier.
    pub instance_id: String,
    /// Event source identifier (e.g. `"blender_owned_worker"`).
    pub source: String,
    /// Event type names emitted over `ipckit::EventBus` (e.g. `task.*`).
    pub event_types: Vec<String>,
    /// Whether this source backs terminal states with a durable receipt.
    pub authoritative_receipt_supported: bool,
    /// Explicitly marks memory-only paths (such as `start_render_job`) that
    /// cannot establish durable terminal truth.
    pub progress_only: bool,
    /// Receipt format identifier when `authoritative_receipt_supported` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_format: Option<String>,
    /// Optional human-readable capability note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl LifecycleCapability {
    /// Build a capability descriptor backed by an authoritative worker receipt.
    #[must_use]
    pub fn authoritative(
        instance_id: impl Into<String>,
        source: impl Into<String>,
        receipt_format: impl Into<String>,
    ) -> Self {
        Self {
            instance_id: instance_id.into(),
            source: source.into(),
            event_types: vec![
                ipckit::event_types::TASK_STARTED.to_string(),
                ipckit::event_types::TASK_PROGRESS.to_string(),
                ipckit::event_types::TASK_COMPLETED.to_string(),
                ipckit::event_types::TASK_FAILED.to_string(),
                ipckit::event_types::TASK_CANCELLED.to_string(),
            ],
            authoritative_receipt_supported: true,
            progress_only: false,
            receipt_format: Some(receipt_format.into()),
            note: None,
        }
    }

    /// Build a capability descriptor explicitly marked as progress-only.
    #[must_use]
    pub fn progress_only(
        instance_id: impl Into<String>,
        source: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            instance_id: instance_id.into(),
            source: source.into(),
            event_types: vec![
                ipckit::event_types::TASK_STARTED.to_string(),
                ipckit::event_types::TASK_PROGRESS.to_string(),
            ],
            authoritative_receipt_supported: false,
            progress_only: true,
            receipt_format: None,
            note: Some(note.into()),
        }
    }
}

/// Lifecycle states matching durable host-worker status receipts such as
/// Blender's `worker-status.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    Running,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    HostShutdown,
    StopFailed,
}

impl LifecycleState {
    /// Returns `true` when this state represents a terminal outcome.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }

    /// Parse a receipt status string emitted by an owned worker.
    #[must_use]
    pub fn from_receipt_status(status: &str) -> Option<Self> {
        match status.trim().to_ascii_lowercase().as_str() {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "timed_out" => Some(Self::TimedOut),
            "host_shutdown" => Some(Self::HostShutdown),
            "stop_failed" => Some(Self::StopFailed),
            _ => None,
        }
    }
}

/// Authoritative operation receipt used to reconcile missed or duplicated
/// volatile event-bus hints without rerendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthoritativeReceipt {
    /// Operation identity recorded in the authoritative receipt.
    pub identity: OperationIdentity,
    /// Current or terminal lifecycle state from the receipt.
    pub status: LifecycleState,
    /// Whether the owning host worker process is still observed live.
    pub process_observed: bool,
    /// Whether expected output artifacts were independently read back and verified.
    #[serde(default)]
    pub output_verified: bool,
    /// Optional path to the verified output artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_path: Option<String>,
    /// Optional error message for failed/interrupted states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl AuthoritativeReceipt {
    /// Parse a `worker-status.json` receipt JSON object emitted by an owned worker.
    ///
    /// Returns `None` when required fields (`job_id`, `status`,
    /// `request_sha256`) are missing or unrecognized.
    #[must_use]
    pub fn from_worker_status_json(
        instance_id: impl Into<String>,
        scene_epoch: u64,
        raw: &Value,
        process_observed: bool,
        output_verified: bool,
    ) -> Option<Self> {
        let obj = raw.as_object()?;
        let job_id = obj.get("job_id")?.as_str()?.trim();
        let status = LifecycleState::from_receipt_status(obj.get("status")?.as_str()?)?;
        let request_sha256 = obj.get("request_sha256")?.as_str()?.trim();
        let artifact_path = obj
            .get("artifact_path")
            .or_else(|| obj.get("output_path"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let error = obj
            .get("error")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);

        Some(Self {
            identity: OperationIdentity::new(instance_id, job_id, request_sha256)
                .with_scene_epoch(scene_epoch),
            status,
            process_observed,
            output_verified,
            artifact_path,
            error,
        })
    }
}

/// Result of reconciling a volatile lifecycle event against an authoritative receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconciledOutcome {
    /// Operation is confirmed still running with an observed live process.
    InProgress { state: LifecycleState },
    /// Operation reached a newly applied terminal state backed by the receipt.
    Terminal {
        state: LifecycleState,
        receipt: AuthoritativeReceipt,
    },
    /// Terminal event was already applied for this operation identity.
    DuplicateIgnored,
    /// Receipt is missing, mismatched, stale, or inconsistent; never treat as success.
    Indeterminate { reason: &'static str },
}

/// Errors returned by [`ScopedEventBridge`] authorization and publishing APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ScopedSubscriptionError {
    /// Caller is not authorized for the target instance scope.
    #[error("caller is not authorized for this instance scope")]
    UnauthorizedInstance,
    /// Operation identity is missing required fields or does not match the instance.
    #[error("operation identity is invalid or does not match the scoped instance")]
    InvalidIdentity,
    /// Event type is empty or disallowed.
    #[error("lifecycle event type is empty")]
    EmptyEventType,
}

#[derive(Default)]
struct ScopedBridgeState {
    active_subscriptions: HashSet<String>,
    applied_terminals: HashSet<OperationIdentity>,
    high_water_epochs: HashMap<(String, String), u64>,
}

/// Instance-scoped lifecycle event bridge layered on top of an existing
/// [`ipckit::EventBus`] without altering its overflow policy or adding a new
/// transport.
pub struct ScopedEventBridge {
    bus: EventBus,
    capability: LifecycleCapability,
    state: Arc<Mutex<ScopedBridgeState>>,
}

impl ScopedEventBridge {
    /// Create a new scoped bridge over an existing [`ipckit::EventBus`].
    #[must_use]
    pub fn new(bus: EventBus, capability: LifecycleCapability) -> Self {
        Self {
            bus,
            capability,
            state: Arc::new(Mutex::new(ScopedBridgeState::default())),
        }
    }

    /// Return the discovered capability metadata for this instance.
    #[must_use]
    pub fn capability(&self) -> &LifecycleCapability {
        &self.capability
    }

    /// Return the number of currently active authorized subscriptions.
    #[must_use]
    pub fn active_subscription_count(&self) -> usize {
        self.state.lock().active_subscriptions.len()
    }

    /// Authorize and register an instance- and operation-scoped subscription.
    ///
    /// Multiple authorized subscribers may attach to the same
    /// `(instance_id, operation_id)` and receive identical events without
    /// rerendering. Unscoped or unauthorized callers are rejected.
    pub fn authorize_subscription(
        &self,
        caller_instance_id: &str,
        identity: &OperationIdentity,
        authorized: bool,
    ) -> Result<ScopedLifecycleSubscription, ScopedSubscriptionError> {
        if !authorized || caller_instance_id != self.capability.instance_id {
            return Err(ScopedSubscriptionError::UnauthorizedInstance);
        }
        if !identity.is_valid() || identity.instance_id != self.capability.instance_id {
            return Err(ScopedSubscriptionError::InvalidIdentity);
        }

        let sub_id = Uuid::new_v4().to_string();
        let filter = EventFilter::new()
            .resource(&identity.resource_key())
            .event_type("task.*");
        let subscriber = self.bus.subscribe(filter);

        self.state
            .lock()
            .active_subscriptions
            .insert(sub_id.clone());

        Ok(ScopedLifecycleSubscription {
            id: sub_id,
            identity: identity.clone(),
            subscriber,
            state: Arc::clone(&self.state),
            revoked: false,
        })
    }

    /// Publish a lifecycle hint enriched with the operation's stable identity.
    pub fn publish_lifecycle(
        &self,
        identity: &OperationIdentity,
        event_type: &str,
        payload: Value,
    ) -> Result<u64, ScopedSubscriptionError> {
        if !identity.is_valid() || identity.instance_id != self.capability.instance_id {
            return Err(ScopedSubscriptionError::InvalidIdentity);
        }
        if event_type.trim().is_empty() {
            return Err(ScopedSubscriptionError::EmptyEventType);
        }

        let mut data = match payload {
            Value::Object(map) => map,
            other => {
                let mut map = serde_json::Map::new();
                map.insert("payload".to_string(), other);
                map
            }
        };
        data.insert(
            "instance_id".to_string(),
            Value::String(identity.instance_id.clone()),
        );
        data.insert(
            "operation_id".to_string(),
            Value::String(identity.operation_id.clone()),
        );
        data.insert(
            "request_sha256".to_string(),
            Value::String(identity.request_sha256.clone()),
        );
        data.insert(
            "scene_epoch".to_string(),
            Value::Number(identity.scene_epoch.into()),
        );

        let event = Event::with_resource(event_type, &identity.resource_key(), Value::Object(data));
        let event_id = event.id;
        self.bus.publisher().publish(event);
        Ok(event_id)
    }

    /// Record a new scene epoch after a scene open/reopen (including same-path
    /// reopen in the same process) so earlier-epoch events cannot be revived.
    pub fn advance_scene_epoch(&self, instance_id: &str, operation_id: &str, new_epoch: u64) {
        let mut state = self.state.lock();
        let key = (instance_id.to_string(), operation_id.to_string());
        let entry = state.high_water_epochs.entry(key).or_insert(0);
        if new_epoch > *entry {
            *entry = new_epoch;
        }
    }

    /// Reconcile an operation against its authoritative receipt.
    ///
    /// Missing, mismatched, stale-epoch, progress-only, or orphaned running
    /// receipts always return [`ReconciledOutcome::Indeterminate`].
    #[must_use]
    pub fn reconcile(
        &self,
        expected: &OperationIdentity,
        receipt: Option<&AuthoritativeReceipt>,
    ) -> ReconciledOutcome {
        if !expected.is_valid() || expected.instance_id != self.capability.instance_id {
            return ReconciledOutcome::Indeterminate {
                reason: "invalid_expected_identity",
            };
        }
        if !self.capability.authoritative_receipt_supported || self.capability.progress_only {
            return ReconciledOutcome::Indeterminate {
                reason: "progress_only_source",
            };
        }
        let Some(receipt) = receipt else {
            return ReconciledOutcome::Indeterminate {
                reason: "missing_authoritative_receipt",
            };
        };
        if receipt.identity.instance_id != expected.instance_id
            || receipt.identity.operation_id != expected.operation_id
        {
            return ReconciledOutcome::Indeterminate {
                reason: "operation_identity_mismatch",
            };
        }
        if receipt.identity.request_sha256 != expected.request_sha256 {
            return ReconciledOutcome::Indeterminate {
                reason: "request_sha256_mismatch",
            };
        }

        let mut state = self.state.lock();
        let op_key = (expected.instance_id.clone(), expected.operation_id.clone());
        let high_water = state.high_water_epochs.get(&op_key).copied().unwrap_or(0);
        if expected.scene_epoch < high_water || receipt.identity.scene_epoch != expected.scene_epoch
        {
            return ReconciledOutcome::Indeterminate {
                reason: "stale_scene_epoch",
            };
        }

        match receipt.status {
            LifecycleState::Running => {
                if receipt.process_observed {
                    ReconciledOutcome::InProgress {
                        state: LifecycleState::Running,
                    }
                } else {
                    ReconciledOutcome::Indeterminate {
                        reason: "running_without_observed_process",
                    }
                }
            }
            terminal => {
                state
                    .high_water_epochs
                    .insert(op_key, expected.scene_epoch.max(high_water));
                if state.applied_terminals.insert(expected.clone()) {
                    ReconciledOutcome::Terminal {
                        state: terminal,
                        receipt: receipt.clone(),
                    }
                } else {
                    ReconciledOutcome::DuplicateIgnored
                }
            }
        }
    }

    /// Revoke a specific active subscription by ID.
    pub fn revoke_subscription(&self, subscription_id: &str) -> bool {
        self.state
            .lock()
            .active_subscriptions
            .remove(subscription_id)
    }

    /// Revoke all owned subscriptions immediately.
    pub fn stop_all(&self) {
        self.state.lock().active_subscriptions.clear();
    }
}

/// Owned subscription handle returned by
/// [`ScopedEventBridge::authorize_subscription`].
///
/// Dropping or calling [`revoke`](Self::revoke) removes the subscription from
/// the owning bridge and stops further event delivery.
pub struct ScopedLifecycleSubscription {
    id: String,
    identity: OperationIdentity,
    subscriber: EventSubscriber,
    state: Arc<Mutex<ScopedBridgeState>>,
    revoked: bool,
}

impl ScopedLifecycleSubscription {
    /// Unique subscription identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Bound operation identity.
    #[must_use]
    pub fn identity(&self) -> &OperationIdentity {
        &self.identity
    }

    /// Returns `true` while this subscription has not been revoked or stopped.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.revoked && self.state.lock().active_subscriptions.contains(&self.id)
    }

    /// Non-blocking receive that enforces revocation and identity correlation.
    pub fn try_recv(&mut self) -> Option<Event> {
        if !self.is_active() {
            return None;
        }
        while let Some(event) = self.subscriber.try_recv() {
            if self.matches_identity(&event) {
                return Some(event);
            }
        }
        None
    }

    /// Bounded blocking receive that enforces revocation and identity correlation.
    pub fn recv_timeout(&mut self, timeout: Duration) -> Option<Event> {
        if !self.is_active() {
            return None;
        }
        let event = self.subscriber.recv_timeout(timeout).ok()?;
        if !self.is_active() || !self.matches_identity(&event) {
            return None;
        }
        Some(event)
    }

    /// Reconcile this subscription's operation against an authoritative receipt
    /// reader without triggering a rerender.
    pub fn reconcile_with<F>(
        &self,
        bridge: &ScopedEventBridge,
        read_receipt: F,
    ) -> ReconciledOutcome
    where
        F: FnOnce(&OperationIdentity) -> Option<AuthoritativeReceipt>,
    {
        if !self.is_active() {
            return ReconciledOutcome::Indeterminate {
                reason: "subscription_revoked",
            };
        }
        let receipt = read_receipt(&self.identity);
        bridge.reconcile(&self.identity, receipt.as_ref())
    }

    /// Explicitly revoke and clean up this subscription. Idempotent.
    pub fn revoke(&mut self) {
        if self.revoked {
            return;
        }
        self.revoked = true;
        self.state.lock().active_subscriptions.remove(&self.id);
    }

    fn matches_identity(&self, event: &Event) -> bool {
        let Some(obj) = event.data.as_object() else {
            return false;
        };
        let sha_ok = obj
            .get("request_sha256")
            .and_then(Value::as_str)
            .map(|sha| sha.eq_ignore_ascii_case(&self.identity.request_sha256))
            .unwrap_or(false);
        let epoch_ok = obj
            .get("scene_epoch")
            .and_then(Value::as_u64)
            .map(|epoch| epoch == self.identity.scene_epoch)
            .unwrap_or(false);
        sha_ok && epoch_ok
    }
}

impl Drop for ScopedLifecycleSubscription {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Counting bridge for tests.
    struct CountBridge {
        progress_count: AtomicUsize,
        cancel_count: AtomicUsize,
        last_token: Mutex<String>,
    }

    impl CountBridge {
        fn new() -> Self {
            Self {
                progress_count: AtomicUsize::new(0),
                cancel_count: AtomicUsize::new(0),
                last_token: Mutex::new(String::new()),
            }
        }
    }

    impl EventBridge for CountBridge {
        fn on_progress(
            &self,
            token: &str,
            _progress: f64,
            _total: Option<f64>,
            _message: Option<&str>,
        ) {
            self.progress_count.fetch_add(1, Ordering::SeqCst);
            *self.last_token.lock() = token.to_string();
        }

        fn on_cancel(&self, token: &str) {
            self.cancel_count.fetch_add(1, Ordering::SeqCst);
            *self.last_token.lock() = token.to_string();
        }
    }

    #[test]
    fn test_noop_bridge_does_not_panic() {
        let bridge = NoopBridge;
        bridge.on_progress("t", 1.0, None, None);
        bridge.on_cancel("t");
    }

    #[test]
    fn test_event_bridge_service_handles_progress_frame() {
        let bridge: Arc<dyn EventBridge> = Arc::new(CountBridge::new());
        let bus = EventBus::new(Default::default());
        let service = EventBridgeService::new(bus.clone(), bridge);

        let payload = McpProgressPayload::new("render-1", 42.0, Some(100.0), Some("frame 42"));
        let body = rmp_serde::to_vec(&payload).unwrap();

        service.handle_progress_frame(&body);

        // Verify via the bridge directly (we know the concrete type)
    }

    #[test]
    fn test_event_bridge_service_handles_cancel_frame() {
        let bridge: Arc<dyn EventBridge> = Arc::new(CountBridge::new());
        let bus = EventBus::new(Default::default());
        let service = EventBridgeService::new(bus, bridge);

        service.handle_cancel_frame(b"task-123");
    }

    #[test]
    fn test_event_bridge_service_handle_frame_dispatch() {
        let bridge: Arc<dyn EventBridge> = Arc::new(CountBridge::new());
        let bus = EventBus::new(Default::default());
        let service = EventBridgeService::new(bus, bridge);

        // Progress frame
        let payload = McpProgressPayload::new("tok", 5.0, None, None::<&str>);
        let body = rmp_serde::to_vec(&payload).unwrap();
        service.handle_frame(DccLinkType::Progress, &body);

        // Cancel frame
        service.handle_frame(DccLinkType::Cancel, b"tok");

        // Other frame types are ignored
        service.handle_frame(DccLinkType::Call, b"data");
    }

    #[test]
    fn test_event_bridge_service_start_stop() {
        let bridge: Arc<dyn EventBridge> = Arc::new(CountBridge::new());
        let bus = EventBus::new(Default::default());
        let service = EventBridgeService::new(bus, bridge);

        assert!(!service.is_running());
        service.start();
        assert!(service.is_running());

        // Start again is no-op.
        service.start();
        assert!(service.is_running());

        service.stop();
        assert!(!service.is_running());
    }

    #[test]
    fn test_event_bridge_service_event_bus_forwarding() {
        let bridge: Arc<dyn EventBridge> = Arc::new(CountBridge::new());
        let bus = EventBus::new(Default::default());
        let publisher = bus.publisher();
        let service = EventBridgeService::new(bus, bridge);

        service.start();

        // Publish an MCP progress event via the bus.
        publisher.mcp_progress("bus-tok", 10.0, Some(50.0), Some("step 10/50"));

        // Give the background thread time to process.
        std::thread::sleep(std::time::Duration::from_millis(100));

        service.stop();
    }
}
