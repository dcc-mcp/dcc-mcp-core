//! Process-wide upstream registry.
//!
//! Owns the loaded config, the per-upstream TTL snapshot cache, and the
//! availability state used by error mapping. It also projects snapshots into
//! the shared capability index so search/describe/call need no upstream-aware
//! code paths.
//!
//! # Consistency rules
//!
//! * Config mutations (`upsert`, `upsert_many`, `remove`, `reload`) hold one
//!   mutation guard across read → modify → persist → publish, so concurrent
//!   writers cannot drop each other's entries.
//! * Every change to an upstream's config, and its removal, advances that
//!   upstream's *generation*, drops its cached snapshot, and clears its index
//!   slice. A refresh captures the generation before fetching and commits only
//!   if it is unchanged, under the same lock that `invalidate` takes, so a
//!   fetch that finishes after a removal can never restore the removed tools.
//! * A cached snapshot is reused only for the exact config that produced it.
//! * Disabled upstreams are never routable and never keep an index slice.
//! * Instance links carry an observation sequence taken when a refresh is
//!   scheduled or a reconciliation runs; an older observation never replaces
//!   a newer one, so a refresh cannot undo a link that guards a lease.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};

use crate::gateway::capability::{CapabilityIndex, CapabilityRecord};
use dcc_mcp_transport::discovery::types::ServiceEntry;

use super::config::{
    UpstreamConfigFile, UpstreamEntry, UpstreamProbeOutcome, partition_valid, read_config,
    redact_secrets, resolve_upstreams_path, same_endpoint, write_config,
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

/// Upper bound for a cold (no snapshot yet) discovery on the search path.
const COLD_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a failed discovery suppresses further attempts from search.
const FAILED_DISCOVERY_BACKOFF: Duration = Duration::from_secs(30);

/// Per-upstream runtime state.
#[derive(Debug, Clone)]
struct UpstreamRuntime {
    /// Config the cached snapshot was fetched with.
    entry: UpstreamEntry,
    snapshot: Option<UpstreamSnapshot>,
    linked_instance_id: Option<uuid::Uuid>,
    /// Observation sequence of `linked_instance_id`. A link computed earlier
    /// (lower sequence) never replaces one computed later, so a refresh that
    /// was scheduled before a reconciliation cannot restore an older link.
    link_seq: u64,
    /// Attempt sequence of the snapshot currently published.
    published_attempt: u64,
    unavailable: Option<String>,
    last_error_kind: Option<String>,
    last_error_at: Option<SystemTime>,
    last_failure: Option<Instant>,
    /// Attempt that owns the single in-flight background refresh, if any.
    /// Only that attempt may clear it.
    refreshing: Option<u64>,
}

impl UpstreamRuntime {
    fn new(entry: &UpstreamEntry) -> Self {
        Self {
            entry: entry.clone(),
            snapshot: None,
            linked_instance_id: None,
            link_seq: 0,
            published_attempt: 0,
            unavailable: None,
            last_error_kind: None,
            last_error_at: None,
            last_failure: None,
            refreshing: None,
        }
    }

    fn in_backoff(&self) -> bool {
        self.last_failure
            .is_some_and(|at| at.elapsed() < FAILED_DISCOVERY_BACKOFF)
    }

    /// Apply a link observed at `seq`; older observations are ignored.
    fn observe_link(&mut self, linked: Option<uuid::Uuid>, seq: u64) {
        if seq >= self.link_seq {
            self.linked_instance_id = linked;
            self.link_seq = seq;
        }
    }
}

#[derive(Debug, Default)]
struct RegistryState {
    runtimes: HashMap<String, UpstreamRuntime>,
    generations: HashMap<String, u64>,
    /// Monotonic refresh-attempt counter shared by all upstreams.
    next_attempt: u64,
    /// Monotonic link-observation counter shared by all upstreams.
    next_link_seq: u64,
}

impl RegistryState {
    fn generation(&self, name: &str) -> u64 {
        self.generations.get(name).copied().unwrap_or(0)
    }

    fn allocate_attempt(&mut self) -> u64 {
        self.next_attempt += 1;
        self.next_attempt
    }

    fn allocate_link_seq(&mut self) -> u64 {
        self.next_link_seq += 1;
        self.next_link_seq
    }

    fn issue_ticket(&mut self) -> RefreshTicket {
        RefreshTicket {
            attempt: self.allocate_attempt(),
            link_seq: self.allocate_link_seq(),
        }
    }
}

/// Ordering facts captured when a refresh is scheduled.
#[derive(Debug, Clone, Copy)]
struct RefreshTicket {
    /// Refresh-attempt sequence; only newer attempts publish.
    attempt: u64,
    /// Sequence at which the refresh's instance link was observed.
    link_seq: u64,
}

/// Registry failure surfaced to REST handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamError {
    /// Config file could not be read or written.
    Config(String),
    /// No upstream with that name.
    NotFound(String),
    /// The upstream exists but is disabled.
    Disabled(String),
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
            Self::Disabled(_) => "upstream-disabled",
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
            Self::Disabled(name) => format!("upstream {name:?} is disabled"),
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
    /// Serialises read-modify-persist-publish of the config file.
    mutation: Mutex<()>,
    /// Runtime cache and generations; never held across an `.await`.
    state: Mutex<RegistryState>,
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
        Self::with_config(
            PathBuf::new(),
            UpstreamConfigFile::default(),
            Duration::from_secs(5),
        )
    }

    /// Build a handle, loading the config from `path` when it exists.
    ///
    /// Entries that fail validation (for example a hand-edited non-loopback
    /// `http://` URL) are not loaded, so they can never connect.
    #[must_use]
    pub fn new(path: PathBuf, timeout: Duration) -> Self {
        let config = read_config(&path).unwrap_or_else(|err| {
            tracing::warn!(error = %redact_secrets(&err), "cannot load upstream config; starting empty");
            UpstreamConfigFile::default()
        });
        let (config, rejected) = partition_valid(config);
        if !rejected.is_empty() {
            tracing::warn!(
                upstreams = ?rejected,
                "ignoring invalid upstream entries in config; fix or re-import them"
            );
        }
        Self::with_config(path, config, timeout)
    }

    fn with_config(path: PathBuf, config: UpstreamConfigFile, timeout: Duration) -> Self {
        Self {
            inner: Arc::new(UpstreamInner {
                path,
                config: RwLock::new(config),
                mutation: Mutex::new(()),
                state: Mutex::new(RegistryState::default()),
                index: RwLock::new(None),
                timeout,
            }),
        }
    }

    /// Build the gateway-owned handle from the default config path and
    /// project its snapshots into `index`.
    #[must_use]
    pub fn for_gateway(timeout: Duration, index: &Arc<CapabilityIndex>) -> Arc<Self> {
        let handle = Self::new(super::resolve_upstreams_path(), timeout);
        handle.attach_index(index.clone());
        Arc::new(handle)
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

    /// Configured upstreams, enabled or not.
    #[must_use]
    pub fn entries(&self) -> Vec<UpstreamEntry> {
        self.inner.config.read().upstreams.clone()
    }

    /// One configured upstream by exact name.
    #[must_use]
    pub fn entry(&self, name: &str) -> Option<UpstreamEntry> {
        self.inner.config.read().get(name).cloned()
    }

    /// Resolve an upstream for routing: it must exist and be enabled.
    pub fn routable_entry(&self, name: &str) -> Result<UpstreamEntry, UpstreamError> {
        match self.entry(name) {
            Some(entry) if entry.enabled => Ok(entry),
            Some(_) => Err(UpstreamError::Disabled(name.to_string())),
            None => Err(UpstreamError::NotFound(name.to_string())),
        }
    }

    /// Configured upstream (enabled or not) that a tool slug's DCC type and
    /// instance hint address, matched on the upstream's synthetic instance ID.
    ///
    /// Federated upstreams have no registry row, so slug paths that miss the
    /// index use this to tell an upstream slug apart from an adapter slug.
    #[must_use]
    pub fn entry_for_slug(&self, dcc_type: &str, instance_hint: &str) -> Option<UpstreamEntry> {
        let hint = instance_hint.to_ascii_lowercase();
        self.entries().into_iter().find(|entry| {
            entry.dcc_type.eq_ignore_ascii_case(dcc_type)
                && upstream_instance_id(&entry.name)
                    .simple()
                    .to_string()
                    .starts_with(&hint)
        })
    }

    /// Reload the config from disk, invalidating every changed upstream.
    ///
    /// A file containing any invalid entry is rejected as a whole and the
    /// previous (valid) config stays active.
    pub fn reload(&self) -> Result<(), UpstreamError> {
        let _guard = self.inner.mutation.lock();
        let config = read_config(&self.inner.path).map_err(UpstreamError::Config)?;
        let (config, rejected) = partition_valid(config);
        if !rejected.is_empty() {
            return Err(UpstreamError::Invalid(format!(
                "upstream config has invalid or duplicate entries {rejected:?}; \
                 the previous configuration is still active"
            )));
        }
        self.publish(config);
        Ok(())
    }

    /// Insert or update one entry.
    ///
    /// When the update omits headers, the stored headers are kept only if the
    /// URL is unchanged, so a re-import that could not read the token keeps
    /// working while a credential is never silently sent to a new endpoint.
    pub fn upsert(&self, entry: UpstreamEntry) -> Result<UpstreamEntry, UpstreamError> {
        self.upsert_many(vec![entry])
            .map(|mut saved| saved.remove(0))
    }

    /// Insert or update several entries atomically: either all are saved or
    /// none are. Duplicate names inside one batch are rejected.
    pub fn upsert_many(
        &self,
        entries: Vec<UpstreamEntry>,
    ) -> Result<Vec<UpstreamEntry>, UpstreamError> {
        if entries.is_empty() {
            return Err(UpstreamError::Invalid(
                "no upstream entries given".to_string(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for entry in &entries {
            entry.validate().map_err(UpstreamError::Invalid)?;
            if !seen.insert(entry.name.clone()) {
                return Err(UpstreamError::Invalid(format!(
                    "more than one entry is named {:?}; nothing was saved",
                    entry.name
                )));
            }
        }

        let _guard = self.inner.mutation.lock();
        let mut config = self.inner.config.read().clone();
        let mut saved = Vec::with_capacity(entries.len());
        for mut entry in entries {
            if entry.headers.is_empty()
                && let Some(existing) = config.get(&entry.name)
                && same_endpoint(&existing.url, &entry.url)
            {
                entry.headers = existing.headers.clone();
            }
            config.upsert(entry.clone());
            saved.push(entry);
        }
        write_config(&self.inner.path, &config).map_err(UpstreamError::Config)?;
        self.publish(config);
        Ok(saved)
    }

    /// Remove one upstream and drop its index slice.
    pub fn remove(&self, name: &str) -> Result<(), UpstreamError> {
        let _guard = self.inner.mutation.lock();
        let mut config = self.inner.config.read().clone();
        if !config.remove(name) {
            return Err(UpstreamError::NotFound(name.to_string()));
        }
        write_config(&self.inner.path, &config).map_err(UpstreamError::Config)?;
        self.publish(config);
        Ok(())
    }

    /// Swap in a new config and invalidate every upstream whose config
    /// changed, was disabled, or disappeared. Callers hold the mutation guard.
    fn publish(&self, config: UpstreamConfigFile) {
        let previous = std::mem::replace(&mut *self.inner.config.write(), config.clone());
        for old in &previous.upstreams {
            let current = config.get(&old.name);
            if current != Some(old) || current.is_some_and(|entry| !entry.enabled) {
                self.invalidate(&old.name);
            }
        }
        for new in config.upstreams.iter().filter(|entry| !entry.enabled) {
            self.invalidate(&new.name);
        }
    }

    /// Advance the generation, drop the cached snapshot, and clear the index
    /// slice — all under the state lock so it orders with refresh commits.
    fn invalidate(&self, name: &str) {
        let mut state = self.inner.state.lock();
        *state.generations.entry(name.to_string()).or_insert(0) += 1;
        state.runtimes.remove(name);
        self.clear_index_slice(name);
    }

    fn clear_index_slice(&self, name: &str) {
        if let Some(index) = self.inner.index.read().clone() {
            index.remove_instance(upstream_instance_id(name));
        }
    }

    /// Return a fresh snapshot, refetching when the TTL elapsed or the config
    /// changed since the cached one was fetched.
    ///
    /// A failed refetch never clears a previously good snapshot for the same
    /// config, so a bridge that blips does not make every tool vanish.
    pub async fn snapshot(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
    ) -> Result<UpstreamSnapshot, UpstreamError> {
        if !entry.enabled {
            return Err(UpstreamError::Disabled(entry.name.clone()));
        }
        if let Some(snapshot) = self.fresh_snapshot(entry, linked_instance_id) {
            return Ok(snapshot);
        }
        self.refresh(entry, linked_instance_id).await
    }

    fn fresh_snapshot(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
    ) -> Option<UpstreamSnapshot> {
        let state = self.inner.state.lock();
        let runtime = state.runtimes.get(&entry.name)?;
        let snapshot = runtime.snapshot.as_ref()?;
        (runtime.entry == *entry
            && runtime.linked_instance_id == linked_instance_id
            && snapshot.is_fresh(entry.tool_ttl()))
        .then(|| snapshot.clone())
    }

    /// Force a refetch and reproject the index slice.
    ///
    /// `entry` must be the upstream's current, valid configuration: a stale
    /// clone (taken before a removal or edit) is rejected before any request
    /// is sent. The result is committed only if
    ///
    /// * the upstream was not changed or removed while the fetch was in flight
    ///   (generation + current-config check under the state lock), and
    /// * no later-started refresh has already published (attempt sequence), so
    ///   out-of-order completions never roll the tool list back.
    ///
    /// `linked_instance_id` is observed when the refresh is scheduled; a link
    /// that reconciliation observed later is kept at commit.
    pub async fn refresh(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
    ) -> Result<UpstreamSnapshot, UpstreamError> {
        let ticket = self.inner.state.lock().issue_ticket();
        self.refresh_attempt(entry, linked_instance_id, ticket)
            .await
    }

    async fn refresh_attempt(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<uuid::Uuid>,
        ticket: RefreshTicket,
    ) -> Result<UpstreamSnapshot, UpstreamError> {
        let attempt = ticket.attempt;
        let precheck = if !entry.enabled {
            Err(UpstreamError::Disabled(entry.name.clone()))
        } else if let Err(message) = entry.validate() {
            Err(UpstreamError::Invalid(message))
        } else if !self.is_current(entry) {
            Err(UpstreamError::NotFound(entry.name.clone()))
        } else {
            Ok(())
        };
        if let Err(err) = precheck {
            self.release_refresh_token(&entry.name, attempt);
            return Err(err);
        }
        let generation = self.inner.state.lock().generation(&entry.name);
        let fetched = fetch_snapshot(entry, self.inner.timeout).await;

        let mut state = self.inner.state.lock();
        if state.generation(&entry.name) != generation || !self.is_current(entry) {
            // Superseded: the runtime (if any) belongs to a newer config whose
            // own refresh owns its `refreshing` token.
            return Err(UpstreamError::NotFound(entry.name.clone()));
        }
        let runtime = state
            .runtimes
            .entry(entry.name.clone())
            .or_insert_with(|| UpstreamRuntime::new(entry));
        if runtime.refreshing == Some(attempt) {
            runtime.refreshing = None;
        }
        if attempt <= runtime.published_attempt {
            // A refresh that started later already published; never roll back.
            return match (fetched, runtime.snapshot.clone()) {
                (_, Some(current)) => Ok(current),
                (Err(err), None) => Err(UpstreamError::Probe(err)),
                (Ok(snapshot), None) => Ok(snapshot),
            };
        }
        match fetched {
            Ok(snapshot) => {
                runtime.snapshot = Some(snapshot.clone());
                runtime.observe_link(linked_instance_id, ticket.link_seq);
                let linked = runtime.linked_instance_id;
                runtime.published_attempt = attempt;
                runtime.unavailable = None;
                runtime.last_error_kind = None;
                runtime.last_error_at = None;
                runtime.last_failure = None;
                self.project(entry, &snapshot, linked);
                Ok(snapshot)
            }
            Err(err) => {
                runtime.last_error_kind = Some(err.kind().to_string());
                runtime.last_error_at = Some(SystemTime::now());
                runtime.last_failure = Some(Instant::now());
                if err.marks_unavailable() {
                    runtime.unavailable = Some(err.message());
                    if runtime.snapshot.is_none() {
                        self.clear_index_slice(&entry.name);
                    }
                }
                Err(UpstreamError::Probe(err))
            }
        }
    }

    fn release_refresh_token(&self, name: &str, attempt: u64) {
        if let Some(runtime) = self.inner.state.lock().runtimes.get_mut(name)
            && runtime.refreshing == Some(attempt)
        {
            runtime.refreshing = None;
        }
    }

    /// Whether `entry` is exactly the configured upstream of that name.
    ///
    /// Config publication writes the new config before invalidating, so a
    /// commit racing a publication fails either this check or the generation
    /// check — never both pass with a stale entry.
    fn is_current(&self, entry: &UpstreamEntry) -> bool {
        self.inner.config.read().get(&entry.name) == Some(entry)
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
    }

    /// Make enabled upstreams searchable without stalling the search path.
    ///
    /// * An existing snapshot for the current config is served as-is; if its
    ///   instance link changed it is relinked immediately, and if it is stale
    ///   it is refreshed in the background (one refresh in flight per
    ///   upstream).
    /// * Upstreams without a snapshot are discovered concurrently, each bounded
    ///   by [`COLD_DISCOVERY_TIMEOUT`].
    /// * After a failed discovery or background refresh, an upstream is not
    ///   contacted again for [`FAILED_DISCOVERY_BACKOFF`]; a retained snapshot
    ///   keeps being served meanwhile.
    ///
    /// `instances` is used only to compute the native-bridge link and should
    /// include unreachable rows, so a lease on an adapter that stopped
    /// answering still guards its bridge. `select` receives each enabled entry
    /// with its computed link and decides whether the current query can use
    /// it (DCC filter, instance filter, policy).
    pub async fn warm_matching(
        &self,
        instances: &[ServiceEntry],
        select: impl Fn(&UpstreamEntry, Option<uuid::Uuid>) -> bool,
    ) {
        self.warm_matching_with_timeout(instances, COLD_DISCOVERY_TIMEOUT, select)
            .await;
    }

    pub(crate) async fn warm_matching_with_timeout(
        &self,
        instances: &[ServiceEntry],
        cold_timeout: Duration,
        select: impl Fn(&UpstreamEntry, Option<uuid::Uuid>) -> bool,
    ) {
        let mut cold = Vec::new();
        for entry in self.entries().into_iter().filter(|entry| entry.enabled) {
            let linked = linked_instance_for(&entry, instances);
            if !select(&entry, linked) {
                continue;
            }
            match self.plan_warm(&entry, linked) {
                WarmPlan::Ready => {}
                WarmPlan::Background(ticket) => {
                    let this = self.clone();
                    tokio::spawn(async move {
                        let _ = this.refresh_attempt(&entry, linked, ticket).await;
                    });
                }
                WarmPlan::Cold(ticket) => cold.push((entry, linked, ticket)),
            }
        }
        let discoveries = cold.into_iter().map(|(entry, linked, ticket)| async move {
            let discovery = self.refresh_attempt(&entry, linked, ticket);
            match tokio::time::timeout(cold_timeout, discovery).await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::warn!(
                    upstream = %entry.name,
                    kind = err.kind(),
                    error = %err.message(),
                    "upstream discovery failed"
                ),
                Err(_) => {
                    self.note_timeout(&entry);
                    tracing::warn!(upstream = %entry.name, "upstream discovery timed out");
                }
            }
        });
        futures::future::join_all(discoveries).await;
    }

    /// Warm every enabled upstream (no query filter).
    pub async fn warm_all(&self, instances: &[ServiceEntry]) {
        self.warm_matching(instances, |_, _| true).await;
    }

    /// Decide how to warm one upstream. The link observation and the refresh
    /// attempt are sequenced here, at scheduling time, so a reconciliation
    /// that runs before a scheduled refresh starts still wins at commit.
    fn plan_warm(&self, entry: &UpstreamEntry, linked: Option<uuid::Uuid>) -> WarmPlan {
        let mut guard = self.inner.state.lock();
        let state = &mut *guard;
        let ticket = RefreshTicket {
            attempt: state.next_attempt + 1,
            link_seq: state.allocate_link_seq(),
        };
        let plan = match state.runtimes.get_mut(&entry.name) {
            Some(runtime) if runtime.entry == *entry => match runtime.snapshot.clone() {
                Some(snapshot) => {
                    if runtime.linked_instance_id != linked {
                        runtime.observe_link(linked, ticket.link_seq);
                        self.project(entry, &snapshot, linked);
                    }
                    if snapshot.is_fresh(entry.tool_ttl())
                        || runtime.refreshing.is_some()
                        || runtime.in_backoff()
                    {
                        WarmPlan::Ready
                    } else {
                        runtime.refreshing = Some(ticket.attempt);
                        WarmPlan::Background(ticket)
                    }
                }
                None if runtime.in_backoff() => WarmPlan::Ready,
                None => WarmPlan::Cold(ticket),
            },
            _ => WarmPlan::Cold(ticket),
        };
        if !matches!(plan, WarmPlan::Ready) {
            state.next_attempt = ticket.attempt;
        }
        plan
    }

    fn note_timeout(&self, entry: &UpstreamEntry) {
        let mut state = self.inner.state.lock();
        if !self.is_current(entry) {
            return;
        }
        let runtime = state
            .runtimes
            .entry(entry.name.clone())
            .or_insert_with(|| UpstreamRuntime::new(entry));
        runtime.last_failure = Some(Instant::now());
        runtime.last_error_at = Some(SystemTime::now());
        runtime.last_error_kind = Some("upstream-unavailable".to_string());
        runtime.unavailable = Some("upstream discovery timed out".to_string());
    }

    /// Reconcile instance linkage after registry changes without fetching:
    /// snapshots are relinked in place, cold upstreams are left to search.
    /// Pass every known instance (including unreachable ones).
    pub async fn reconcile_links(&self, instances: &[ServiceEntry]) {
        for entry in self.entries().into_iter().filter(|e| e.enabled) {
            let linked = linked_instance_for(&entry, instances);
            let mut guard = self.inner.state.lock();
            let state = &mut *guard;
            let link_seq = state.allocate_link_seq();
            let Some(runtime) = state.runtimes.get_mut(&entry.name) else {
                continue;
            };
            if runtime.entry != entry || runtime.linked_instance_id == linked {
                continue;
            }
            if let Some(snapshot) = runtime.snapshot.clone() {
                runtime.observe_link(linked, link_seq);
                self.project(&entry, &snapshot, linked);
            }
        }
    }

    /// Run `remove` only if `instance_id` is not an enabled upstream, holding
    /// the registry state lock so the decision cannot interleave with a
    /// projection that (re)creates the upstream's slice.
    ///
    /// Registry reconciliation uses this for stale-slice cleanup: upstreams
    /// have no registry row, so without the locked recheck a cleanup that
    /// picked the ID earlier could delete a slice rebuilt after re-enabling.
    pub fn remove_unless_upstream(&self, instance_id: uuid::Uuid, remove: impl FnOnce()) -> bool {
        let _state = self.inner.state.lock();
        if self.is_upstream_instance(instance_id) {
            return false;
        }
        remove();
        true
    }

    /// Unconfigured native bridges currently reported as serving.
    #[must_use]
    pub fn unconfigured_native_bridges(&self, instances: &[ServiceEntry]) -> Vec<Value> {
        let configured = self.entries();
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
            if state != "serving"
                || configured.iter().any(|entry| {
                    entry.dcc_type.eq_ignore_ascii_case(&instance.dcc_type)
                        && same_endpoint(url, &entry.url)
                })
            {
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
        let entries = self.entries();
        let state = self.inner.state.lock();
        entries
            .into_iter()
            .map(|entry| {
                let runtime = state
                    .runtimes
                    .get(&entry.name)
                    .filter(|runtime| runtime.entry == entry);
                let unavailable = runtime.and_then(|r| r.unavailable.as_ref());
                let mut row = entry.redacted();
                row["instance_id"] = json!(upstream_instance_id(&entry.name).to_string());
                row["status"] = json!(if !entry.enabled {
                    "disabled"
                } else if unavailable.is_some() {
                    "unavailable"
                } else {
                    "configured"
                });
                row["available"] = json!(entry.enabled && unavailable.is_none());
                if let Some(snapshot) = runtime.and_then(|r| r.snapshot.as_ref()) {
                    row["tool_count"] = json!(snapshot.tools.len());
                    row["protocol_version"] = json!(snapshot.protocol_version);
                    row["snapshot_age_secs"] = json!(snapshot.fetched_at.elapsed().as_secs());
                }
                if let Some(runtime) = runtime {
                    if let Some(kind) = &runtime.last_error_kind {
                        row["last_error_kind"] = json!(kind);
                    }
                    if let Some(message) = unavailable {
                        row["diagnostic"] = json!(message);
                    }
                }
                row
            })
            .collect()
    }

    /// Whether `instance_id` is an *enabled* federated upstream rather than a
    /// registry row. Registry reconciliation must keep these slices; disabled
    /// upstreams have no slice to keep.
    #[must_use]
    pub fn is_upstream_instance(&self, instance_id: uuid::Uuid) -> bool {
        self.inner
            .config
            .read()
            .upstreams
            .iter()
            .any(|entry| entry.enabled && upstream_instance_id(&entry.name) == instance_id)
    }

    /// Current capability record for `gateway_tool` in `snapshot`.
    ///
    /// Policy checks on the call path use this record so the decision is
    /// made against the exact tool definition that will be dispatched.
    #[must_use]
    pub fn current_record(
        entry: &UpstreamEntry,
        snapshot: &UpstreamSnapshot,
        linked_instance_id: Option<uuid::Uuid>,
        gateway_tool: &str,
    ) -> Option<CapabilityRecord> {
        snapshot
            .records(entry, linked_instance_id)
            .into_iter()
            .find(|record| record.backend_tool == gateway_tool)
    }

    /// Invoke a namespaced upstream tool on an already-resolved snapshot,
    /// applying error → availability mapping.
    pub async fn call_on_snapshot(
        &self,
        entry: &UpstreamEntry,
        snapshot: &UpstreamSnapshot,
        gateway_tool: &str,
        arguments: Value,
        meta: Option<Value>,
    ) -> Result<Value, UpstreamError> {
        // A caller may have resolved `entry` before the upstream was disabled,
        // edited, or removed: re-check right before anything is sent.
        match self.routable_entry(&entry.name) {
            Ok(current) if current == *entry => {}
            Ok(_) => return Err(UpstreamError::NotFound(entry.name.clone())),
            Err(err) => return Err(err),
        }
        if !snapshot
            .tools
            .iter()
            .any(|tool| tool.gateway_name == gateway_tool)
        {
            return Err(UpstreamError::UnknownTool {
                tool: gateway_tool.to_string(),
            });
        }
        let result = call_upstream_tool(
            entry,
            self.inner.timeout,
            snapshot,
            gateway_tool,
            arguments,
            meta,
        )
        .await;
        match result {
            Ok(value) => {
                if let Some(runtime) = self.inner.state.lock().runtimes.get_mut(&entry.name)
                    && runtime.entry == *entry
                {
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
            let mut state = self.inner.state.lock();
            if let Some(runtime) = state.runtimes.get_mut(&entry.name)
                && runtime.entry == *entry
            {
                runtime.last_error_kind = Some(err.kind().to_string());
                runtime.last_error_at = Some(SystemTime::now());
                if err.marks_unavailable() {
                    runtime.unavailable = Some(err.message());
                }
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

enum WarmPlan {
    Ready,
    /// Refresh the stale snapshot in the background with this ticket.
    Background(RefreshTicket),
    /// No snapshot yet: discover now with this ticket.
    Cold(RefreshTicket),
}

/// Outcome of resolving which live DCC adapter owns a native bridge endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeLink {
    /// Not a native upstream, or no serving instance of `entry.dcc_type` claims this endpoint.
    Unlinked,
    /// Unambiguously linked to a single serving instance of `entry.dcc_type`.
    Linked(uuid::Uuid),
    /// Multiple distinct serving instances of `entry.dcc_type` claim this endpoint.
    Ambiguous,
}

/// Resolve the live adapter instance(s) of `entry.dcc_type` that report the
/// same native bridge endpoint (via [`same_endpoint`], preserving path/query case
/// and trailing slashes).
#[must_use]
pub fn resolve_native_link(entry: &UpstreamEntry, instances: &[ServiceEntry]) -> NativeLink {
    if !entry.native {
        return NativeLink::Unlinked;
    }
    let mut matched: Option<uuid::Uuid> = None;
    for instance in instances {
        if instance.metadata.get(META_BRIDGE_STATE).map(String::as_str) != Some("serving") {
            continue;
        }
        if !instance.dcc_type.eq_ignore_ascii_case(&entry.dcc_type) {
            continue;
        }
        let Some(url) = instance.metadata.get(META_BRIDGE_URL) else {
            continue;
        };
        if !same_endpoint(url, &entry.url) {
            continue;
        }
        match matched {
            None => matched = Some(instance.instance_id),
            Some(prev) if prev == instance.instance_id => {}
            Some(_) => return NativeLink::Ambiguous,
        }
    }
    match matched {
        Some(id) => NativeLink::Linked(id),
        None => NativeLink::Unlinked,
    }
}

/// Find the unique live adapter instance that reports the same native bridge
/// endpoint and `dcc_type`. Returns `None` when unlinked or ambiguous.
#[must_use]
pub fn linked_instance_for(
    entry: &UpstreamEntry,
    instances: &[ServiceEntry],
) -> Option<uuid::Uuid> {
    match resolve_native_link(entry, instances) {
        NativeLink::Linked(id) => Some(id),
        NativeLink::Unlinked | NativeLink::Ambiguous => None,
    }
}
