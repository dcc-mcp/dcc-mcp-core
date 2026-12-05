//! Process-wide upstream registry.
//!
//! Owns the loaded config, the per-upstream TTL snapshot cache, and the
//! availability state used by error mapping. It also projects snapshots into
//! the shared capability index so search/describe/call need no upstream-aware
//! code paths.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::RwLock;
use serde_json::{Value, json};

use crate::gateway::capability::CapabilityIndex;
use dcc_mcp_transport::discovery::types::ServiceEntry;

use super::config::{
    UpstreamConfigFile, UpstreamEntry, UpstreamProbeOutcome, read_config, redact_secrets,
    resolve_upstreams_path, write_config,
};
use super::federation::{
    UpstreamCallError, UpstreamSnapshot, call_upstream_tool, fetch_snapshot, upstream_instance_id,
};

/// Metadata keys published by adapters for vendor-native MCP bridges.
pub const META_BRIDGE_STATE: &str = "native_mcp_bridge";
pub const META_BRIDGE_URL: &str = "native_mcp_bridge_url";
pub const META_BRIDGE_TOOL_LEVEL: &str = "native_mcp_bridge_tool_level";
pub const META_BRIDGE_TOKEN_MODE: &str = "native_mcp_bridge_token_mode";
pub const META_BRIDGE_PROBED_AT: &str = "native_mcp_bridge_probed_at_unix";
pub const META_ASSISTANT: &str = "native_mcp_assistant";

/// Per-upstream runtime state.
#[derive(Debug, Clone, Default)]
struct UpstreamRuntime {
    snapshot: Option<UpstreamSnapshot>,
    linked_instance_id: Option<uuid::Uuid>,
    unavailable: Option<String>,
    last_error_kind: Option<String>,
    last_error_at: Option<SystemTime>,
}

/// Registry failure surfaced to REST handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamError {
    /// Config file could not be read or written.
    Config(String),
    /// No upstream with that name.
    NotFound(String),
    /// Entry failed validation.
    Invalid(String),
    /// The upstream could not be reached / handshaked.
    Probe(UpstreamCallError),
    /// The upstream snapshot does not contain the requested tool.
    UnknownTool {
        /// Namespaced gateway tool name.
        tool: String,
    },
}

impl UpstreamError {
    /// Stable machine-readable kind.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Config(_) => "upstream-config-error",
            Self::NotFound(_) => "upstream-not-found",
            Self::Invalid(_) => "upstream-invalid",
            Self::Probe(err) => err.kind(),
            Self::UnknownTool { .. } => "upstream-unknown-tool",
        }
    }

    /// Redacted message.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Config(message) => redact_secrets(message),
            Self::NotFound(name) => format!("no upstream named {name:?}"),
            Self::Invalid(message) => redact_secrets(message),
            Self::Probe(err) => err.message(),
            Self::UnknownTool { tool } => {
                format!("upstream no longer advertises tool {tool:?}")
            }
        }
    }
}

impl From<UpstreamCallError> for UpstreamError {
    fn from(err: UpstreamCallError) -> Self {
        Self::Probe(err)
    }
}

/// Handle stored on [`crate::gateway::state::GatewayState`].
#[derive(Clone)]
pub struct UpstreamHandle {
    inner: Arc<UpstreamInner>,
}

struct UpstreamInner {
    path: PathBuf,
    config: RwLock<UpstreamConfigFile>,
    cache: RwLock<HashMap<String, UpstreamRuntime>>,
    index: RwLock<Option<Arc<CapabilityIndex>>>,
    timeout: Duration,
}

impl Default for UpstreamHandle {
    fn default() -> Self {
        Self::new(resolve_upstreams_path(), Duration::from_secs(10))
    }
}

impl std::fmt::Debug for UpstreamHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamHandle")
            .field("path", &self.inner.path)
            .finish_non_exhaustive()
    }
}

impl UpstreamHandle {
    /// Empty registry that never reads or writes disk. Used by tests and by
    /// any embedding that does not want upstream federation at all.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            inner: Arc::new(UpstreamInner {
                path: PathBuf::new(),
                config: RwLock::new(UpstreamConfigFile::default()),
                cache: RwLock::new(HashMap::new()),
                index: RwLock::new(None),
                timeout: Duration::from_secs(5),
            }),
        }
    }

    /// Build a handle, loading the config from `path` when it exists.
    #[must_use]
    pub fn new(path: PathBuf, timeout: Duration) -> Self {
        let config = read_config(&path).unwrap_or_else(|err| {
            tracing::warn!(error = %redact_secrets(&err), "cannot load upstream config; starting empty");
            UpstreamConfigFile::default()
        });
        Self {
            inner: Arc::new(UpstreamInner {
                path,
                config: RwLock::new(config),
                cache: RwLock::new(HashMap::new()),
                index: RwLock::new(None),
                timeout,
            }),
        }
    }

    /// Config file path (for diagnostics only — never printed to agents).
    #[must_use]
    pub fn path(&self) -> &std::path::Path {
        &self.inner.path
    }

    /// Attach the capability index that snapshots are projected into.
    pub fn attach_index(&self, index: Arc<CapabilityIndex>) {
        *self.inner.index.write() = Some(index);
    }

    /// Build the gateway-owned handle from the default config path and
    /// project its snapshots into `index`.
    #[must_use]
    pub fn for_gateway(timeout: Duration, index: &Arc<CapabilityIndex>) -> Arc<Self> {
        let handle = Self::new(super::resolve_upstreams_path(), timeout);
        handle.attach_index(index.clone());
        Arc::new(handle)
    }

    /// Configured upstreams.
    #[must_use]
    pub fn entries(&self) -> Vec<UpstreamEntry> {
        self.inner.config.read().upstreams.clone()
    }

    /// Reload the config from disk, dropping stale cache entries.
    pub fn reload(&self) -> Result<(), UpstreamError> {
        let config = read_config(&self.inner.path).map_err(UpstreamError::Config)?;
        *self.inner.config.write() = config;
        self.prune_cache();
        Ok(())
    }

    /// Replace the whole config (import / remove) and persist it.
    pub fn replace_config(&self, config: UpstreamConfigFile) -> Result<(), UpstreamError> {
        write_config(&self.inner.path, &config).map_err(UpstreamError::Config)?;
        *self.inner.config.write() = config;
        self.prune_cache();
        Ok(())
    }

    /// Insert or update one entry, preserving headers when the update omits
    /// them (so a re-import that could not read the token does not wipe it).
    pub fn upsert(&self, entry: UpstreamEntry) -> Result<UpstreamEntry, UpstreamError> {
        entry.validate().map_err(UpstreamError::Invalid)?;
        let mut config = self.inner.config.read().clone();
        let mut entry = entry;
        if entry.headers.is_empty()
            && let Some(existing) = config.get(&entry.name)
        {
            entry.headers = existing.headers.clone();
        }
        config.upsert(entry.clone());
        self.replace_config(config)?;
        Ok(entry)
    }

    /// Remove one upstream and drop its index slice.
    pub fn remove(&self, name: &str) -> Result<(), UpstreamError> {
        let mut config = self.inner.config.read().clone();
        if !config.remove(name) {
            return Err(UpstreamError::NotFound(name.to_string()));
        }
        self.replace_config(config)?;
        self.clear_index_slice(name);
        Ok(())
    }

    fn prune_cache(&self) {
        let names: Vec<String> = self.entries().into_iter().map(|entry| entry.name).collect();
        let mut cache = self.inner.cache.write();
        cache.retain(|name, _| names.contains(name));
    }

    fn clear_index_slice(&self, name: &str) {
        if let Some(index) = self.inner.index.read().clone() {
            index.remove_instance(upstream_instance_id(name));
        }
    }

    /// Return a fresh snapshot, refetching when the TTL elapsed.
    ///
    /// A failed refetch never clears a previously good snapshot, so a bridge
    /// that blips does not make every tool vanish from search.
    pub async fn snapshot(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
    ) -> Result<UpstreamSnapshot, UpstreamError> {
        let cached = {
            let cache = self.inner.cache.read();
            cache.get(&entry.name).cloned()
        };
        if let Some(runtime) = cached
            && let Some(snapshot) = runtime.snapshot
            && snapshot.is_fresh(entry.tool_ttl())
            && runtime.linked_instance_id == linked_instance_id
        {
            return Ok(snapshot);
        }
        self.refresh(entry, linked_instance_id).await
    }

    /// Force a refetch and reproject the index slice.
    pub async fn refresh(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
    ) -> Result<UpstreamSnapshot, UpstreamError> {
        match fetch_snapshot(entry, self.inner.timeout).await {
            Ok(snapshot) => {
                let mut cache = self.inner.cache.write();
                cache.insert(
                    entry.name.clone(),
                    UpstreamRuntime {
                        snapshot: Some(snapshot.clone()),
                        linked_instance_id,
                        unavailable: None,
                        last_error_kind: None,
                        last_error_at: None,
                    },
                );
                drop(cache);
                self.project(entry, &snapshot, linked_instance_id);
                Ok(snapshot)
            }
            Err(err) => {
                {
                    let mut cache = self.inner.cache.write();
                    let runtime = cache.entry(entry.name.clone()).or_default();
                    runtime.last_error_kind = Some(err.kind().to_string());
                    runtime.last_error_at = Some(SystemTime::now());
                    if err.marks_unavailable() {
                        runtime.unavailable = Some(err.message());
                    }
                    if err.marks_unavailable() && runtime.snapshot.is_none() {
                        drop(cache);
                        self.clear_index_slice(&entry.name);
                    }
                }
                Err(UpstreamError::Probe(err))
            }
        }
    }

    fn project(
        &self,
        entry: &UpstreamEntry,
        snapshot: &UpstreamSnapshot,
        linked_instance_id: Option<uuid::Uuid>,
    ) {
        let Some(index) = self.inner.index.read().clone() else {
            return;
        };
        let records = snapshot.records(entry, linked_instance_id);
        let fingerprint = dcc_mcp_gateway_core::capability::compute_fingerprint(&records);
        index.upsert_instance(upstream_instance_id(&entry.name), records, fingerprint);
        if let Some(linked) = linked_instance_id {
            tracing::info!(
                upstream = %entry.name,
                linked_instance = %linked,
                "federated upstream linked to registered instance"
            );
        }
    }

    /// Project every configured upstream, fetching only the cold or stale ones.
    pub async fn warm_all(&self, instances: &[ServiceEntry]) {
        let entries = self.entries();
        for entry in entries.into_iter().filter(|entry| entry.enabled) {
            let linked = linked_instance_for(&entry, instances);
            if let Err(err) = self.snapshot(&entry, linked).await {
                tracing::warn!(
                    upstream = %entry.name,
                    kind = err.kind(),
                    error = %err.message(),
                    "upstream warm-up failed"
                );
            }
        }
    }

    /// Reconcile instance linkage after registry changes.
    ///
    /// When a live instance reports `native_mcp_bridge=serving` with a URL that
    /// matches an upstream entry, the entry's records are relinked so instance
    /// filters and admin views group them together.
    pub async fn reconcile_links(&self, instances: &[ServiceEntry]) {
        let entries: Vec<UpstreamEntry> =
            self.entries().into_iter().filter(|e| e.enabled).collect();
        for entry in entries {
            let linked = linked_instance_for(&entry, instances);
            let needs_work = {
                let cache = self.inner.cache.read();
                match cache.get(&entry.name) {
                    Some(runtime) => {
                        runtime.snapshot.is_none() || runtime.linked_instance_id != linked
                    }
                    None => true,
                }
            };
            if !needs_work {
                continue;
            }
            let result = if linked.is_some() {
                self.refresh(&entry, linked).await
            } else {
                // Keep an existing snapshot, but drop the stale link so
                // instance filters stop matching a dead adapter instance.
                let snapshot = {
                    let cache = self.inner.cache.read();
                    cache.get(&entry.name).and_then(|r| r.snapshot.clone())
                };
                match snapshot {
                    Some(snapshot) => {
                        self.project(&entry, &snapshot, None);
                        if let Some(runtime) = self.inner.cache.write().get_mut(&entry.name) {
                            runtime.linked_instance_id = None;
                        }
                        Ok(snapshot)
                    }
                    None => self.refresh(&entry, None).await,
                }
            };
            if let Err(err) = result {
                tracing::warn!(
                    upstream = %entry.name,
                    kind = err.kind(),
                    error = %err.message(),
                    "upstream link reconciliation failed"
                );
            }
        }
    }

    /// Unconfigured native bridges currently reported as serving.
    #[must_use]
    pub fn unconfigured_native_bridges(&self, instances: &[ServiceEntry]) -> Vec<Value> {
        let configured: Vec<String> = self
            .entries()
            .into_iter()
            .map(|entry| normalize_url(&entry.url))
            .collect();
        let mut out = Vec::new();
        for instance in instances {
            let Some(url) = instance.metadata.get(META_BRIDGE_URL) else {
                continue;
            };
            let state = instance
                .metadata
                .get(META_BRIDGE_STATE)
                .map(String::as_str)
                .unwrap_or("unknown");
            if state != "serving" || configured.iter().any(|seen| seen == &normalize_url(url)) {
                continue;
            }
            out.push(json!({
                "kind": "native-bridge-not-configured",
                "message": format!(
                    "{} instance {} reports a serving native MCP bridge that has no upstream entry. \
                     Import the application's copied client configuration to federate its tools.",
                    instance.dcc_type,
                    dcc_mcp_gateway_core::capability_naming::instance_short(&instance.instance_id),
                ),
                "dcc_type": instance.dcc_type,
                "instance_id": instance.instance_id.to_string(),
                "url": url,
                "tool_level": instance.metadata.get(META_BRIDGE_TOOL_LEVEL),
                "token_mode": instance.metadata.get(META_BRIDGE_TOKEN_MODE),
                "probed_at_unix": instance.metadata.get(META_BRIDGE_PROBED_AT),
                "assistant": instance.metadata.get(META_ASSISTANT),
                "recommended_next_action": "import_native_mcp_config",
            }));
        }
        out
    }

    /// One-shot connectivity probe that does not touch the index or cache.
    pub async fn probe(&self, entry: &UpstreamEntry) -> UpstreamProbeOutcome {
        match fetch_snapshot(entry, self.inner.timeout).await {
            Ok(snapshot) => UpstreamProbeOutcome {
                ok: true,
                protocol_version: Some(snapshot.protocol_version),
                tool_count: Some(snapshot.tools.len()),
                kind: None,
                message: None,
            },
            Err(err) => UpstreamProbeOutcome {
                ok: false,
                protocol_version: None,
                tool_count: None,
                kind: Some(err.kind().to_string()),
                message: Some(err.message()),
            },
        }
    }

    /// Admin/status JSON for every configured upstream, secrets redacted.
    #[must_use]
    pub fn status_rows(&self) -> Vec<Value> {
        let cache = self.inner.cache.read();
        self.entries()
            .into_iter()
            .map(|entry| {
                let runtime = cache.get(&entry.name);
                let mut row = entry.redacted();
                row["instance_id"] = json!(upstream_instance_id(&entry.name).to_string());
                row["status"] = json!(if !entry.enabled {
                    "disabled"
                } else if runtime.and_then(|r| r.unavailable.as_ref()).is_some() {
                    "unavailable"
                } else {
                    "configured"
                });
                row["available"] = json!(runtime.and_then(|r| r.unavailable.as_ref()).is_none());
                if let Some(snapshot) = runtime.and_then(|r| r.snapshot.as_ref()) {
                    row["tool_count"] = json!(snapshot.tools.len());
                    row["protocol_version"] = json!(snapshot.protocol_version);
                    row["snapshot_age_secs"] = json!(snapshot.fetched_at.elapsed().as_secs());
                }
                if let Some(runtime) = runtime {
                    if let Some(kind) = &runtime.last_error_kind {
                        row["last_error_kind"] = json!(kind);
                    }
                    if let Some(message) = &runtime.unavailable {
                        row["diagnostic"] = json!(message);
                    }
                }
                row
            })
            .collect()
    }

    /// Resolve the upstream that owns a namespaced gateway tool name.
    #[must_use]
    pub fn owner_of_gateway_tool(&self, gateway_tool: &str) -> Option<UpstreamEntry> {
        let (prefix, _) = gateway_tool.split_once("__")?;
        self.entries()
            .into_iter()
            .find(|entry| entry.name == prefix)
    }

    /// Whether `instance_id` is a federated upstream rather than a registry row.
    ///
    /// Upstreams live in the capability index as synthetic instances, so the
    /// registry reconciliation that evicts rows missing from discovery must
    /// skip them explicitly.
    #[must_use]
    pub fn is_upstream_instance(&self, instance_id: uuid::Uuid) -> bool {
        self.entries()
            .into_iter()
            .any(|entry| upstream_instance_id(&entry.name) == instance_id)
    }

    /// Invoke a namespaced upstream tool, applying error → availability mapping.
    pub async fn call_tool(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
        gateway_tool: &str,
        arguments: Value,
        meta: Option<Value>,
    ) -> Result<Value, UpstreamError> {
        let snapshot = self.snapshot(entry, linked_instance_id).await?;
        if !snapshot
            .tools
            .iter()
            .any(|t| t.gateway_name == gateway_tool)
        {
            return Err(UpstreamError::UnknownTool {
                tool: gateway_tool.to_string(),
            });
        }
        let result = call_upstream_tool(
            entry,
            self.inner.timeout,
            &snapshot,
            gateway_tool,
            arguments,
            meta,
        )
        .await;
        match result {
            Ok(value) => {
                if let Some(runtime) = self.inner.cache.write().get_mut(&entry.name) {
                    runtime.unavailable = None;
                    runtime.last_error_kind = None;
                }
                Ok(value)
            }
            Err(err) => Err(self.record_call_failure(entry, err)),
        }
    }

    fn record_call_failure(&self, entry: &UpstreamEntry, err: UpstreamCallError) -> UpstreamError {
        {
            let mut cache = self.inner.cache.write();
            let runtime = cache.entry(entry.name.clone()).or_default();
            runtime.last_error_kind = Some(err.kind().to_string());
            runtime.last_error_at = Some(SystemTime::now());
            if err.marks_unavailable() {
                runtime.unavailable = Some(err.message());
            }
        }
        if err.marks_unavailable() {
            tracing::warn!(
                upstream = %entry.name,
                kind = err.kind(),
                error = %err.message(),
                "upstream marked unavailable"
            );
        }
        UpstreamError::Probe(err)
    }
}

fn normalize_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// Find the live adapter instance that reports the same native bridge URL.
#[must_use]
pub fn linked_instance_for(
    entry: &UpstreamEntry,
    instances: &[ServiceEntry],
) -> Option<uuid::Uuid> {
    if !entry.native {
        return None;
    }
    let target = normalize_url(&entry.url);
    instances.iter().find_map(|instance| {
        if instance.metadata.get(META_BRIDGE_STATE).map(String::as_str) != Some("serving") {
            return None;
        }
        let url = instance.metadata.get(META_BRIDGE_URL)?;
        (normalize_url(url) == target).then_some(instance.instance_id)
    })
}
