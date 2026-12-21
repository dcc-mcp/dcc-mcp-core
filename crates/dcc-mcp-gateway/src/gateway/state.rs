//! Shared gateway state and helpers.
//!
//! # SRP-compliant sub-state structs (issue #839)
//!
//! Historically [`GatewayState`] grew into a *god object* carrying 24+ fields
//! that mixed discovery, routing, eventing and identity concerns. Issue #839
//! calls for splitting these responsibilities into focused sub-structs so
//! future handlers can accept only the slice of state they actually need
//! (ISP + Dependency Inversion), tests can build just the sub-state they
//! exercise, and merge conflicts shrink.
//!
//! The refactor is intentionally **backwards-compatible**: every field that
//! existed on [`GatewayState`] prior to this change is still reachable from
//! the same `state.<field>` expression, so the 30 files that touch gateway
//! state keep compiling without a rename sweep. The new
//! [`DiscoveryState`] / [`RoutingState`] / [`EventState`] / [`ServerState`]
//! types provide a *typed view* over those fields for code that wants a
//! narrow dependency — they are cheap to construct (plain references / Arc
//! clones) and hold exactly the subset of state that their responsibility
//! implies.
//!
//! ## Responsibility map
//!
//! | Sub-state         | Responsibility                                            |
//! |-------------------|-----------------------------------------------------------|
//! | [`DiscoveryState`]| File registry + staleness / visibility policy             |
//! | [`RoutingState`]  | Backend HTTP, timeout, retry, circuit, and in-flight state |
//! | [`EventState`]    | Event fan-out (broadcast, SSE, subscriptions, event log)  |
//! | [`ServerState`]   | Server identity, protocol negotiation, adapter metadata   |
//!
//! ## Migration strategy
//!
//! * Handlers that still use `state.registry`, `state.stale_timeout`, … work
//!   unchanged — those fields remain `pub` on `GatewayState`.
//! * New handlers and tests should prefer the typed accessors
//!   [`GatewayState::discovery`], [`GatewayState::routing`],
//!   [`GatewayState::events`], [`GatewayState::server`].
//! * The accessors borrow from `self`, so they are allocation-free.
//!
//! See issue #845 for the follow-on Clean-Architecture crate split that
//! builds on these sub-structs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::sync::{RwLock, broadcast, watch};
use uuid::Uuid;

use dcc_mcp_gateway_core::capability_naming::instance_short;
use dcc_mcp_gateway_core::policy::GatewayPolicy;

use super::event_log::EventLog;
use super::http_limits::GatewayIngressState;
use super::http_registration::{
    HttpInstanceRegistry, entry_discovery_mcp_url, entry_has_mcp_endpoint, entry_mcp_url,
    entry_registry_source,
};
use super::instance_diagnostics::{
    EffectiveReadiness, InstanceDiagnostics, InstanceDiagnosticsStore,
};
use super::mdns_registration::MdnsInstanceRegistry;
use super::relay_registration::RelayInstanceRegistry;
use super::resilience::GatewayResilienceState;

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::service_identity::system_time_to_unix_secs;
use dcc_mcp_transport::discovery::types::{
    ServiceEntry, ServiceStatus, instance_status_from_entry,
};

pub use super::instance_resolver::{InstanceResolver, ResolveVia, ResolvedInstance};

pub use super::instance_resolver::{MCP_SESSION_HEADER, REST_SESSION_HEADER, human_instance_label};

use super::middleware::MiddlewareChain;

use super::capability::search_cache::SearchCache;

/// A call that the gateway has forwarded to a backend and is still awaiting.
///
/// Re-exported from [`dcc_mcp_gateway_core::PendingCall`] as part of the
/// Clean-Architecture split (issue #845). The domain type lives in
/// `dcc-mcp-gateway-core`; this re-export keeps the historical
/// `crate::gateway::state::PendingCall` / `crate::gateway::PendingCall`
/// path working for the ~30 files that already import it.
pub use dcc_mcp_gateway_core::PendingCall;

mod registry_cache;
mod views;
pub use registry_cache::RegistrySnapshotCache;
pub(crate) use views::merge_gateway_sources;
pub use views::{DiscoveryState, EventState, RoutingState, ServerState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveInstanceError {
    PrefixTooShort {
        prefix: String,
        min_len: usize,
    },
    NoMatch {
        hint: Option<String>,
        dcc: Option<String>,
    },
    MultipleMatches {
        candidates: Vec<String>,
    },
}

impl fmt::Display for ResolveInstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PrefixTooShort { prefix, min_len } => write!(
                f,
                "prefix-too-short: instance_id prefix '{prefix}' is shorter than {min_len} characters"
            ),
            Self::NoMatch {
                hint: Some(hint), ..
            } => {
                write!(
                    f,
                    "no-live-instance-match: no live instance matches instance_id='{hint}'"
                )
            }
            Self::NoMatch {
                hint: None,
                dcc: Some(dcc),
            } => {
                write!(f, "no-live-instance-match: no live '{dcc}' instance")
            }
            Self::NoMatch {
                hint: None,
                dcc: None,
            } => {
                write!(f, "no-live-instance-match: no live DCC instances")
            }
            Self::MultipleMatches { candidates } => write!(
                f,
                "multiple-instances-match: specify instance_id; candidates=[{}]. \\
                 Pick one by UUID, prefix, or alias; call bind_instance once to pin it \\
                 for the rest of this session so later calls can omit instance_id.",
                candidates.join(", ")
            ),
        }
    }
}

/// Shared state passed to every gateway axum handler.
///
/// This struct owns the concrete fields; [`DiscoveryState`] / [`RoutingState`]
/// / [`EventState`] / [`ServerState`] are *views* constructed on demand via
/// [`Self::discovery`], [`Self::routing`], [`Self::events`], [`Self::server`]
/// (issue #839 — backwards-compatible SRP split).
#[derive(Clone)]
pub struct GatewayState {
    pub registry: Arc<FileRegistry>,
    /// Gateway-level non-blocking snapshot cache for `FileRegistry` reads.
    pub registry_cache: Arc<RegistrySnapshotCache>,
    pub ingress: Arc<GatewayIngressState>,
    /// Gateway-scoped outbound retry policy and per-backend circuit table.
    pub resilience: Arc<GatewayResilienceState>,
    pub http_instance_registry: Arc<parking_lot::RwLock<HttpInstanceRegistry>>,
    pub mdns_instance_registry: Arc<parking_lot::RwLock<MdnsInstanceRegistry>>,
    pub relay_instance_registry: Arc<parking_lot::RwLock<RelayInstanceRegistry>>,
    pub stale_timeout: Duration,
    /// Per-backend request timeout for gateway fan-out calls (issue #314).
    ///
    /// Kept short by default (10s) so a single unresponsive instance does
    /// not stall aggregation, but configurable via
    /// [`McpHttpConfig::backend_timeout_ms`] for workflows with legitimately
    /// long-running backend tools.
    pub backend_timeout: Duration,
    /// Longer timeout applied when the outbound `tools/call` is async-
    /// opted-in (issue #321). Default: `60 s`.
    pub async_dispatch_timeout: Duration,
    /// Gateway wait-for-terminal passthrough timeout (issue #321).
    /// Default: `600 s` (10 minutes).
    pub wait_terminal_timeout: Duration,
    pub server_name: String,
    /// The version string of this gateway instance (e.g. `"0.12.29"`).
    pub server_version: String,
    /// Host the gateway is bound to (issue #419).
    ///
    /// Used together with [`Self::own_port`] to filter this gateway's own
    /// plain-instance row out of fan-out targets — without the filter, a
    /// DCC that wins gateway election would subscribe to its own `/mcp`
    /// endpoint via [`super::sse_subscriber::SubscriberManager`] and every
    /// `tools/list` / `tools/call` fan-out would recurse back into itself.
    pub own_host: String,
    /// Port the gateway's facade listens on (issue #419).
    pub own_port: u16,
    pub http_client: reqwest::Client,
    /// Sending side of the voluntary-yield channel.
    ///
    /// Sending `true` causes the gateway's HTTP server to perform a
    /// graceful shutdown and release the gateway port — allowing a
    /// higher-version challenger to take over.
    pub yield_tx: Arc<watch::Sender<bool>>,
    /// Broadcast channel for server-initiated MCP notifications pushed to SSE clients.
    ///
    /// The gateway's instance-watcher task sends JSON-RPC notification strings here
    /// whenever the set of live DCC instances changes.  Every connected SSE client
    /// (`GET /mcp`) subscribes and forwards the messages to the MCP client.
    ///
    /// Channel capacity 128 is intentionally generous: at a 2-second poll interval,
    /// there will never be more than a handful of pending messages.
    pub events_tx: Arc<broadcast::Sender<String>>,
    /// Protocol version negotiated during the last `initialize` handshake.
    ///
    /// `None` until the first client calls `initialize`.  Used so that the
    /// gateway can adapt its behaviour (e.g. `outputSchema` inclusion) to the
    /// client's supported protocol version.
    pub protocol_version: Arc<RwLock<Option<String>>>,
    /// Per-session resource subscriptions.
    ///
    /// Key = `Mcp-Session-Id`, value = set of subscribed URIs.
    /// Populated by `resources/subscribe` and pruned by `resources/unsubscribe`.
    pub resource_subscriptions: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    /// MCP initialize client attribution keyed by `Mcp-Session-Id`.
    ///
    /// The store is bounded and only keeps protocol client identity fields, so
    /// later calls can be attributed without persisting raw request bodies.
    pub client_attribution: Arc<super::ClientAttributionStore>,
    /// In-flight forwarded tool calls so that `notifications/cancelled` can be
    /// routed to the correct backend.
    ///
    /// Key = gateway-side JSON-RPC request `id` (serialised to string).
    /// Value = backend URL + the request id used when talking to that backend.
    pub pending_calls: Arc<RwLock<HashMap<String, PendingCall>>>,
    /// Backend SSE multiplexer (#320).
    ///
    /// Each live backend gets a long-lived SSE subscription; incoming
    /// `notifications/progress` / `$/dcc.jobUpdated` /
    /// `$/dcc.workflowUpdated` are routed to the originating client
    /// session via `progressToken` and `job_id` correlation.
    pub subscriber: super::sse_subscriber::SubscriberManager,
    /// Allow instances with `dcc_type == "unknown"` to expose their tools
    /// and be selectable via `connect_to_dcc` (issue #555).
    ///
    /// When `false` (default), `live_instances` filters them out.
    pub allow_unknown_tools: bool,
    /// Gateway-scoped dynamic capability policy.
    pub policy: Arc<GatewayPolicy>,
    /// Adapter package version (e.g. `dcc_mcp_maya = "0.3.0"`) advertised
    /// by this gateway on its `__gateway__` sentinel and used by the
    /// version-aware election comparison (issue maya#137).
    pub adapter_version: Option<String>,
    /// DCC type the adapter is bound to (e.g. `"maya"`) — drives the
    /// real-DCC vs `"unknown"` tiebreaker in gateway election
    /// (issue maya#137).
    pub adapter_dcc: Option<String>,

    /// Gateway-scoped capability index (issue #653). Populated by the
    /// refresh loop and queried by the REST / MCP dynamic-capability
    /// wrappers (#654 / #655).
    ///
    /// `Arc` so every handler can hold an owned, cheaply-cloned
    /// reference; the inner `RwLock` is held only for the
    /// milliseconds it takes to swap a single instance's slice.
    pub capability_index: Arc<super::capability::CapabilityIndex>,

    /// LRU cache for hot search queries (PIP-2471).
    ///
    /// Shared via `Arc` so handlers and refresh paths can invalidate
    /// it when the capability index changes.
    pub search_cache: Arc<SearchCache>,

    /// Session-scoped default-instance resolver (RFC-0007 §3.1).
    ///
    /// Remembers which instance each `(session, dcc_type)` pair last used so
    /// a caller that omits `instance_id` keeps landing on the same process
    /// instead of being asked to disambiguate on every call. Shared via `Arc`
    /// because [`GatewayState`] is cloned per request.
    pub instance_resolver: Arc<super::instance_resolver::InstanceResolver>,

    /// Contention event log (issue #766).
    ///
    /// Append-only JSONL ring buffer (bounded to [`EventLog::CAPACITY`]).
    /// Exposed as the MCP resource `resources://gateway/events`.
    /// Also drives Prometheus counters when the `prometheus` feature is on.
    pub event_log: Arc<EventLog>,

    /// Prometheus contention counters (issue #766).
    ///
    /// Compiled only when `prometheus` feature is enabled. Shared via `Arc`
    /// so both `tasks.rs` (instrumentation points) and `metrics.rs`
    /// (endpoint handler) refer to the same registered counter objects.
    #[cfg(feature = "prometheus")]
    pub gateway_metrics: Arc<super::event_log::GatewayMetrics>,

    /// Pluggable middleware chain applied to every `tools/call` dispatch
    /// (issue #770). Empty by default; operators register middlewares via
    /// [`GatewayConfig::middleware_chain`] or the builder API.
    pub middleware_chain: Arc<MiddlewareChain>,

    /// Cached per-instance readiness + last call error (#1076).
    pub instance_diagnostics: Arc<InstanceDiagnosticsStore>,

    /// Opt-in development traffic capture (RFC 0003 P0).
    pub traffic_capture: Arc<super::traffic::TrafficCapture>,

    /// Search-quality telemetry store used by admin/debug APIs and metrics.
    pub search_telemetry: Arc<super::search_telemetry::SearchTelemetryStore>,

    /// Whether stable gateway `/v1/debug/*` routes are mounted on this router.
    ///
    /// The routes require the `admin` feature at compile time and an AdminState
    /// at runtime. OpenAPI generation reads this so the published contract does
    /// not advertise routes disabled by `--no-admin` / `admin_enabled = false`.
    pub debug_routes_enabled: bool,

    /// Bearer-token authentication for the HTTP registration plane (#1365).
    ///
    /// Defaults to [`super::security::GatewayAuth::disabled()`], which
    /// preserves the existing zero-auth behaviour. Operators opt in by
    /// supplying a populated [`super::security::GatewayAuth`] through
    /// [`super::config::GatewayConfig::auth`].
    pub auth: Arc<super::security::GatewayAuth>,

    /// URL to fetch the update manifest JSON from (gateway-controlled auto-update).
    ///
    /// `None` disables the `/v1/update/*` endpoints.
    pub update_manifest_url: Option<String>,

    /// Runtime lifecycle policy advertised by diagnostics for the standalone
    /// gateway daemon. Embedded gateway paths keep the default non-persistent
    /// policy; daemon mode overrides this from CLI/env configuration.
    pub gateway_persist: bool,
    pub gateway_idle_timeout_secs: u64,

    /// Reserved semantic-search configuration compatibility flag.
    ///
    /// `mode=hybrid` currently always falls back to the canonical fuzzy scorer.
    pub semantic_search_enabled: bool,

    /// SQLite persistence lane for tool-call events, sessions, and
    /// session events.
    ///
    /// `None` when the `admin-persist-sqlite` feature is off or when
    /// `--no-admin` is passed.
    #[cfg(feature = "admin-persist-sqlite")]
    pub admin_sqlite_lane: Option<crate::gateway::admin::sqlite_lane::AdminSqliteLane>,

    /// Optional non-blocking `dcc-buddy` companion IPC client (`< 2 ns` no-op when absent).
    pub buddy: agent_buddy_client::BuddyClient,

    /// Federated external MCP upstreams (vendor-native bridges such as the
    /// Maya 2027 MCP bridge). Empty by default: no upstream is contacted and
    /// no behaviour changes until an operator imports one.
    pub upstreams: Arc<super::upstream::UpstreamHandle>,
}

impl GatewayState {
    /// Override the `dcc-buddy` client (primarily for deterministic integration tests).
    #[must_use]
    pub fn with_buddy_client(mut self, buddy: agent_buddy_client::BuddyClient) -> Self {
        self.buddy = buddy;
        self
    }

    /// Attach a pre-built upstream registry (tests use this to point at a mock).
    #[must_use]
    pub fn with_upstreams(mut self, upstreams: Arc<super::upstream::UpstreamHandle>) -> Self {
        self.upstreams = upstreams;
        self
    }
    // ── Sub-state accessors (issue #839) ───────────────────────────────────
    //
    // These return zero-cost typed views over the subset of fields each
    // responsibility needs. New handlers should prefer these accessors so
    // that their signatures advertise exactly which slice of gateway state
    // they touch.

    /// Typed discovery view (registry + staleness + visibility policy).
    pub fn discovery(&self) -> DiscoveryState<'_> {
        DiscoveryState {
            registry: &self.registry,
            registry_cache: &self.registry_cache,
            http_instance_registry: &self.http_instance_registry,
            mdns_instance_registry: &self.mdns_instance_registry,
            relay_instance_registry: &self.relay_instance_registry,
            stale_timeout: self.stale_timeout,
            allow_unknown_tools: self.allow_unknown_tools,
            own_host: &self.own_host,
            own_port: self.own_port,
        }
    }

    /// Typed routing view (HTTP client + timeouts + pending-call table).
    pub fn routing(&self) -> RoutingState<'_> {
        RoutingState {
            http_client: &self.http_client,
            resilience: &self.resilience,
            backend_timeout: self.backend_timeout,
            async_dispatch_timeout: self.async_dispatch_timeout,
            wait_terminal_timeout: self.wait_terminal_timeout,
            pending_calls: &self.pending_calls,
            subscriber: &self.subscriber,
            middleware_chain: &self.middleware_chain,
        }
    }

    /// Typed eventing view (broadcast + subscriptions + capability index +
    /// event log).
    pub fn events(&self) -> EventState<'_> {
        EventState {
            events_tx: &self.events_tx,
            resource_subscriptions: &self.resource_subscriptions,
            capability_index: &self.capability_index,
            event_log: &self.event_log,
        }
    }

    /// MCP URL for this gateway process.
    #[must_use]
    pub fn gateway_mcp_url(&self) -> String {
        format!("http://{}:{}/mcp", self.own_host, self.own_port)
    }

    /// Return the unified SSOT node lifecycle store.
    #[must_use]
    pub fn node_state(&self) -> std::sync::Arc<super::node_state::NodeStateStore> {
        self.instance_diagnostics.node_state()
    }

    /// Reconcile the node lifecycle state store against current merged discovery entries.
    pub async fn reconcile_node_state(&self) -> Vec<super::node_state::NodeTransitionEvent> {
        let entries = self.all_instances_async().await;
        self.instance_diagnostics.node_state().reconcile(
            &entries,
            self.stale_timeout,
            &self.instance_diagnostics,
            &self.resilience,
            &self.capability_index,
        )
    }

    /// Serialize a registry row with optional cached diagnostics (#1076).
    #[must_use]
    pub fn instance_json(&self, e: &ServiceEntry) -> Value {
        let snap = self.capability_index.snapshot_arc();
        self.instance_json_with_snapshot(e, &snap)
    }

    /// Serialize a registry row reusing an already-acquired [`IndexSnapshot`].
    #[must_use]
    pub fn instance_json_with_snapshot(
        &self,
        e: &ServiceEntry,
        snap: &crate::gateway::capability::IndexSnapshot,
    ) -> Value {
        let diag = self.instance_diagnostics.get(&e.instance_id);
        let mut row = entry_to_json(e, self.stale_timeout, diag.as_ref());
        row["capabilities"] =
            super::capability_projection::capabilities_json(e, snap, self.policy.as_ref());
        row["transport"] = super::capability_projection::transport_ready_json(&row);
        row["dispatch_ready"] = super::capability_projection::dispatch_ready_json(&row);
        let ui_control = ui_control_diagnostics(e, snap);
        if !row.get("diagnostics").is_some_and(Value::is_object) {
            row["diagnostics"] = json!({});
        }
        row["diagnostics"]["ui_control"] = ui_control;
        row
    }

    /// Typed server-identity view (server/adapter metadata, protocol
    /// version, yield channel).
    pub fn server(&self) -> ServerState<'_> {
        ServerState {
            server_name: &self.server_name,
            server_version: &self.server_version,
            protocol_version: &self.protocol_version,
            adapter_version: self.adapter_version.as_deref(),
            adapter_dcc: self.adapter_dcc.as_deref(),
            yield_tx: &self.yield_tx,
        }
    }

    /// Return all instances that are live (not stale, not shutting down/unreachable).
    ///
    /// The `__gateway__` sentinel row is **always** excluded — it is bookkeeping
    /// for gateway election, not an addressable DCC instance.  Including it in
    /// user-facing tool output (`list_dcc_instances`, `get_dcc_instance`,
    /// `connect_to_dcc`) would confuse agents and break the `mcp_url` contract
    /// (the sentinel's host:port points at the gateway facade, not a real DCC).
    ///
    /// The gateway's **own plain-instance row** is also excluded (issue #419).
    /// When a DCC process (e.g. Maya) wins gateway election it keeps both the
    /// sentinel and a regular `"maya"` row; exposing its own row here would
    /// cause the facade to fan `tools/list` / `tools/call` back into itself.
    pub fn live_instances(&self, registry: &FileRegistry) -> Vec<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery().live_instances(registry)
    }

    pub async fn live_instances_async(&self) -> Vec<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery().live_instances_async().await
    }

    /// Resolve a single live instance by UUID in O(1) without cloning the full
    /// live instance list.
    pub async fn resolve_live_instance_async(&self, instance_id: Uuid) -> Option<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery()
            .resolve_live_instance_async(instance_id)
            .await
    }

    /// Resolve a single known instance (including stale/unreachable/booting)
    /// by UUID without cloning the full instance list.
    pub async fn resolve_known_instance_async(&self, instance_id: Uuid) -> Option<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery()
            .resolve_known_instance_async(instance_id)
            .await
    }

    /// Return every parseable registry row that an operator-facing tool
    /// (e.g. `list_dcc_instances`) should expose, regardless of liveness.
    ///
    /// Issue maya#138: the previous implementation reused [`live_instances`],
    /// which silently dropped stale, shutting-down, and `dcc_type == "unknown"`
    /// rows.  Operators eyeballing the registry directory then saw three
    /// sentinels but only one row in the tool output, with no signal as to
    /// why the others vanished.  The expanded view excludes only the bookkeeping
    /// `__gateway__` sentinel and the gateway's own self row, so callers can
    /// render a full picture and downgrade stale entries via the surface
    /// `status` field instead.
    pub fn all_instances(&self, registry: &FileRegistry) -> Vec<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery().all_instances(registry)
    }

    pub async fn all_instances_async(&self) -> Vec<ServiceEntry> {
        self.prune_expired_http_instances();
        self.discovery().all_instances_async().await
    }

    /// Resolve a user-provided instance hint against the shared live-instance view.
    ///
    /// Session-unaware: never applies or records a sticky binding. Prefer
    /// [`Self::resolve_instance_for_session`] on request paths that know the
    /// caller's session id.
    pub fn resolve_instance(
        &self,
        registry: &FileRegistry,
        instance_hint: Option<&str>,
        dcc_filter: Option<&str>,
    ) -> Result<ServiceEntry, ResolveInstanceError> {
        let candidates: Vec<ServiceEntry> = self
            .live_instances(registry)
            .into_iter()
            .filter(|e| dcc_filter.is_none_or(|f| e.dcc_type.eq_ignore_ascii_case(f)))
            .collect();
        resolve_instance_candidates(
            candidates,
            instance_hint,
            dcc_filter,
            None,
            Some(&self.instance_resolver),
        )
        .map(|resolved| resolved.entry)
    }

    pub async fn resolve_instance_async(
        &self,
        instance_hint: Option<&str>,
        dcc_filter: Option<&str>,
    ) -> Result<ServiceEntry, ResolveInstanceError> {
        let candidates = self
            .live_instances_async()
            .await
            .into_iter()
            .filter(|e| dcc_filter.is_none_or(|f| e.dcc_type.eq_ignore_ascii_case(f)))
            .collect();
        resolve_instance_candidates(
            candidates,
            instance_hint,
            dcc_filter,
            None,
            Some(&self.instance_resolver),
        )
        .map(|resolved| resolved.entry)
    }

    /// Resolve an instance for a caller whose session identity is known.
    ///
    /// This is the request-path entry point for RFC-0007 §3.1. When the caller
    /// omits the instance and several live candidates match, the choice is
    /// deterministic *and* remembered: bound > sticky > single > newest. The
    /// returned [`ResolvedInstance`] also records whether a previously pinned
    /// instance had died, so the response can report the switch instead of
    /// silently using something else.
    pub async fn resolve_instance_for_session(
        &self,
        instance_hint: Option<&str>,
        dcc_filter: Option<&str>,
        session_key: Option<&str>,
    ) -> Result<ResolvedInstance, ResolveInstanceError> {
        let candidates = self
            .live_instances_async()
            .await
            .into_iter()
            .filter(|e| dcc_filter.is_none_or(|f| e.dcc_type.eq_ignore_ascii_case(f)))
            .collect();
        let resolved = resolve_instance_candidates(
            candidates,
            instance_hint,
            dcc_filter,
            session_key,
            Some(&self.instance_resolver),
        )?;
        // Remember what this session used, so the next call that omits the
        // instance lands on the same process. Recording also refreshes the
        // TTL, which keeps an active conversation from being evicted mid-session.
        if let Some(session) = session_key.map(str::trim).filter(|key| !key.is_empty()) {
            let dcc_key = resolved.entry.dcc_type.to_ascii_lowercase();
            self.instance_resolver
                .record(session, &dcc_key, resolved.entry.instance_id);
        }
        Ok(resolved)
    }

    /// Return operator-facing registry rows with dead owner/host entries pruned.
    ///
    /// Issue #719: before this method existed, `list_dcc_instances` could
    /// return rows whose owning service or bound DCC host had already exited — for up to
    /// `stale_timeout_secs` (default 30 s) after the process died, or
    /// indefinitely if no gateway process was running the periodic sweep.
    /// Agents then routed `call_tool` / `acquire_dcc_instance` to a dead
    /// backend and hit connection-refused.
    ///
    /// This is a self-healing read path: every call consults
    /// [`FileRegistry::read_alive`] which checks the service sentinel (or
    /// legacy `pid` fallback) plus any explicit `host_pid`, and evicts dead
    /// rows from both the in-memory view and on-disk `services.json` before
    /// returning. The same
    /// sentinel / self-row filters that [`Self::all_instances`] uses are
    /// applied after the prune so the caller sees the identical view
    /// minus the zombies.
    ///
    /// Fail-open contract (#227): legacy rows with neither a sentinel nor PID
    /// are considered alive and survive the prune. `FileRegistry::read_alive`
    /// enforces this internally; we do not re-check it here.
    ///
    /// Returns `(alive_entries, evicted_count)`. `evicted_count` is the
    /// total number of dead-PID rows the registry dropped — callers can
    /// surface it so operators notice when a backend crashed without
    /// deregistering. Note that the count reflects every dead row the
    /// registry held, not just rows that would have passed the gateway's
    /// own filters (e.g. a zombie `__gateway__` sentinel still bumps the
    /// count even though it is filtered out of the returned slice).
    pub fn read_alive_instances(
        &self,
        registry: &FileRegistry,
    ) -> dcc_mcp_transport::TransportResult<(Vec<ServiceEntry>, usize)> {
        self.prune_expired_http_instances();
        self.discovery().read_alive_instances(registry)
    }

    pub async fn read_alive_instances_async(
        &self,
    ) -> dcc_mcp_transport::TransportResult<(Vec<ServiceEntry>, usize)> {
        self.prune_expired_http_instances();
        self.discovery().read_alive_instances_async().await
    }

    fn prune_expired_http_instances(&self) {
        let now = std::time::SystemTime::now();
        if !self.http_instance_registry.read().has_expired(now) {
            return;
        }
        let expired = self.http_instance_registry.write().prune_expired(now);
        for instance_id in expired {
            self.capability_index
                .remove_instance_with_status(instance_id, "heartbeat-timeout");
        }
    }
}

/// Minimum length of an instance UUID prefix accepted by the read path.
/// Shared with `completion/complete` so advertised concrete references match
/// what the resource read path will actually resolve.
pub(crate) const MIN_PREFIX_LEN: usize = 4;

/// Shared resolver shared by the `Arc`-free and async entry points.
///
/// When `session_key` is `None` the sticky/bound rungs of the ladder are
/// skipped entirely rather than falling back to a shared default key —
/// otherwise two unrelated clients would pin each other's instance.
pub(crate) fn resolve_instance_candidates(
    candidates: Vec<ServiceEntry>,
    instance_hint: Option<&str>,
    dcc_filter: Option<&str>,
    session_key: Option<&str>,
    resolver: Option<&InstanceResolver>,
) -> Result<ResolvedInstance, ResolveInstanceError> {
    if let Some(raw_hint) = instance_hint.map(str::trim).filter(|hint| !hint.is_empty()) {
        // An alias registered by `bind_instance(alias = "main")` is resolved
        // before UUID/prefix matching so a friendly name never collides with a
        // hex prefix by accident.
        let alias_hit = session_key
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .zip(resolver)
            .and_then(|(session, resolver)| resolver.resolve_alias(session, raw_hint));
        if let Some((_, instance_id)) = alias_hit
            && let Some(entry) = candidates.iter().find(|e| e.instance_id == instance_id)
        {
            return Ok(ResolvedInstance {
                entry: entry.clone(),
                via: ResolveVia::Bound,
                previous_instance_id: None,
            });
        }
        if let Ok(uuid) = Uuid::parse_str(raw_hint) {
            return candidates
                .into_iter()
                .find(|e| e.instance_id == uuid)
                .map(|entry| ResolvedInstance {
                    entry,
                    via: ResolveVia::Explicit,
                    previous_instance_id: None,
                })
                .ok_or_else(|| ResolveInstanceError::NoMatch {
                    hint: Some(raw_hint.to_string()),
                    dcc: dcc_filter.map(str::to_string),
                });
        }
        let hint = raw_hint.to_ascii_lowercase();
        if hint.len() < MIN_PREFIX_LEN {
            return Err(ResolveInstanceError::PrefixTooShort {
                prefix: raw_hint.to_string(),
                min_len: MIN_PREFIX_LEN,
            });
        }
        let matches: Vec<ServiceEntry> = candidates
            .into_iter()
            .filter(|e| e.instance_id.simple().to_string().starts_with(&hint))
            .collect();
        return match matches.as_slice() {
            [] => Err(ResolveInstanceError::NoMatch {
                hint: Some(raw_hint.to_string()),
                dcc: dcc_filter.map(str::to_string),
            }),
            [entry] => Ok(ResolvedInstance {
                entry: entry.clone(),
                via: ResolveVia::Explicit,
                previous_instance_id: None,
            }),
            _ => Err(ResolveInstanceError::MultipleMatches {
                candidates: matches.iter().map(instance_candidate).collect(),
            }),
        };
    }
    // No hint: run the RFC-0007 §3.1 ladder (bound > sticky > single > newest).
    let outcome = match resolver {
        Some(resolver) => resolver.resolve(candidates, dcc_filter, session_key),
        // No resolver wired (unit tests / standalone callers): keep the
        // historical deterministic behaviour — single wins, otherwise the
        // newest registration.
        None => fallback_resolve(candidates),
    };
    outcome.map_err(|candidates| {
        if candidates.is_empty() {
            ResolveInstanceError::NoMatch {
                hint: None,
                dcc: dcc_filter.map(str::to_string),
            }
        } else {
            ResolveInstanceError::MultipleMatches {
                candidates: candidates.iter().map(instance_candidate).collect(),
            }
        }
    })
}

/// Deterministic pick used when no [`InstanceResolver`] is wired.
fn fallback_resolve(
    mut candidates: Vec<ServiceEntry>,
) -> Result<ResolvedInstance, Vec<ServiceEntry>> {
    match candidates.as_slice() {
        [] => Err(candidates),
        [_] => Ok(ResolvedInstance {
            entry: candidates.remove(0),
            via: ResolveVia::Single,
            previous_instance_id: None,
        }),
        _ => {
            candidates.sort_by(|a, b| {
                b.registered_at
                    .cmp(&a.registered_at)
                    .then_with(|| a.instance_id.cmp(&b.instance_id))
            });
            Ok(ResolvedInstance {
                entry: candidates.remove(0),
                via: ResolveVia::Newest,
                previous_instance_id: None,
            })
        }
    }
}

/// Human-readable candidate label (`dcc:short8 (human label)`).
///
/// Candidates are also what an error message shows the user, so they lead with
/// something a person can act on instead of a bare UUID.
fn instance_candidate(entry: &ServiceEntry) -> String {
    format!(
        "{}:{} ({})",
        entry.dcc_type,
        entry_to_short(&entry.instance_id),
        super::instance_resolver::human_instance_label(entry),
    )
}

fn entry_to_short(instance_id: &Uuid) -> String {
    instance_id.simple().to_string()[..8].to_string()
}

fn first_metadata_value<'a>(
    metadata: &'a HashMap<String, String>,
    keys: &[&str],
) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| metadata.get(*key).map(String::as_str))
        .find(|value| !value.trim().is_empty())
}

fn metadata_bool(metadata: &HashMap<String, String>, key: &str) -> bool {
    metadata
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

fn lifecycle_json(e: &ServiceEntry) -> Value {
    let role = e
        .metadata
        .get("dcc_mcp_role")
        .map(String::as_str)
        .unwrap_or("runtime");
    let sidecar_pid = e
        .metadata
        .get("sidecar_pid")
        .and_then(|value| value.parse::<u32>().ok());
    let restart_command =
        first_metadata_value(&e.metadata, &["restart_command", "dcc_mcp_restart_command"]);
    let launch_command =
        first_metadata_value(&e.metadata, &["launch_command", "dcc_mcp_launch_command"]);
    let owner = first_metadata_value(
        &e.metadata,
        &[
            "owner",
            "test_owner",
            "dcc_mcp_owner",
            "dcc_mcp_test_owner",
            "dcc_mcp.owner",
        ],
    );
    let session = first_metadata_value(
        &e.metadata,
        &[
            "session",
            "test_session",
            "dcc_mcp_session",
            "dcc_mcp_test_session",
            "dcc_mcp.session",
        ],
    );
    let safe_stop_url = first_metadata_value(
        &e.metadata,
        &[
            "safe_stop_url",
            "dcc_mcp_safe_stop_url",
            "dcc_mcp.safe_stop_url",
            "stop_url",
        ],
    );
    let safe_stop_method = first_metadata_value(
        &e.metadata,
        &[
            "safe_stop_method",
            "dcc_mcp_safe_stop_method",
            "dcc_mcp.safe_stop_method",
        ],
    )
    .unwrap_or("POST");
    let install_root = first_metadata_value(
        &e.metadata,
        &[
            "install_root",
            "adapter_root",
            "adapter_install_root",
            "package_root",
            "root_path",
        ],
    );

    json!({
        "role": role,
        "owner": owner,
        "session": session,
        "pid": e.pid,
        "service_pid": e.pid,
        "host_pid": e.host_pid,
        "dcc_pid": e.host_pid,
        "host_bound": e.host_pid.is_some(),
        "instance_type": e.instance_type(),
        "sidecar_pid": sidecar_pid,
        "supports_safe_stop": sidecar_pid.is_some() || safe_stop_url.is_some(),
        "safe_stop_url": safe_stop_url,
        "safe_stop_method": safe_stop_method,
        "restartable": sidecar_pid.is_some() || restart_command.is_some() || launch_command.is_some(),
        "restart_command": restart_command,
        "launch_command": launch_command,
        "install_root": install_root,
    })
}

fn gateway_json(e: &ServiceEntry) -> Value {
    let runtime_mode = first_metadata_value(&e.metadata, &["gateway_runtime_mode"]);
    let guardian_enabled = metadata_bool(&e.metadata, "gateway_guardian_enabled");
    let recovery_driver = first_metadata_value(&e.metadata, &["gateway_recovery_driver"])
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if guardian_enabled {
                "daemon_guardian".to_string()
            } else if runtime_mode == Some("embedded-fallback") {
                "embedded_election".to_string()
            } else {
                "none".to_string()
            }
        });
    let registration_refresh_mode =
        first_metadata_value(&e.metadata, &["registration_refresh_mode"]).unwrap_or_else(|| {
            match entry_registry_source(e) {
                "http" => "http_ttl_heartbeat",
                "relay" => "relay_poll",
                "mdns" => "mdns_discovery",
                _ => "file_registry_heartbeat",
            }
        });

    json!({
        "runtime_mode": runtime_mode,
        "guardian_enabled": guardian_enabled,
        "recovery_driver": recovery_driver,
        "registration_refresh_mode": registration_refresh_mode,
    })
}

fn dispatch_json(
    e: &ServiceEntry,
    stale: bool,
    diagnostics: Option<&InstanceDiagnostics>,
) -> Value {
    let dispatch_status = first_metadata_value(&e.metadata, &["dispatch_status"])
        .map(|value| value.trim().to_ascii_lowercase());
    // Declared dispatch readiness is only a claim. The cached HTTP readiness
    // probe is the observation that decides whether the adapter is actually
    // usable right now (#3119): a registered, process-alive adapter whose
    // readiness endpoint is unreachable must not look dispatchable.
    let effective = EffectiveReadiness::from_diagnostics(diagnostics);
    let ready = dispatch_status.as_deref() == Some("ready")
        && entry_has_mcp_endpoint(e)
        && matches!(e.status, ServiceStatus::Available | ServiceStatus::Busy)
        && !stale
        && !effective.is_not_ready();
    let ready_value = if dispatch_status.is_some() {
        Value::Bool(ready)
    } else {
        Value::Null
    };

    let mut row = json!({
        "reported": dispatch_status.is_some(),
        "status": dispatch_status.as_deref().unwrap_or("not_reported"),
        "ready": ready_value,
        "ready_at_unix": first_metadata_value(&e.metadata, &["dispatch_ready_at_unix"]),
        "host_rpc_uri": first_metadata_value(&e.metadata, &["host_rpc_uri"]),
        "host_rpc_scheme": first_metadata_value(&e.metadata, &["host_rpc_scheme"]),
        "failure_stage": first_metadata_value(&e.metadata, &["failure_stage"]),
        "failure_reason": first_metadata_value(&e.metadata, &["failure_reason"]),
        // Kept distinct from the declared `status` and the registry `status`:
        // readiness is what the last HTTP probe observed, not what the entry
        // registered or declared. `unknown` means no probe has reported yet.
        "readiness_status": effective.label(),
    });
    if let Some(reason) = effective.reason() {
        row["readiness_reason"] = Value::String(reason.to_string());
    }
    row
}

/// Build the unified `instance_status` block per ADR 018.
///
/// This is the canonical status representation. The legacy `dispatch` sub-object
/// is kept alongside it for backward compatibility and will be removed in a
/// future release.
fn instance_status_json(e: &ServiceEntry, stale: bool) -> Value {
    let is = instance_status_from_entry(e, stale);
    json!({
        "status": is.status.to_string(),
        "dispatch_status": is.dispatch_status.to_string(),
        "retryable": is.retryable,
        "recommended_next_action": is.recommended_next_action,
    })
}

fn ui_control_diagnostics(
    e: &ServiceEntry,
    snap: &crate::gateway::capability::IndexSnapshot,
) -> Value {
    let explicit_status = first_metadata_value(
        &e.metadata,
        &[
            "ui_control.status",
            "dcc_mcp_ui_control_status",
            "dcc_mcp.ui_control.status",
        ],
    )
    .map(|value| value.trim().to_ascii_lowercase());
    let explicit_reason = first_metadata_value(
        &e.metadata,
        &[
            "ui_control.reason",
            "dcc_mcp_ui_control_reason",
            "dcc_mcp.ui_control.reason",
        ],
    );

    let mut tools: Vec<String> = snap
        .records_for_instance(e.instance_id)
        .filter(|record| record.loaded)
        .filter(|record| record.callable_id.starts_with("ui_control__"))
        .map(|record| record.callable_id.clone())
        .collect();
    tools.sort();
    tools.dedup();

    let status = match explicit_status.as_deref() {
        Some("disabled") | Some("disabled_by_policy") | Some("policy_disabled") => {
            "disabled_by_policy"
        }
        Some("available") => "available",
        Some("unavailable") => "unavailable",
        _ if tools.is_empty() => "unavailable",
        _ => "available",
    };

    json!({
        "status": status,
        "tools": tools,
        "reason": explicit_reason,
    })
}

/// Serialize a `ServiceEntry` to a JSON `Value` suitable for gateway responses.
///
/// The returned object always contains every field so that MCP clients can
/// display a rich disambiguation prompt when multiple instances of the same
/// DCC type are live at the same time.
///
/// Issue maya#138: when the entry is past `stale_timeout` the surface
/// `status` field is reported as `"stale"` so operators inspecting
/// `list_dcc_instances` can immediately tell why a registry row is no
/// longer routable.  The original `ServiceStatus` is preserved verbatim
/// when the row is still live, and the redundant `stale: bool` field is
/// kept for clients that prefer to branch on a boolean.
pub fn entry_to_json(
    e: &ServiceEntry,
    stale_timeout: Duration,
    diagnostics: Option<&InstanceDiagnostics>,
) -> Value {
    let stale = e.is_stale(stale_timeout) || e.status == ServiceStatus::Stale;
    let status = if stale {
        "stale".to_string()
    } else {
        e.status.to_string()
    };
    let source_meta = e
        .extras
        .get("source_meta")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut row = json!({
        "instance_id":     e.instance_id.to_string(),
        "instance_short":  instance_short(&e.instance_id),
        // Derived `{dcc}@{version}-{short8}` (RFC #998 Addendum B).
        // Agents reading gateway://instances see DCC + version + short
        // ID inline without cross-referencing three separate fields.
        "display_id":      e.display_id(),
        "dcc_type":        e.dcc_type,
        "host":            e.host,
        "port":            e.port,
        "mcp_url":         entry_mcp_url(e),
        "discovery_mcp_url": entry_discovery_mcp_url(e),
        "source":          entry_registry_source(e),
        "source_meta":     source_meta,
        "status":          status,
        // ── document / scene ───────────────────────────────────────────────
        // `scene` is the active / primary document (same field as before).
        // `documents` is the full list for multi-document apps (Photoshop etc.).
        "scene":           e.scene,
        "documents":       e.documents,
        // ── disambiguation helpers ─────────────────────────────────────────
        // Both fields are null when not set; agents should skip null values
        // when building the disambiguation prompt for users.
        "pid":             e.pid,
        "host_pid":        e.host_pid,
        "display_name":    e.display_name,
        // ── identity / lineage envelope (RFC-0007 §3.2) ───────────────────
        // Null when the producer predates the envelope; consumers must treat
        // null as *unknown*, never as "same launch" (see
        // `ServiceEntry::same_launch`). `started_at` is Unix seconds so the
        // projection stays platform-neutral like the other timestamps here.
        "launch_id":       e.launch_id,
        "parent_pid":      e.parent_pid,
        "role":            e.role,
        "started_at":      system_time_to_unix_secs_for_json(e.started_at),
        // ── misc ───────────────────────────────────────────────────────────
        "version":         e.version,
        "adapter_version": e.adapter_version,
        "adapter_dcc":     e.adapter_dcc,
        "lifecycle":       lifecycle_json(e),
        "gateway":         gateway_json(e),
        "instance_status": instance_status_json(e, stale),
        "dispatch":        dispatch_json(e, stale, diagnostics),
        "metadata":        e.metadata,
        "pool": {
            "capacity": e.capacity,
            "lease_owner": e.lease_owner,
            "current_job_id": e.current_job_id,
            "lease_expires_at": e.lease_expires_at
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
            "available": !stale && e.status == ServiceStatus::Available && e.lease_owner.is_none(),
        },
        "stale":           stale,
    });
    // ── host execution readiness (issue #1331, #2420) ──────────────────────
    //
    // Always include this summary so admin/agent surfaces can branch on a
    // single string without parsing the nested `diagnostics.readiness`
    // block. Status is `unknown` when no readiness probe has reported yet.
    //
    // Sidecar-dispatch instances (e.g. 3ds Max per_dcc_sidecar) only need
    // dispatcher + dcc; host_execution_bridge and main_thread_executor are
    // not required for sidecar dispatch (PIP-2420).
    let uses_sidecar = super::http_registration::entry_uses_sidecar_dispatch(e);
    let host_exec = super::instance_diagnostics::HostExecutionStatus::from_diagnostics(
        diagnostics,
        uses_sidecar,
    );
    let missing_bits =
        super::instance_diagnostics::HostExecutionStatus::missing_bits(diagnostics, uses_sidecar);
    row["host_execution"] = json!({
        "status": host_exec.label(),
        "missing_bits": missing_bits,
        "uses_sidecar_dispatch": uses_sidecar,
    });
    if let Some(diag) = diagnostics.filter(|d| {
        d.readiness.is_some() || d.last_error.is_some() || d.probed_at_unix_secs.is_some()
    }) {
        row["diagnostics"] =
            super::instance_diagnostics::InstanceDiagnosticsStore::to_json_value(diag);
    }
    row
}

/// Project an optional `SystemTime` row field as Unix seconds, or `null`.
fn system_time_to_unix_secs_for_json(time: Option<SystemTime>) -> Value {
    time.and_then(system_time_to_unix_secs)
        .map_or(Value::Null, Value::from)
}

/// Count instance rows by their additive `source` field.
pub(crate) fn instance_source_counts(rows: &[Value]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for source in ["file", "http", "mdns", "relay"] {
        counts.insert(source.to_string(), 0);
    }
    for row in rows {
        let source = row
            .get("source")
            .and_then(Value::as_str)
            .filter(|source| !source.trim().is_empty())
            .unwrap_or("file");
        *counts.entry(source.to_string()).or_default() += 1;
    }
    counts
}

#[cfg(test)]
mod tests;
