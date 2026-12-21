//! MCP Resources primitive (issue #350).
//!
//! Exposes live DCC state to MCP clients as readable, optionally
//! subscribable resources. The MCP 2025-03-26 `Resources` capability is
//! advertised when [`crate::McpHttpConfig::enable_resources`] is `true`.
//!
//! # URI schemes
//!
//! | Scheme                    | MIME type          | Notes |
//! |---------------------------|--------------------|-------|
//! | `scene://current`         | `application/json` | JSON summary of the current DCC scene, fed by the embedding adapter via [`ResourceRegistry::set_scene`]. |
//! | `capture://current_window`| `image/png`        | PNG snapshot of the DCC window (real backend on Windows; Mock elsewhere). |
//! | `audit://recent?limit=N`  | `application/json` | Last `N` entries from the `AuditLog`. `notifications/resources/updated` fires on append. |
//! | `artefact://…`            | varies             | Issue #349 — toggle via `McpHttpConfig::enable_artefact_resources`. |
//!
//! # Adding a custom producer
//!
//! Implement [`ResourceProducer`] and register via
//! [`ResourceRegistry::add_producer`] **before** `McpHttpServer::start()`.
//! External producers can call [`ResourceRegistry::notify_updated`] to
//! emit `notifications/resources/updated` for a URI they own.
//!
//! ## Maintainer layout
//!
//! This module is a **thin facade** that keeps `ResourceRegistry` and
//! re-exports the public surface. Implementation is split across
//! sibling files:
//!
//! | File | Responsibility |
//! |------|----------------|
//! | `resources_types.rs`     | `ProducerContent` / `ResourceError` compatibility re-exports, `ResourceProducer` trait, `uri_scheme` helper |
//! | `resources_producers.rs` | Built-in producers (`SceneProducer`, `CaptureProducer`, `AuditProducer`, `ArtefactProducer`) + `parse_audit_limit` |
//! | `resources_tests.rs`     | Unit + `tokio::test` suite |

mod producers;
mod skill_resources;
mod types;

#[cfg(test)]
mod tests;

pub(crate) use types::percent_decode;
pub use types::{ProducerContent, ResourceError, ResourceProducer, ResourceResult};

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dcc_mcp_artefact::{InMemoryArtefactStore, SharedArtefactStore};
use parking_lot::RwLock;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use self::producers::{ArtefactProducer, AuditProducer, CaptureProducer, SceneProducer};
use self::skill_resources::{SkillResourceProducer, SkillResourceState};
use self::types::uri_scheme;
use dcc_mcp_jsonrpc::{CompletionValues, McpResource, McpResourceTemplate, ReadResourceResult};

/// Thread-safe registry of resource producers and subscription state.
///
/// Owned by [`crate::handler::AppState`] via `Arc`.
#[derive(Clone)]
pub struct ResourceRegistry {
    inner: Arc<ResourceRegistryInner>,
}

struct ResourceRegistryInner {
    producers: RwLock<Vec<Arc<dyn ResourceProducer>>>,
    /// Per-session subscription set: `session_id -> Set<uri>`.
    subscriptions: RwLock<std::collections::HashMap<String, std::collections::HashSet<String>>>,
    /// Fan-out channel for `notifications/resources/updated`. Consumers
    /// are SSE sessions inside [`crate::handler`] that push the event out
    /// to the subscribed client.
    updated_tx: broadcast::Sender<String>,
    /// Scene snapshot injected by the embedding adapter. `None` means no
    /// scene has been published yet (producer returns an empty object).
    scene_snapshot: Arc<RwLock<Option<Value>>>,
    /// Latest bounded semantic transition for `scene://delta`.
    scene_delta: Arc<RwLock<Option<Value>>>,
    /// Monotonic revision for changed scene snapshots.
    scene_revision: AtomicU64,
    /// Enables `scene://` and `audit://` producers. Mirrored from
    /// [`crate::McpHttpConfig::enable_resources`].
    enabled: bool,
    /// Enables `artefact://` entries in `resources/list`. Mirrored from
    /// [`crate::McpHttpConfig::enable_artefact_resources`].
    artefact_enabled: bool,
    /// Backing store for `artefact://` resources (issue #349). Populated
    /// when `artefact_enabled` is `true`, wired into the producer at
    /// registration time and kept here so callers can hand it back to
    /// tools/workflow steps via [`ResourceRegistry::artefact_store`].
    artefact_store: Option<SharedArtefactStore>,
    /// Cache of resources declared by loaded skills via
    /// `metadata.dcc-mcp.resources`.
    skill_resources: Arc<RwLock<SkillResourceState>>,
    /// Cancellation + abort handle for the background `wire_audit_log` task
    /// (`R2-Rob-33`). Guarded by a mutex so re-wiring or server shutdown
    /// cleanly stops any prior watcher.
    audit_task: parking_lot::Mutex<
        Option<(
            tokio_util::sync::CancellationToken,
            tokio::task::AbortHandle,
        )>,
    >,
}

impl Drop for ResourceRegistryInner {
    fn drop(&mut self) {
        if let Some((cancel, abort)) = self.audit_task.get_mut().take() {
            cancel.cancel();
            abort.abort();
        }
    }
}

impl ResourceRegistry {
    /// Construct a registry with the default built-in producers.
    ///
    /// When `artefact_enabled` is `true`, an in-memory
    /// [`dcc_mcp_artefact::InMemoryArtefactStore`] is wired up by default.
    /// Callers that need persistence (the default for real servers) should
    /// use [`Self::new_with_artefact_store`].
    pub fn new(enabled: bool, artefact_enabled: bool) -> Self {
        let store: Option<SharedArtefactStore> = if artefact_enabled {
            Some(Arc::new(InMemoryArtefactStore::new()) as SharedArtefactStore)
        } else {
            None
        };
        Self::new_inner(enabled, artefact_enabled, store)
    }

    /// Construct a registry with a caller-supplied artefact store. Use
    /// this to plug in a [`dcc_mcp_artefact::FilesystemArtefactStore`]
    /// under the workspace's `.dcc-mcp/artefacts` directory.
    ///
    /// `artefact_enabled` must be `true` for the store to be surfaced in
    /// `resources/list` — pass `false` to retain the producer while
    /// hiding entries from agents.
    pub fn new_with_artefact_store(
        enabled: bool,
        artefact_enabled: bool,
        store: SharedArtefactStore,
    ) -> Self {
        Self::new_inner(enabled, artefact_enabled, Some(store))
    }

    fn new_inner(
        enabled: bool,
        artefact_enabled: bool,
        store: Option<SharedArtefactStore>,
    ) -> Self {
        let (updated_tx, _) = broadcast::channel(64);
        let scene_snapshot = Arc::new(RwLock::new(None));
        let scene_delta = Arc::new(RwLock::new(None));
        let skill_resources = Arc::new(RwLock::new(SkillResourceState::default()));
        let inner = Arc::new(ResourceRegistryInner {
            producers: RwLock::new(Vec::new()),
            subscriptions: RwLock::new(std::collections::HashMap::new()),
            updated_tx,
            scene_snapshot: scene_snapshot.clone(),
            scene_delta: scene_delta.clone(),
            scene_revision: AtomicU64::new(0),
            enabled,
            artefact_enabled,
            artefact_store: store.clone(),
            skill_resources: skill_resources.clone(),
            audit_task: parking_lot::Mutex::new(None),
        });
        let registry = Self { inner };
        if enabled {
            registry.add_producer(Arc::new(SceneProducer {
                snapshot: scene_snapshot,
                delta: scene_delta,
            }));
            registry.add_producer(Arc::new(CaptureProducer));
            registry.add_producer(Arc::new(AuditProducer::disabled()));
            registry.add_producer(Arc::new(ArtefactProducer {
                enabled: artefact_enabled,
                store,
            }));
            registry.add_producer(Arc::new(SkillResourceProducer::new(skill_resources)));
        }
        registry
    }

    /// The artefact store backing `artefact://` resources, if any.
    ///
    /// `None` when `enable_artefact_resources = false`. Useful for tools
    /// and workflow-step runners that need to hand back a
    /// [`dcc_mcp_artefact::FileRef`] inside a
    /// [`dcc_mcp_models::ToolResult`]'s `context`.
    pub fn artefact_store(&self) -> Option<SharedArtefactStore> {
        self.inner.artefact_store.clone()
    }

    /// Returns `true` when the Resources primitive is advertised in
    /// `initialize` (mirrors `McpHttpConfig::enable_resources`).
    pub fn is_enabled(&self) -> bool {
        self.inner.enabled
    }

    /// Refresh the static resources declared by currently loaded skills.
    pub fn sync_skill_resources<F>(&self, walk_loaded: F)
    where
        F: FnMut(&mut dyn FnMut(&dcc_mcp_models::SkillMetadata)),
    {
        if !self.inner.enabled {
            return;
        }
        skill_resources::sync_skill_resources(&self.inner.skill_resources, walk_loaded);
    }

    /// Register an additional producer.
    ///
    /// Must be called **before** `McpHttpServer::start()`. Panics never —
    /// duplicate schemes are allowed but `resources/read` dispatches to
    /// the first producer that matches.
    pub fn add_producer(&self, producer: Arc<dyn ResourceProducer>) {
        self.inner.producers.write().push(producer);
    }

    /// Register an [`crate::output::OutputBuffer`] as an `output://` resource.
    ///
    /// This is a convenience wrapper around [`Self::add_producer`] for the
    /// common case where a DCC adapter wants to expose its captured output
    /// to MCP clients (issue #461).
    ///
    /// ```rust,no_run
    /// # use dcc_mcp_http::{ResourceRegistry, output::OutputBuffer};
    /// let registry = ResourceRegistry::new(true, false);
    /// let buf = OutputBuffer::new("maya-001");
    /// registry.register_output_buffer(buf.clone());
    /// // Now output://instance/maya-001 appears in resources/list.
    /// ```
    pub fn register_output_buffer(&self, buffer: crate::output::OutputBuffer) {
        self.add_producer(Arc::new(crate::output::OutputResourceProducer::new(buffer)));
    }

    /// Register a [`crate::session_events::SessionEventBuffer`] as an
    /// ``events://session/{instance_id}`` resource.
    ///
    /// Adapters can append stdout/stderr/log/progress/checkpoint events with
    /// tool-call or job correlation, while clients read by cursor using
    /// ``resources/read``.
    pub fn register_session_event_buffer(&self, buffer: crate::session_events::SessionEventBuffer) {
        self.add_producer(Arc::new(
            crate::session_events::SessionEventResourceProducer::new(buffer),
        ));
    }

    /// Publish a new scene snapshot for `scene://current`.
    ///
    /// Fires `notifications/resources/updated` for subscribed clients.
    pub fn set_scene(&self, snapshot: Value) {
        let mut current = self.inner.scene_snapshot.write();
        if current.as_ref() == Some(&snapshot) {
            return;
        }
        let revision = self.inner.scene_revision.fetch_add(1, Ordering::Relaxed) + 1;
        let delta = dcc_mcp_models::diff_json_state(
            current.as_ref(),
            &snapshot,
            dcc_mcp_models::DEFAULT_STATE_DELTA_MAX_CHANGES,
        );
        *self.inner.scene_delta.write() = Some(json!({
            "source": "dcc_scene",
            "base_revision": revision.saturating_sub(1),
            "revision": revision,
            "delta": delta,
        }));
        *current = Some(snapshot);
        drop(current);
        self.notify_updated("scene://current");
        self.notify_updated("scene://delta");
    }

    /// Wire an [`dcc_mcp_sandbox::AuditLog`] so that `audit://recent`
    /// reflects its contents and fires `notifications/resources/updated`
    /// on append.
    pub fn wire_audit_log(&self, log: Arc<dcc_mcp_sandbox::AuditLog>) {
        // Hold the producer lock across the entire rewire: producer swap and
        // watcher swap must be one atomic operation. Otherwise two concurrent
        // re-wires can interleave as P(A),P(B),W(B),W(A), leaving the reader
        // bound to log B while the watcher observes log A — B's appends would
        // never notify and A's appends would fire stale notifications.
        // `list()`/`read()` also take `producers.read()`, so they never see a
        // half-swapped state. No path takes these locks in reverse order.
        let mut producers = self.inner.producers.write();
        let mut guard = self.inner.audit_task.lock();
        if let Some(slot) = producers.iter_mut().find(|p| p.scheme() == "audit") {
            *slot = Arc::new(AuditProducer::new(log.clone()));
        } else {
            producers.push(Arc::new(AuditProducer::new(log.clone())));
        }
        // Subscribe synchronously so the receiver is installed before
        // `wire_audit_log` returns — otherwise a `record()` call that
        // fires immediately after wiring can race the spawned task and
        // be dropped on the floor.
        //
        // Stop / subscribe / spawn / store all happen under one lock so two
        // concurrent re-wires cannot leave an untracked watcher firing
        // duplicate notifications.
        if let Some((cancel, abort)) = guard.take() {
            cancel.cancel();
            abort.abort();
        }
        let mut rx = log.watch();
        let cancel = tokio_util::sync::CancellationToken::new();
        let cancel_bg = cancel.clone();
        let weak = Arc::downgrade(&self.inner);
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = cancel_bg.cancelled() => break,
                    recv = rx.recv() => match recv {
                        Ok(()) => {
                            let Some(inner) = weak.upgrade() else { break; };
                            let _ = inner.updated_tx.send("audit://recent".to_string());
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(
                                skipped,
                                "audit log broadcast lagged; continuing watcher"
                            );
                            let Some(inner) = weak.upgrade() else { break; };
                            let _ = inner.updated_tx.send("audit://recent".to_string());
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        });
        *guard = Some((cancel, handle.abort_handle()));
    }

    /// Enumerate all resources advertised in `resources/list`.
    pub fn list(&self) -> Vec<McpResource> {
        // Snapshot the producer handles before calling `p.list()` so a
        // producer callback (e.g. PythonProducer acquiring the GIL or
        // re-entrantly calling `add_producer()`) cannot deadlock against
        // `producers.write()`.
        let producers: Vec<Arc<dyn ResourceProducer>> = {
            let guard = self.inner.producers.read();
            guard.iter().cloned().collect()
        };
        let mut out = Vec::new();
        for p in producers {
            // Artefact producer hides entries when disabled.
            if p.scheme() == "artefact" && !self.inner.artefact_enabled {
                continue;
            }
            out.extend(p.list());
        }
        out
    }

    /// Enumerate all parameterized URI templates advertised in
    /// `resources/templates/list`, sorted and deduplicated by `uri_template`.
    pub fn list_templates(&self) -> Vec<McpResourceTemplate> {
        let producers: Vec<Arc<dyn ResourceProducer>> = {
            let guard = self.inner.producers.read();
            guard.iter().cloned().collect()
        };
        let mut out = Vec::new();
        for p in producers {
            if p.scheme() == "artefact" && !self.inner.artefact_enabled {
                continue;
            }
            out.extend(p.list_templates());
        }
        out.sort_by(|a, b| a.uri_template.cmp(&b.uri_template));
        out.dedup_by(|a, b| a.uri_template == b.uri_template);
        out
    }

    /// Read a resource by URI.
    pub fn read(&self, uri: &str) -> ResourceResult<ReadResourceResult> {
        let scheme = uri_scheme(uri)
            .ok_or_else(|| ResourceError::NotFound(format!("invalid URI (no scheme): {uri}")))?;
        let producer = {
            let producers = self.inner.producers.read();
            producers.iter().find(|p| p.scheme() == scheme).cloned()
        };
        if let Some(producer) = producer {
            let content = producer.read(uri)?;
            return Ok(ReadResourceResult {
                contents: vec![content.into_contents()],
            });
        }
        if let Some(result) = skill_resources::read_skill_resource(&self.inner.skill_resources, uri)
        {
            let content = result?;
            return Ok(ReadResourceResult {
                contents: vec![content.into_contents()],
            });
        }
        Err(ResourceError::NotFound(uri.to_string()))
    }

    /// Collect completion suggestions for a template argument in `uri` across
    /// all producers registered for that URI scheme.
    pub fn complete_argument(
        &self,
        uri: &str,
        argument_name: &str,
        argument_value: &str,
    ) -> ResourceResult<CompletionValues> {
        let scheme = uri_scheme(uri)
            .ok_or_else(|| ResourceError::NotFound(format!("invalid URI (no scheme): {uri}")))?;
        if scheme == "artefact" && !self.inner.artefact_enabled {
            return Err(ResourceError::NotEnabled(format!(
                "artefact resources not enabled: {uri}"
            )));
        }
        let base_uri = uri.split_once('?').map_or(uri, |(base, _)| base);
        let matching: Vec<Arc<dyn ResourceProducer>> = {
            let producers = self.inner.producers.read();
            producers
                .iter()
                .filter(|p| p.scheme() == scheme)
                .cloned()
                .collect()
        };
        let mut matched_any = false;
        let mut candidates = Vec::new();
        for producer in &matching {
            let items = producer.complete_argument_checked(uri, argument_name, argument_value)?;
            if let Some(items) = items {
                matched_any = true;
                candidates.extend(items);
            }
        }
        if matched_any {
            return Ok(CompletionValues::from_candidates(
                candidates,
                argument_value,
            ));
        }
        let is_known_static = matching
            .iter()
            .any(|p| p.list().iter().any(|r| r.uri == uri || r.uri == base_uri))
            || skill_resources::has_skill_resource(&self.inner.skill_resources, uri)
            || (base_uri != uri
                && skill_resources::has_skill_resource(&self.inner.skill_resources, base_uri));
        let is_known_template_arg = matching.iter().any(|p| {
            p.list_templates()
                .iter()
                .any(|t| Self::template_declares_arg(&t.uri_template, uri, base_uri, argument_name))
        });
        if is_known_static || is_known_template_arg {
            return Ok(CompletionValues::empty());
        }
        Err(ResourceError::NotFound(uri.to_string()))
    }

    fn template_declares_arg(
        uri_template: &str,
        uri: &str,
        base_uri: &str,
        argument_name: &str,
    ) -> bool {
        let template_base = uri_template
            .split_once("{?")
            .map_or(uri_template, |(base, _)| base);
        let uri_matches = uri == uri_template
            || uri == template_base
            || (base_uri != uri && base_uri == template_base);
        if !uri_matches {
            return false;
        }
        let mut rest = uri_template;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                break;
            };
            let expr = after[..close].trim_start_matches(['?', '&', '/', '+', '#', '.', ';']);
            for part in expr.split(',') {
                let var = part.trim_end_matches('*').split(':').next().unwrap_or("");
                if var == argument_name {
                    return true;
                }
            }
            rest = &after[close + 1..];
        }
        false
    }

    /// Record a subscription for `session_id -> uri`.
    ///
    /// Returns `true` if the subscription was newly inserted.
    pub fn subscribe(&self, session_id: &str, uri: &str) -> bool {
        self.inner
            .subscriptions
            .write()
            .entry(session_id.to_string())
            .or_default()
            .insert(uri.to_string())
    }

    /// Remove a subscription. Returns `true` if a subscription was removed.
    pub fn unsubscribe(&self, session_id: &str, uri: &str) -> bool {
        let mut subs = self.inner.subscriptions.write();
        let Some(set) = subs.get_mut(session_id) else {
            return false;
        };
        let removed = set.remove(uri);
        if set.is_empty() {
            subs.remove(session_id);
        }
        removed
    }

    /// Sessions currently subscribed to `uri`.
    pub fn sessions_subscribed_to(&self, uri: &str) -> Vec<String> {
        self.inner
            .subscriptions
            .read()
            .iter()
            .filter(|(_, uris)| uris.contains(uri))
            .map(|(sid, _)| sid.clone())
            .collect()
    }

    /// Clear all subscriptions for a session (e.g. on `DELETE /mcp`).
    pub fn drop_session(&self, session_id: &str) {
        self.inner.subscriptions.write().remove(session_id);
    }

    /// Broadcast-subscribe to URI-update events. The item is the URI
    /// string. Consumed by the session broadcaster in `handler.rs`.
    pub fn watch_updates(&self) -> broadcast::Receiver<String> {
        self.inner.updated_tx.subscribe()
    }

    /// Emit `notifications/resources/updated` for `uri` on the internal
    /// broadcast channel. The HTTP layer (see `handler.rs`) forwards
    /// this to each subscribed session's SSE stream.
    pub fn notify_updated(&self, uri: &str) {
        let _ = self.inner.updated_tx.send(uri.to_string());
    }
}
