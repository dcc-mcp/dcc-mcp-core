//! Capability index refresh orchestration and backend target safety checks.
//!
//! Extracted from `capability_service.rs` to keep modules focused and under
//! the repository file-size threshold while preserving public re-exports.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::stream::{self, StreamExt};
use tokio::sync::watch;
use uuid::Uuid;

use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};

use crate::gateway::http_registration::{
    SOURCE_HTTP, canonical_host_identity, canonical_url_host, entry_discovery_mcp_url,
    entry_mcp_url, entry_registry_source, entry_uses_sidecar_dispatch,
};

use super::capability::{
    CapabilityIndex, InFlightFullRefresh, RefreshReason, parse_slug, refresh_instance,
};
use super::capability_service::{ServiceError, describe_service};
use super::state::{GatewayState, ResolveInstanceError};

pub(crate) const SEARCH_REFRESH_WINDOW: Duration = Duration::from_secs(10);
const CAPABILITY_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONCURRENT_BACKEND_REFRESHES: usize = 8;

async fn refresh_instance_bounded(
    gs: &GatewayState,
    url: &str,
    instance_id: Uuid,
    dcc_type: &str,
    reason: RefreshReason,
) -> bool {
    match tokio::time::timeout(
        CAPABILITY_DISCOVERY_TIMEOUT,
        refresh_instance(
            &gs.capability_index,
            &gs.http_client,
            &gs.resilience,
            url,
            instance_id,
            dcc_type,
            gs.backend_timeout.min(CAPABILITY_DISCOVERY_TIMEOUT),
            reason,
            Some(&gs.instance_diagnostics),
        ),
    )
    .await
    {
        Ok(updated) => updated,
        Err(_) => {
            tracing::warn!(
                instance = %instance_id,
                dcc = dcc_type,
                timeout_secs = CAPABILITY_DISCOVERY_TIMEOUT.as_secs(),
                "capability discovery refresh timed out; preserving existing index"
            );
            false
        }
    }
}

/// Reconcile live registry membership against the capability index and return
/// the matching reachable instances for `query`.
///
/// Any indexed instance missing from the live registry or marked `Unreachable`
/// is removed before searching so callers never receive stale ghost tools.
pub(crate) async fn reconcile_search_instances(
    gs: &GatewayState,
    query: &super::capability::SearchQuery,
) -> Vec<ServiceEntry> {
    let reachable_instances: Vec<_> = gs
        .live_instances_async()
        .await
        .into_iter()
        .filter(|entry| {
            gs.policy.allows_dcc(&entry.dcc_type)
                && safe_discovery_target(entry)
                && !matches!(entry.status, ServiceStatus::Unreachable)
        })
        .collect();
    let live_ids: HashSet<_> = reachable_instances
        .iter()
        .map(|entry| entry.instance_id)
        .collect();
    remove_missing_capability_instances(gs, &live_ids).await;
    // Federated upstreams are not registry rows, so they need their own
    // warm-up. Existing snapshots are served immediately (stale ones refresh
    // in the background); only cold upstreams the query can match are fetched
    // here, concurrently and with a bounded timeout.
    // Links use every known row (including unreachable ones) so a lease on an
    // adapter that stopped answering still guards its native bridge.
    let known_instances = gs.all_instances_async().await;
    gs.upstreams
        .warm_matching(&known_instances, |entry, linked| {
            gs.policy.allows_dcc(&entry.dcc_type)
                && query_matches_dcc(query, &entry.dcc_type)
                && query.instance_id.is_none_or(|wanted| {
                    wanted == super::upstream::upstream_instance_id(&entry.name)
                        || linked == Some(wanted)
                })
        })
        .await;
    reachable_instances
        .into_iter()
        .filter(|entry| search_query_matches_instance(query, entry))
        .collect()
}

/// Refresh only the backends that can contribute rows to `query`.
///
/// Missing snapshots are populated synchronously so a cold search remains
/// correct. Existing snapshots are served immediately; when stale, their
/// refresh runs in the background (stale-while-revalidate).
pub async fn refresh_search_backends(gs: &GatewayState, query: &super::capability::SearchQuery) {
    let instances = reconcile_search_instances(gs, query).await;

    if instances.is_empty() {
        return;
    }

    let has_cold_instance = instances.iter().any(|entry| {
        gs.capability_index
            .fingerprint_for(entry.instance_id)
            .is_none()
            && !gs
                .capability_index
                .search_refresh_was_attempted(entry.instance_id)
    });
    if has_cold_instance {
        refresh_search_instances(gs, instances, SearchRefreshMode::Cold).await;
        return;
    }

    if instances.iter().any(|entry| {
        !gs.capability_index
            .search_refresh_is_recent(entry.instance_id, SEARCH_REFRESH_WINDOW)
    }) {
        let state = gs.clone();
        tokio::spawn(async move {
            refresh_search_instances(&state, instances, SearchRefreshMode::Stale).await;
        });
    }
}

/// Validate registry metadata before any periodic capability request. HTTP
/// registrations are untrusted cross-process input; DNS names and private
/// literals are rejected so refresh cannot become a private-network SSRF.
#[allow(clippy::result_large_err)]
pub(crate) fn ensure_safe_backend_target(entry: &ServiceEntry) -> Result<(), ServiceError> {
    if safe_discovery_target(entry) {
        return Ok(());
    }
    Err(ServiceError::new(
        "unsafe-backend-target",
        format!(
            "instance {} has an unsafe or unsupported backend target",
            entry.instance_id
        ),
    )
    .with_instance_provenance("unsafe-target", Some(entry.instance_id))
    .with_actionability(
        false,
        "Use a trusted backend endpoint with a public literal address and no URL credentials.",
    ))
}

pub(crate) fn safe_discovery_target(entry: &ServiceEntry) -> bool {
    let Some(entry_host) = canonical_host_identity(&entry.host) else {
        return false;
    };
    let raw = entry_discovery_mcp_url(entry);
    // Dispatch-only sidecars intentionally have no separate discovery
    // endpoint. Keep them eligible for direct dispatch only when their MCP
    // endpoint is present; every discovery/health caller separately requires
    // a non-empty discovery URL before issuing HTTP.
    if raw.is_empty() {
        return entry_uses_sidecar_dispatch(entry)
            && entry_registry_source(entry) != SOURCE_HTTP
            && safe_mcp_url(entry, &entry_mcp_url(entry), false);
    }
    if !safe_discovery_url(entry, &raw, entry_registry_source(entry) == SOURCE_HTTP) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(&raw) else {
        return false;
    };
    if entry_registry_source(entry) != SOURCE_HTTP {
        return true;
    }
    // HTTP registrations must keep both their advertised MCP identity and
    // optional discovery endpoint on the same host. Discovery may use a
    // dedicated port, but it cannot redirect the gateway to another host.
    let advertised = entry_mcp_url(entry);
    let Ok(advertised_url) = reqwest::Url::parse(&advertised) else {
        return false;
    };
    if advertised_url.username() != ""
        || advertised_url.password().is_some()
        || advertised_url.query().is_some()
        || advertised_url.fragment().is_some()
        || !advertised_url
            .path()
            .trim_end_matches('/')
            .ends_with("/mcp")
        || canonical_url_host(&advertised_url).as_deref() != Some(entry_host.as_str())
        || advertised_url.port_or_known_default() != Some(entry.port)
    {
        return false;
    }
    let Some(host) = canonical_url_host(&url) else {
        return false;
    };
    if host != entry_host {
        return false;
    }
    let Ok(ip) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    is_public_ip(ip)
}

fn safe_mcp_url(entry: &ServiceEntry, raw: &str, require_public: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().trim_end_matches('/').ends_with("/mcp")
        || canonical_url_host(&url) != canonical_host_identity(&entry.host)
        || url.port_or_known_default() != Some(entry.port)
    {
        return false;
    }
    if !require_public {
        return true;
    }
    let Some(host) = canonical_url_host(&url) else {
        return false;
    };
    let Ok(ip) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    is_public_ip(ip)
}

fn safe_discovery_url(entry: &ServiceEntry, raw: &str, require_public: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().trim_end_matches('/').ends_with("/mcp")
        || canonical_url_host(&url) != canonical_host_identity(&entry.host)
    {
        return false;
    }
    if !require_public {
        return true;
    }
    let Some(host) = canonical_url_host(&url) else {
        return false;
    };
    let Ok(ip) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    is_public_ip(ip)
}

/// Return true only for globally routable unicast addresses. Registration
/// metadata is untrusted input, so reject special-use ranges even when the
/// standard library does not expose a dedicated predicate for them.
pub(crate) fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let octets = ip.octets();
            let first = octets[0];
            let second = octets[1];
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || first == 0
                || (first == 100 && (64..=127).contains(&second)) // CGNAT
                || (first == 192 && second == 0) // IETF protocol assignments / TEST-NET-1
                || (first == 198 && second == 18) // benchmarking
                || (first == 198 && second == 19)
                || (first == 198 && second == 51 && octets[2] == 100) // TEST-NET-2
                || (first == 203 && second == 0 && octets[2] == 113) // TEST-NET-3
                || first >= 224) // multicast and reserved
        }
        std::net::IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4() {
                return is_public_ip(std::net::IpAddr::V4(mapped));
            }
            if ipv6_matches_prefix(ip, [0x0064, 0xff9b, 0, 0, 0, 0, 0, 0], 96) {
                let octets = ip.octets();
                let translated =
                    std::net::Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
                return is_public_ip(std::net::IpAddr::V4(translated));
            }
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_multicast()
                || NON_GLOBAL_IPV6_PREFIXES
                    .iter()
                    .any(|(prefix, prefix_len)| ipv6_matches_prefix(ip, *prefix, *prefix_len)))
        }
    }
}

/// IANA special-purpose IPv6 blocks that are not globally reachable and are
/// not already covered by stable `Ipv6Addr` predicates.
const NON_GLOBAL_IPV6_PREFIXES: &[([u16; 8], u8)] = &[
    ([0x0064, 0xff9b, 0x0001, 0, 0, 0, 0, 0], 48), // local-use NAT64
    ([0x0100, 0, 0, 0, 0, 0, 0, 0], 64),           // discard-only
    ([0x0100, 0, 0, 0x0001, 0, 0, 0, 0], 64),      // dummy IPv6 prefix
    ([0x2001, 0, 0, 0, 0, 0, 0, 0], 32),           // Teredo
    ([0x2001, 0x0002, 0, 0, 0, 0, 0, 0], 48),      // benchmarking
    ([0x2001, 0x0010, 0, 0, 0, 0, 0, 0], 28),      // deprecated ORCHID
    ([0x2001, 0x0020, 0, 0, 0, 0, 0, 0], 28),      // ORCHIDv2
    ([0x2001, 0x0db8, 0, 0, 0, 0, 0, 0], 32),      // documentation
    ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),           // 6to4
    ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 16),           // documentation/reserved
    ([0x5f00, 0, 0, 0, 0, 0, 0, 0], 16),           // SRv6 SID
    ([0xfec0, 0, 0, 0, 0, 0, 0, 0], 10),           // deprecated site-local
];

fn ipv6_matches_prefix(ip: std::net::Ipv6Addr, prefix: [u16; 8], prefix_len: u8) -> bool {
    debug_assert!(prefix_len <= 128);
    let address = u128::from_be_bytes(ip.octets());
    let prefix = u128::from_be_bytes(std::net::Ipv6Addr::from(prefix).octets());
    let mask = if prefix_len == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix_len))
    };
    address & mask == prefix & mask
}

#[derive(Clone, Copy)]
pub(crate) enum SearchRefreshMode {
    Cold,
    Stale,
}

pub(crate) async fn refresh_search_instances(
    gs: &GatewayState,
    instances: Vec<ServiceEntry>,
    mode: SearchRefreshMode,
) {
    let refreshes = instances.into_iter().map(|entry| {
        let gate = gs.capability_index.refresh_gate(entry.instance_id);
        async move {
            let _refresh_guard = match mode {
                SearchRefreshMode::Cold => gate.lock().await,
                SearchRefreshMode::Stale => {
                    let Ok(guard) = gate.try_lock() else {
                        tracing::trace!(
                            instance = %entry.instance_id,
                            "capability index: skipped queued stale refresh"
                        );
                        return;
                    };
                    guard
                }
            };
            let needs_refresh = match mode {
                SearchRefreshMode::Cold => {
                    gs.capability_index
                        .fingerprint_for(entry.instance_id)
                        .is_none()
                        && !gs
                            .capability_index
                            .search_refresh_was_attempted(entry.instance_id)
                }
                SearchRefreshMode::Stale => !gs
                    .capability_index
                    .search_refresh_is_recent(entry.instance_id, SEARCH_REFRESH_WINDOW),
            };
            if !needs_refresh {
                return;
            }

            let url = entry_discovery_mcp_url(&entry);
            if !url.is_empty() {
                refresh_instance_bounded(
                    gs,
                    &url,
                    entry.instance_id,
                    &entry.dcc_type,
                    RefreshReason::Periodic,
                )
                .await;
            }
            // Failed fetches are deliberately throttled too; forced slug
            // recovery still bypasses this search freshness window.
            gs.capability_index
                .mark_search_refresh_completed([entry.instance_id]);
        }
    });
    stream::iter(refreshes)
        .buffer_unordered(MAX_CONCURRENT_BACKEND_REFRESHES)
        .for_each(|()| async {})
        .await;
}

async fn remove_missing_capability_instances(gs: &GatewayState, live_ids: &HashSet<Uuid>) {
    let stale_ids: Vec<_> = gs
        .capability_index
        .instance_ids()
        .into_iter()
        .filter(|instance_id| {
            !live_ids.contains(instance_id) && !gs.upstreams.is_upstream_instance(*instance_id)
        })
        .collect();
    for instance_id in stale_ids {
        let gate = gs.capability_index.refresh_gate(instance_id);
        let _refresh_guard = gate.lock().await;
        let known = gs.resolve_known_instance_async(instance_id).await;
        let previous_status = match known {
            Some(entry)
                if matches!(entry.status, ServiceStatus::Available | ServiceStatus::Busy) =>
            {
                None
            }
            Some(entry) => Some(entry.status.to_string()),
            None => Some("exited".to_string()),
        };
        if let Some(previous_status) = previous_status {
            // Upstream slices have no registry row; re-check ownership under
            // the upstream registry lock so a slice rebuilt after re-enabling
            // is never removed by this earlier-planned cleanup.
            gs.upstreams.remove_unless_upstream(instance_id, || {
                super::capability::remove_instance_with_status(
                    &gs.capability_index,
                    instance_id,
                    &previous_status,
                );
            });
        }
    }
}

fn search_query_matches_instance(
    query: &super::capability::SearchQuery,
    entry: &ServiceEntry,
) -> bool {
    if query
        .instance_id
        .is_some_and(|instance_id| instance_id != entry.instance_id)
    {
        return false;
    }
    query_matches_dcc(query, &entry.dcc_type)
}

/// Whether a search with this DCC filter can return rows from `dcc_type`.
fn query_matches_dcc(query: &super::capability::SearchQuery, dcc_type: &str) -> bool {
    let dcc_matches = query
        .dcc_type
        .as_deref()
        .map(str::trim)
        .filter(|dcc| !dcc.is_empty())
        .is_some_and(|dcc| dcc_type.eq_ignore_ascii_case(dcc))
        || query
            .dcc_types
            .iter()
            .map(|dcc| dcc.trim())
            .filter(|dcc| !dcc.is_empty())
            .any(|dcc| dcc_type.eq_ignore_ascii_case(dcc));
    let has_dcc_filter = query
        .dcc_type
        .as_deref()
        .is_some_and(|dcc| !dcc.trim().is_empty())
        || query.dcc_types.iter().any(|dcc| !dcc.trim().is_empty());
    !has_dcc_filter || dcc_matches
}

/// Refresh the capability index for every currently-live backend.
pub async fn refresh_all_live_backends(gs: &GatewayState, reason: RefreshReason) {
    refresh_all_live_backends_inner(gs, reason, true).await;
    let instances = gs.all_instances_async().await;
    gs.upstreams.reconcile_links(&instances).await;
}

/// Refresh every live backend without reusing a recent periodic checkpoint.
///
/// Concurrent callers coalesce onto the in-flight refresh via single-flight.
pub async fn refresh_all_live_backends_now(gs: &GatewayState, reason: RefreshReason) {
    refresh_all_live_backends_inner(gs, reason, false).await;
}

/// Refresh discovery before describing a slug that is absent from the index.
///
/// Malformed slugs return immediately without touching any backend (`R1-Low-1`).
/// Well-formed slugs refresh only the owning backend, falling back to a full
/// refresh only when the prefix matches multiple live instances.
pub async fn refresh_for_describe(gs: &GatewayState, slug: &str) {
    if describe_service(&gs.capability_index, slug, &gs.policy).is_ok() {
        return;
    }

    let Some((dcc_type, instance_hint, _)) = parse_slug(slug) else {
        return;
    };

    // The slug may name a federated upstream, which is not a registry row.
    // Match on the upstream's deterministic instance prefix first; the cached
    // snapshot is reused unless it went stale.
    if let Some(entry) = gs.upstreams.entries().into_iter().find(|entry| {
        entry.enabled
            && entry.dcc_type.eq_ignore_ascii_case(dcc_type)
            && gs.policy.allows_dcc(&entry.dcc_type)
            && super::upstream::upstream_instance_id(&entry.name)
                .simple()
                .to_string()
                .starts_with(&instance_hint.to_ascii_lowercase())
    }) {
        let instances = gs.all_instances_async().await;
        let linked = super::upstream::linked_instance_for(&entry, &instances);
        if let Err(err) = gs.upstreams.refresh(&entry, linked).await {
            tracing::debug!(
                upstream = %entry.name,
                kind = err.kind(),
                error = %err.message(),
                "upstream refresh on slug miss failed"
            );
        }
        return;
    }

    match gs
        .resolve_instance_async(Some(instance_hint), Some(dcc_type))
        .await
    {
        Ok(entry) => {
            refresh_live_backend_now(gs, &entry, RefreshReason::Periodic).await;
        }
        Err(ResolveInstanceError::MultipleMatches { .. }) => {
            refresh_all_live_backends_now(gs, RefreshReason::Periodic).await;
        }
        Err(_) => {}
    }
}

/// Targeted slug-miss refresh used by `call_tool`, `call_batch`, and REST `/v1/call`.
///
/// Malformed slugs never trigger backend refreshes (`R1-Low-1`).
pub async fn refresh_for_slug(gs: &GatewayState, slug: &str) {
    refresh_for_describe(gs, slug).await;
}

/// Refresh one backend after a known capability mutation.
pub async fn refresh_live_backend_now(
    gs: &GatewayState,
    entry: &ServiceEntry,
    reason: RefreshReason,
) {
    let gate = gs.capability_index.refresh_gate(entry.instance_id);
    let _refresh_guard = gate.lock().await;
    refresh_live_backend_locked(gs, entry, reason).await;
}

/// Refresh one backend while the caller holds its per-instance refresh gate.
pub(crate) async fn refresh_live_backend_locked(
    gs: &GatewayState,
    entry: &ServiceEntry,
    reason: RefreshReason,
) {
    if !gs.policy.allows_dcc(&entry.dcc_type) || !safe_discovery_target(entry) {
        tracing::warn!(
            instance = %entry.instance_id,
            "skipping capability refresh for an unauthorized or unsafe backend target"
        );
        return;
    }
    let url = entry_discovery_mcp_url(entry);
    if !url.is_empty() {
        refresh_instance_bounded(gs, &url, entry.instance_id, &entry.dcc_type, reason).await;
        gs.capability_index
            .mark_search_refresh_completed([entry.instance_id]);
    }
}

struct InFlightFullRefreshGuard {
    index: Arc<CapabilityIndex>,
    flight: Arc<InFlightFullRefresh>,
    done_tx: watch::Sender<bool>,
}

impl Drop for InFlightFullRefreshGuard {
    fn drop(&mut self) {
        {
            let mut guard = self.index.in_flight_full_refresh.lock();
            if guard
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
            {
                *guard = None;
            }
        }
        let _ = self.done_tx.send(true);
    }
}

async fn refresh_all_live_backends_inner(
    gs: &GatewayState,
    reason: RefreshReason,
    reuse_recent_periodic: bool,
) {
    let (mut done_rx, is_leader, flight_and_tx) = {
        let mut guard = gs.capability_index.in_flight_full_refresh.lock();
        if let Some(existing) = guard.as_ref() {
            if reason == RefreshReason::ToolsListChanged {
                existing.trailing_rerun.store(true, Ordering::Release);
            }
            (existing.done_rx.clone(), false, None)
        } else {
            let (done_tx, done_rx) = watch::channel(false);
            let flight = Arc::new(InFlightFullRefresh {
                done_rx: done_rx.clone(),
                trailing_rerun: AtomicBool::new(false),
            });
            *guard = Some(Arc::clone(&flight));
            (done_rx, true, Some((flight, done_tx)))
        }
    };

    if is_leader {
        let (flight, done_tx) = flight_and_tx.expect("leader must hold flight slot");
        let state = gs.clone();
        tokio::spawn(async move {
            let _guard = InFlightFullRefreshGuard {
                index: Arc::clone(&state.capability_index),
                flight: Arc::clone(&flight),
                done_tx,
            };
            let mut cur_reason = reason;
            let mut cur_reuse = reuse_recent_periodic;
            loop {
                execute_full_fleet_refresh(&state, cur_reason, cur_reuse).await;
                let mut guard = state.capability_index.in_flight_full_refresh.lock();
                if !flight.trailing_rerun.swap(false, Ordering::AcqRel) {
                    if guard
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &flight))
                    {
                        *guard = None;
                    }
                    break;
                }
                cur_reason = RefreshReason::ToolsListChanged;
                cur_reuse = false;
            }
        });
    }

    while !*done_rx.borrow_and_update() {
        if done_rx.changed().await.is_err() {
            break;
        }
    }
}

async fn execute_full_fleet_refresh(
    gs: &GatewayState,
    reason: RefreshReason,
    reuse_recent_periodic: bool,
) {
    let instances: Vec<_> = gs
        .live_instances_async()
        .await
        .into_iter()
        .filter(|entry| gs.policy.allows_dcc(&entry.dcc_type) && safe_discovery_target(entry))
        .filter(|e| !matches!(e.status, ServiceStatus::Unreachable))
        .collect();

    let mut instance_ids: Vec<_> = instances.iter().map(|entry| entry.instance_id).collect();
    instance_ids.sort_unstable();
    let mut checkpoint = gs.capability_index.refresh_checkpoint.lock().await;
    const REFRESH_COALESCE_WINDOW: Duration = Duration::from_secs(10);
    if reuse_recent_periodic
        && reason == RefreshReason::Periodic
        && checkpoint
            .as_ref()
            .is_some_and(|(completed_at, refreshed_ids)| {
                refreshed_ids == &instance_ids && completed_at.elapsed() < REFRESH_COALESCE_WINDOW
            })
    {
        tracing::trace!(
            instances = instance_ids.len(),
            "capability index: reused recent refresh"
        );
        return;
    }

    // Remove records owned by instances that left between refreshes.
    let current: HashSet<Uuid> = instances.iter().map(|e| e.instance_id).collect();
    remove_missing_capability_instances(gs, &current).await;

    // Refresh live instances with bounded concurrency so large fleets do not
    // fan out unbounded simultaneous requests.
    let refreshes = instances.into_iter().map(|entry| {
        let state = gs.clone();
        let gate = state.capability_index.refresh_gate(entry.instance_id);
        let url = entry_discovery_mcp_url(&entry);
        let instance_id = entry.instance_id;
        let dcc_type = entry.dcc_type;
        async move {
            let _refresh_guard = gate.lock().await;
            if url.is_empty() {
                return;
            }
            refresh_instance_bounded(&state, &url, instance_id, &dcc_type, reason).await;
        }
    });
    stream::iter(refreshes)
        .buffer_unordered(MAX_CONCURRENT_BACKEND_REFRESHES)
        .for_each(|()| async {})
        .await;
    gs.capability_index
        .mark_search_refresh_completed(instance_ids.iter().copied());
    *checkpoint = Some((Instant::now(), instance_ids));
}

#[cfg(test)]
#[path = "capability_refresh_tests.rs"]
mod unit_tests;
