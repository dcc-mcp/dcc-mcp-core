//! HTTP-backed gateway instance registration (#1361).
//!
//! This is the in-memory registration source used by remote DCC adapters that
//! cannot write the gateway's local [`FileRegistry`].  It deliberately stores
//! rows as `ServiceEntry` values so gateway routing, capability refresh, and
//! resources continue to consume one canonical instance contract.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceStatus};
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::watch;
use uuid::Uuid;

pub(crate) const DEFAULT_TTL_SECS: u64 = 30;
pub(crate) const MAX_TTL_SECS: u64 = 24 * 60 * 60;
pub(crate) const MCP_URL_METADATA_KEY: &str = "mcp_url";
pub(crate) const DISCOVERY_MCP_URL_METADATA_KEY: &str = "discovery_mcp_url";
/// Adapter-published opt-in for routing tool calls to the discovery endpoint.
///
/// A `discovery_mcp_url` alone only promises the read-only discovery surface
/// (`tools/list`, describe, resources, prompts). Sending a tool call there
/// requires `POST /v1/call`, which older in-process adapters do not serve.
/// The adapter publishes this key through the sidecar metadata file to declare
/// that its discovery endpoint implements that call route.
pub(crate) const DISCOVERY_CALL_CAPABLE_METADATA_KEY: &str = "native_mcp_call_capable";
pub(crate) const ROLE_METADATA_KEY: &str = "dcc_mcp_role";
pub(crate) const ROLE_PER_DCC_SIDECAR: &str = "per-dcc-sidecar";
pub(crate) const REGISTRY_SOURCE_METADATA_KEY: &str = "dcc_mcp_registry_source";
pub(crate) const SOURCE_FILE: &str = "file";
pub(crate) const SOURCE_HTTP: &str = "http";
pub(crate) const SOURCE_RELAY: &str = "relay";
#[cfg(any(feature = "mdns", test))]
pub(crate) const SOURCE_MDNS: &str = "mdns";
const CAPABILITIES_FINGERPRINT_METADATA_KEY: &str = "capabilities_fingerprint";
const HTTP_TTL_METADATA_KEY: &str = "dcc_mcp_http_ttl_secs";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HttpInstanceRegistrationRequest {
    pub instance_id: String,
    pub dcc_type: String,
    pub mcp_url: String,
    pub capabilities_fingerprint: Option<String>,
    pub adapter_version: Option<String>,
    pub scene: Option<String>,
    pub ttl_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HttpInstanceHeartbeatRequest {
    pub instance_id: String,
    pub capabilities_fingerprint: Option<String>,
    pub scene: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HttpInstanceDeregisterRequest {
    pub instance_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HttpInstanceRegistrationResponse {
    pub ok: bool,
    pub success: bool,
    pub operation: Option<String>,
    pub instance_id: Option<String>,
    pub instance_short: Option<String>,
    pub registered_at: Option<u64>,
    pub heartbeat_interval_secs: Option<u64>,
    pub error: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct RegistrationRetryPolicy {
    pub max_attempts: usize,
    pub initial_delay: Duration,
    pub max_delay: Duration,
}

const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
static RETRY_JITTER_COUNTER: AtomicU64 = AtomicU64::new(1);

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

impl RegistrationRetryPolicy {
    pub fn new(max_attempts: usize, initial_delay: Duration, max_delay: Duration) -> Self {
        Self {
            max_attempts: max_attempts.max(1),
            initial_delay: initial_delay.max(Duration::from_millis(1)),
            max_delay: max_delay.max(Duration::from_millis(1)),
        }
    }

    pub(crate) fn delay_for_attempt(&self, attempt: usize) -> Duration {
        let base_ms = self.initial_delay.as_millis().max(1);
        let max_ms = self.max_delay.as_millis().max(1);
        let shift = attempt.saturating_sub(1).min(31);
        let factor = 1u128 << shift;
        let capped_ms = base_ms.saturating_mul(factor).min(max_ms);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seq = RETRY_JITTER_COUNTER.fetch_add(1, Ordering::Relaxed);
        let sample = splitmix64(nanos ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        // Uniform ±25% jitter factor in [750, 1250] per mille.
        let jitter_milli = 750u128 + (u128::from(sample) % 501);
        let jittered_ms = ((capped_ms * jitter_milli) / 1000).max(1);
        Duration::from_millis(jittered_ms.min(u64::MAX as u128) as u64)
    }
}

impl Default for RegistrationRetryPolicy {
    fn default() -> Self {
        Self::new(5, Duration::from_millis(200), Duration::from_secs(10))
    }
}

#[derive(Debug, Error)]
pub enum RegistrationClientError {
    #[error("invalid gateway URL: {0}")]
    InvalidBaseUrl(String),
    #[error("invalid gateway endpoint URL: {0}")]
    InvalidEndpoint(String),
    #[error("failed to serialize registration payload: {0}")]
    Payload(#[from] serde_json::Error),
    #[error("gateway registration request failed: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("gateway registration endpoint {endpoint} returned {status}: {body}")]
    HttpStatus {
        endpoint: String,
        status: reqwest::StatusCode,
        body: String,
    },
}

#[derive(Debug, Clone)]
pub struct HttpRegistrationClient {
    base_url: Url,
    http: reqwest::Client,
    retry: RegistrationRetryPolicy,
}

impl HttpRegistrationClient {
    pub fn new(base_url: impl AsRef<str>) -> Result<Self, RegistrationClientError> {
        let base_url = Url::parse(base_url.as_ref())
            .map_err(|err| RegistrationClientError::InvalidBaseUrl(err.to_string()))?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            base_url,
            http,
            retry: RegistrationRetryPolicy::default(),
        })
    }

    pub fn with_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }

    pub fn with_retry_policy(mut self, retry: RegistrationRetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub async fn register(
        &self,
        request: &HttpInstanceRegistrationRequest,
    ) -> Result<HttpInstanceRegistrationResponse, RegistrationClientError> {
        self.post_json("/v1/instances/register", request).await
    }

    pub async fn heartbeat(
        &self,
        request: &HttpInstanceHeartbeatRequest,
    ) -> Result<HttpInstanceRegistrationResponse, RegistrationClientError> {
        self.post_json("/v1/instances/heartbeat", request).await
    }

    pub async fn deregister(
        &self,
        request: &HttpInstanceDeregisterRequest,
    ) -> Result<HttpInstanceRegistrationResponse, RegistrationClientError> {
        self.post_json("/v1/instances/deregister", request).await
    }

    pub async fn maintain_registration_until_shutdown(
        &self,
        registration: HttpInstanceRegistrationRequest,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<(), RegistrationClientError> {
        let registered = self.register(&registration).await?;
        let interval = Duration::from_secs(
            registered
                .heartbeat_interval_secs
                .unwrap_or_else(|| heartbeat_interval_secs(Duration::from_secs(DEFAULT_TTL_SECS)))
                .max(1),
        );
        let heartbeat = HttpInstanceHeartbeatRequest {
            instance_id: registration.instance_id.clone(),
            capabilities_fingerprint: registration.capabilities_fingerprint.clone(),
            scene: registration.scene.clone(),
        };

        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    let _ = changed;
                    break;
                }
                _ = tokio::time::sleep(interval) => {
                    self.heartbeat(&heartbeat).await?;
                }
            }
        }

        self.deregister(&HttpInstanceDeregisterRequest {
            instance_id: registration.instance_id,
        })
        .await?;
        Ok(())
    }

    async fn post_json<T, R>(
        &self,
        path: &'static str,
        body: &T,
    ) -> Result<R, RegistrationClientError>
    where
        T: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        let url = self
            .base_url
            .join(path)
            .map_err(|err| RegistrationClientError::InvalidEndpoint(err.to_string()))?;
        let payload = serde_json::to_value(body)?;
        let mut last_retryable = None;

        for attempt in 1..=self.retry.max_attempts {
            let mut explicit_retry_after = None;
            match self.http.post(url.clone()).json(&payload).send().await {
                Ok(response) if response.status().is_success() => {
                    return response
                        .json::<R>()
                        .await
                        .map_err(RegistrationClientError::Transport);
                }
                Ok(response) => {
                    let status = response.status();
                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
                    {
                        explicit_retry_after =
                            parse_retry_after_headers(response.headers(), SystemTime::now());
                    }
                    let body = response.text().await.unwrap_or_default();
                    let err = RegistrationClientError::HttpStatus {
                        endpoint: path.to_string(),
                        status,
                        body,
                    };
                    if !is_retryable_status(status) || attempt == self.retry.max_attempts {
                        return Err(err);
                    }
                    last_retryable = Some(err);
                }
                Err(err) => {
                    if attempt == self.retry.max_attempts {
                        return Err(RegistrationClientError::Transport(err));
                    }
                    last_retryable = Some(RegistrationClientError::Transport(err));
                }
            }

            let delay =
                explicit_retry_after.unwrap_or_else(|| self.retry.delay_for_attempt(attempt));
            tokio::time::sleep(delay).await;
        }

        Err(last_retryable.unwrap_or_else(|| RegistrationClientError::InvalidEndpoint(path.into())))
    }
}

pub(crate) fn parse_retry_after_headers(
    headers: &reqwest::header::HeaderMap,
    now: SystemTime,
) -> Option<Duration> {
    let raw = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER));
    }
    let dt = chrono::DateTime::parse_from_rfc2822(raw).ok()?;
    let target = dt.with_timezone(&chrono::Utc);
    let now_utc = chrono::DateTime::<chrono::Utc>::from(now);
    let delta = target.signed_duration_since(now_utc);
    let std_dur = delta.to_std().unwrap_or(Duration::ZERO);
    Some(std_dur.min(MAX_RETRY_AFTER))
}

fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

#[derive(Debug, Clone)]
pub(crate) struct RegistrationOutcome {
    pub entry: ServiceEntry,
    pub heartbeat_interval_secs: u64,
}

#[derive(Debug, Error)]
pub(crate) enum RegistrationError {
    #[error("invalid {field}: {message}")]
    InvalidField {
        field: &'static str,
        message: String,
    },
    #[error("registered instance not found: {instance_id}")]
    NotFound { instance_id: String },
}

#[derive(Debug, Default)]
pub struct HttpInstanceRegistry {
    entries: HashMap<Uuid, HttpRegisteredInstance>,
}

#[derive(Debug, Clone)]
struct HttpRegisteredInstance {
    entry: ServiceEntry,
    ttl: Duration,
}

impl HttpInstanceRegistry {
    pub(crate) fn register(
        &mut self,
        request: HttpInstanceRegistrationRequest,
        now: SystemTime,
    ) -> Result<RegistrationOutcome, RegistrationError> {
        let registered = HttpRegisteredInstance::from_request(request, now)?;
        let outcome = registered.outcome();
        self.entries.insert(outcome.entry.instance_id, registered);
        Ok(outcome)
    }

    pub(crate) fn heartbeat(
        &mut self,
        request: HttpInstanceHeartbeatRequest,
        now: SystemTime,
    ) -> Result<RegistrationOutcome, RegistrationError> {
        let instance_id = parse_instance_id(&request.instance_id)?;
        let Some(registered) = self.entries.get_mut(&instance_id) else {
            return Err(RegistrationError::NotFound {
                instance_id: request.instance_id,
            });
        };

        registered.entry.last_heartbeat = now;
        registered.entry.status = ServiceStatus::Available;
        if let Some(scene) = clean_optional_string(request.scene) {
            registered.entry.scene = Some(scene);
        }
        upsert_optional_metadata(
            &mut registered.entry,
            CAPABILITIES_FINGERPRINT_METADATA_KEY,
            request.capabilities_fingerprint,
        );
        Ok(registered.outcome())
    }

    pub(crate) fn deregister(
        &mut self,
        request: HttpInstanceDeregisterRequest,
    ) -> Result<Option<ServiceEntry>, RegistrationError> {
        let instance_id = parse_instance_id(&request.instance_id)?;
        Ok(self
            .entries
            .remove(&instance_id)
            .map(|registered| registered.entry))
    }

    pub(crate) fn live_entries(&self, now: SystemTime) -> Vec<ServiceEntry> {
        self.entries
            .values()
            .filter(|registered| !registered.is_expired(now))
            .map(|registered| registered.entry.clone())
            .collect()
    }

    pub(crate) fn all_entries(&self, now: SystemTime) -> Vec<ServiceEntry> {
        self.live_entries(now)
    }

    pub(crate) fn get_live(&self, instance_id: Uuid, now: SystemTime) -> Option<ServiceEntry> {
        self.entries
            .get(&instance_id)
            .filter(|registered| !registered.is_expired(now))
            .map(|registered| registered.entry.clone())
    }

    pub(crate) fn get_any(&self, instance_id: Uuid, now: SystemTime) -> Option<ServiceEntry> {
        self.get_live(instance_id, now)
    }

    pub(crate) fn has_expired(&self, now: SystemTime) -> bool {
        self.entries
            .values()
            .any(|registered| registered.is_expired(now))
    }

    pub(crate) fn has_live_sidecar_for_owner(
        &self,
        dcc_type: &str,
        pid: u32,
        now: SystemTime,
    ) -> bool {
        self.entries.values().any(|registered| {
            !registered.is_expired(now)
                && registered.entry.dcc_type.eq_ignore_ascii_case(dcc_type)
                && registered.entry.host_pid.or(registered.entry.pid) == Some(pid)
                && registered
                    .entry
                    .metadata
                    .get("dcc_mcp_role")
                    .is_some_and(|role| role == "per-dcc-sidecar")
        })
    }

    pub(crate) fn prune_expired(&mut self, now: SystemTime) -> Vec<Uuid> {
        let expired: Vec<Uuid> = self
            .entries
            .iter()
            .filter_map(|(id, registered)| registered.is_expired(now).then_some(*id))
            .collect();
        for id in &expired {
            self.entries.remove(id);
        }
        expired
    }
}

impl HttpRegisteredInstance {
    fn from_request(
        request: HttpInstanceRegistrationRequest,
        now: SystemTime,
    ) -> Result<Self, RegistrationError> {
        let instance_id = parse_instance_id(&request.instance_id)?;
        let dcc_type = clean_required_string("dcc_type", request.dcc_type)?;
        let ParsedMcpUrl {
            canonical,
            host,
            port,
        } = parse_mcp_url(&request.mcp_url)?;
        let ttl_secs = request
            .ttl_secs
            .unwrap_or(DEFAULT_TTL_SECS)
            .clamp(1, MAX_TTL_SECS);

        let mut entry = ServiceEntry::new(dcc_type, host, port);
        entry.instance_id = instance_id;
        entry.pid = None;
        entry.registered_at = now;
        entry.last_heartbeat = now;
        entry.status = ServiceStatus::Available;
        entry.adapter_version = clean_optional_string(request.adapter_version);
        entry.scene = clean_optional_string(request.scene);
        entry
            .metadata
            .insert(MCP_URL_METADATA_KEY.to_string(), canonical);
        entry.metadata.insert(
            REGISTRY_SOURCE_METADATA_KEY.to_string(),
            SOURCE_HTTP.to_string(),
        );
        entry
            .metadata
            .insert(HTTP_TTL_METADATA_KEY.to_string(), ttl_secs.to_string());
        upsert_optional_metadata(
            &mut entry,
            CAPABILITIES_FINGERPRINT_METADATA_KEY,
            request.capabilities_fingerprint,
        );

        Ok(Self {
            entry,
            ttl: Duration::from_secs(ttl_secs),
        })
    }

    fn outcome(&self) -> RegistrationOutcome {
        RegistrationOutcome {
            entry: self.entry.clone(),
            heartbeat_interval_secs: heartbeat_interval_secs(self.ttl),
        }
    }

    fn is_expired(&self, now: SystemTime) -> bool {
        now.duration_since(self.entry.last_heartbeat)
            .map(|age| age > self.ttl)
            .unwrap_or(false)
    }
}

struct ParsedMcpUrl {
    canonical: String,
    host: String,
    port: u16,
}

pub(crate) fn canonical_host_identity(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(without_open) = trimmed.strip_prefix('[') {
        without_open.strip_suffix(']')?
    } else if trimmed.ends_with(']') {
        return None;
    } else {
        trimmed
    };
    match candidate.parse::<std::net::IpAddr>() {
        Ok(ip) => Some(ip.to_string()),
        Err(_) if !candidate.contains(['[', ']']) => Some(candidate.to_ascii_lowercase()),
        Err(_) => None,
    }
}

pub(crate) fn canonical_url_host(url: &Url) -> Option<String> {
    canonical_host_identity(url.host_str()?)
}

fn parse_instance_id(raw: &str) -> Result<Uuid, RegistrationError> {
    Uuid::parse_str(raw.trim()).map_err(|err| RegistrationError::InvalidField {
        field: "instance_id",
        message: err.to_string(),
    })
}

fn parse_mcp_url(raw: &str) -> Result<ParsedMcpUrl, RegistrationError> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|err| RegistrationError::InvalidField {
        field: "mcp_url",
        message: err.to_string(),
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(RegistrationError::InvalidField {
            field: "mcp_url",
            message: "scheme must be http or https".to_string(),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(RegistrationError::InvalidField {
            field: "mcp_url",
            message: "userinfo is not allowed in MCP URLs".to_string(),
        });
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(RegistrationError::InvalidField {
            field: "mcp_url",
            message: "query and fragment are not allowed in MCP URLs".to_string(),
        });
    }
    if !url.path().trim_end_matches('/').ends_with("/mcp") {
        return Err(RegistrationError::InvalidField {
            field: "mcp_url",
            message: "path must point at the MCP endpoint and end with /mcp".to_string(),
        });
    }
    let host = canonical_url_host(&url).ok_or_else(|| RegistrationError::InvalidField {
        field: "mcp_url",
        message: "missing host".to_string(),
    })?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| RegistrationError::InvalidField {
            field: "mcp_url",
            message: "missing port and unknown default for scheme".to_string(),
        })?;
    Ok(ParsedMcpUrl {
        canonical: url.to_string(),
        host,
        port,
    })
}

fn clean_required_string(field: &'static str, value: String) -> Result<String, RegistrationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(RegistrationError::InvalidField {
            field,
            message: "must not be empty".to_string(),
        })
    } else {
        Ok(trimmed.to_string())
    }
}

fn clean_optional_string(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn upsert_optional_metadata(entry: &mut ServiceEntry, key: &str, value: Option<String>) {
    if let Some(value) = clean_optional_string(value) {
        entry.metadata.insert(key.to_string(), value);
    }
}

fn heartbeat_interval_secs(ttl: Duration) -> u64 {
    (ttl.as_secs() / 3).max(1)
}

pub(crate) fn entry_mcp_url(entry: &ServiceEntry) -> String {
    entry
        .metadata
        .get(MCP_URL_METADATA_KEY)
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("http://{}:{}/mcp", entry.host, entry.port))
}

pub(crate) fn entry_has_mcp_endpoint(entry: &ServiceEntry) -> bool {
    !entry_mcp_url(entry).trim().is_empty()
}

pub(crate) fn entry_discovery_mcp_url(entry: &ServiceEntry) -> String {
    entry
        .metadata
        .get(DISCOVERY_MCP_URL_METADATA_KEY)
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if entry_uses_sidecar_dispatch(entry) {
                String::new()
            } else {
                entry_mcp_url(entry)
            }
        })
}

pub(crate) fn entry_uses_sidecar_dispatch(entry: &ServiceEntry) -> bool {
    entry
        .metadata
        .get(ROLE_METADATA_KEY)
        .map(String::as_str)
        .map(str::trim)
        == Some(ROLE_PER_DCC_SIDECAR)
}

/// Ordered MCP URL candidates for a registry row, most authoritative first.
///
/// One resolver for every caller that has to decide "where does this row
/// actually listen", so liveness and dispatch cannot drift apart again
/// (#4209):
///
/// - [`entry_discovery_mcp_url`] — what capability indexing, `search`, and
///   skill/prompt/resource dispatch resolve through.
/// - [`entry_mcp_url`] — the advertised dispatch endpoint; HTTP-/relay-/mDNS
///   registered rows advertise their reachable endpoint here.
/// - `http://host:port/mcp` — last resort for plain FileRegistry rows.
///
/// Duplicates collapse, so an ordinary sidecar row — where all three are the
/// same string — yields exactly one candidate.
pub(crate) fn entry_mcp_url_candidates(entry: &ServiceEntry) -> Vec<String> {
    let candidates = [
        entry_discovery_mcp_url(entry),
        entry_mcp_url(entry),
        format!("http://{}:{}/mcp", entry.host, entry.port),
    ];
    let mut urls = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        // Dispatch-only sidecars advertise no discovery endpoint at all.
        if candidate.trim().is_empty() || urls.iter().any(|seen| seen == &candidate) {
            continue;
        }
        urls.push(candidate);
    }
    urls
}

/// The MCP URL dispatch should use for a registry row: the first candidate
/// the health loop probes (#4209).
///
/// Sharing the resolver with [`entry_mcp_url_candidates`] is the point — a
/// row whose discovery endpoint answers green is dispatched to that same
/// endpoint instead of a second URL that may be stale.
pub(crate) fn entry_dispatch_mcp_url(entry: &ServiceEntry) -> String {
    entry_mcp_url_candidates(entry)
        .into_iter()
        .next()
        .unwrap_or_else(|| format!("http://{}:{}/mcp", entry.host, entry.port))
}

pub(crate) fn entry_registry_source(entry: &ServiceEntry) -> &str {
    entry
        .metadata
        .get(REGISTRY_SOURCE_METADATA_KEY)
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(SOURCE_FILE)
}

pub(crate) fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Router;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::post;

    fn entry_with(discovery: Option<&str>, mcp: Option<&str>, role: Option<&str>) -> ServiceEntry {
        let mut entry = ServiceEntry::new("blender", "127.0.0.1", 6000);
        if let Some(url) = discovery {
            entry
                .metadata
                .insert(DISCOVERY_MCP_URL_METADATA_KEY.into(), url.into());
        }
        if let Some(url) = mcp {
            entry
                .metadata
                .insert(MCP_URL_METADATA_KEY.into(), url.into());
        }
        if let Some(role) = role {
            entry.metadata.insert(ROLE_METADATA_KEY.into(), role.into());
        }
        entry
    }

    #[test]
    fn dispatch_url_is_the_first_candidate_the_health_loop_probes() {
        // #4209: liveness and dispatch share one resolver, so a green probe
        // can never certify a URL dispatch does not use.
        let discovery_first = entry_with(
            Some("http://127.0.0.1:6001/mcp"),
            Some("http://127.0.0.1:6002/mcp"),
            None,
        );
        assert_eq!(
            entry_mcp_url_candidates(&discovery_first),
            vec![
                "http://127.0.0.1:6001/mcp".to_string(),
                "http://127.0.0.1:6002/mcp".to_string(),
                "http://127.0.0.1:6000/mcp".to_string(),
            ]
        );
        assert_eq!(
            entry_dispatch_mcp_url(&discovery_first),
            "http://127.0.0.1:6001/mcp"
        );

        // Dispatch-only sidecar: no discovery endpoint, so the advertised MCP
        // endpoint leads (#1664).
        let dispatch_only = entry_with(
            None,
            Some("http://127.0.0.1:6002/mcp"),
            Some(ROLE_PER_DCC_SIDECAR),
        );
        assert_eq!(
            entry_dispatch_mcp_url(&dispatch_only),
            "http://127.0.0.1:6002/mcp"
        );

        // Plain FileRegistry row: one candidate, no duplicate probes.
        let plain = entry_with(None, None, None);
        assert_eq!(
            entry_mcp_url_candidates(&plain),
            vec!["http://127.0.0.1:6000/mcp".to_string()]
        );
        assert_eq!(entry_dispatch_mcp_url(&plain), "http://127.0.0.1:6000/mcp");
    }

    #[test]
    fn register_builds_service_entry_with_exact_mcp_url() {
        let mut registry = HttpInstanceRegistry::default();
        let now = UNIX_EPOCH + Duration::from_secs(123);
        let outcome = registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: "11111111-1111-4111-8111-111111111111".to_string(),
                    dcc_type: " maya ".to_string(),
                    mcp_url: "https://remote.example:9443/prefix/mcp".to_string(),
                    capabilities_fingerprint: Some("abc".to_string()),
                    adapter_version: Some("1.2.3".to_string()),
                    scene: Some("shot.ma".to_string()),
                    ttl_secs: Some(90),
                },
                now,
            )
            .unwrap();

        assert_eq!(outcome.entry.dcc_type, "maya");
        assert_eq!(outcome.entry.host, "remote.example");
        assert_eq!(outcome.entry.port, 9443);
        assert_eq!(
            entry_mcp_url(&outcome.entry),
            "https://remote.example:9443/prefix/mcp"
        );
        assert_eq!(entry_registry_source(&outcome.entry), SOURCE_HTTP);
        assert_eq!(outcome.heartbeat_interval_secs, 30);
        assert_eq!(outcome.entry.pid, None);
    }

    #[test]
    fn prunes_expired_http_rows() {
        let mut registry = HttpInstanceRegistry::default();
        let now = UNIX_EPOCH + Duration::from_secs(100);
        let id = "22222222-2222-4222-8222-222222222222";
        registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: id.to_string(),
                    dcc_type: "houdini".to_string(),
                    mcp_url: "http://127.0.0.1:8765/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: None,
                    scene: None,
                    ttl_secs: Some(2),
                },
                now,
            )
            .unwrap();

        assert_eq!(registry.live_entries(now + Duration::from_secs(2)).len(), 1);
        let expired = registry.prune_expired(now + Duration::from_secs(3));
        assert_eq!(expired, vec![Uuid::parse_str(id).unwrap()]);
        assert!(
            registry
                .live_entries(now + Duration::from_secs(3))
                .is_empty()
        );
    }

    #[test]
    fn rejects_non_mcp_url() {
        let mut registry = HttpInstanceRegistry::default();
        let err = registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: "33333333-3333-4333-8333-333333333333".to_string(),
                    dcc_type: "maya".to_string(),
                    mcp_url: "http://127.0.0.1:8765/v1/search".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: None,
                    scene: None,
                    ttl_secs: None,
                },
                SystemTime::now(),
            )
            .unwrap_err();

        assert!(err.to_string().contains("end with /mcp"));
    }

    #[test]
    fn register_rejects_query_and_fragment_in_mcp_url() {
        let mut registry = HttpInstanceRegistry::default();
        let request = |mcp_url: &str| HttpInstanceRegistrationRequest {
            instance_id: "33333333-3333-4333-8333-333333333333".to_string(),
            dcc_type: "maya".to_string(),
            mcp_url: mcp_url.to_string(),
            capabilities_fingerprint: None,
            adapter_version: None,
            scene: None,
            ttl_secs: None,
        };
        for url in [
            "https://remote.example:9443/mcp?token=secret",
            "https://remote.example:9443/mcp#fragment",
        ] {
            let error = registry
                .register(request(url), UNIX_EPOCH)
                .expect_err("MCP URL query/fragment must be rejected");
            assert!(error.to_string().contains("query and fragment"));
        }
    }

    #[test]
    fn rejects_mcp_url_userinfo() {
        let mut registry = HttpInstanceRegistry::default();
        let err = registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: "44444444-4444-4444-8444-444444444444".to_string(),
                    dcc_type: "maya".to_string(),
                    mcp_url: "https://user:secret@203.0.113.7:8765/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: None,
                    scene: None,
                    ttl_secs: None,
                },
                SystemTime::now(),
            )
            .unwrap_err();

        assert!(err.to_string().contains("userinfo is not allowed"));
    }

    #[test]
    fn public_literal_ipv6_registration_remains_dispatch_eligible() {
        let mut registry = HttpInstanceRegistry::default();
        registry
            .register(
                HttpInstanceRegistrationRequest {
                    instance_id: "55555555-5555-4555-8555-555555555555".to_string(),
                    dcc_type: "maya".to_string(),
                    mcp_url: "https://[2606:4700:4700::1111]:8765/mcp".to_string(),
                    capabilities_fingerprint: None,
                    adapter_version: None,
                    scene: None,
                    ttl_secs: None,
                },
                SystemTime::now(),
            )
            .unwrap();
        let entry = registry.live_entries(SystemTime::now()).pop().unwrap();
        assert_eq!(entry.host, "2606:4700:4700::1111");
        assert!(crate::gateway::capability_service::safe_discovery_target(
            &entry
        ));
    }

    #[tokio::test]
    async fn client_heartbeat_retries_transient_5xx_with_backoff() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let handler_attempts = attempts.clone();
        let app = Router::new().route(
            "/v1/instances/heartbeat",
            post(move || {
                let attempts = handler_attempts.clone();
                async move {
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    if attempt < 2 {
                        StatusCode::BAD_GATEWAY.into_response()
                    } else {
                        axum::Json(serde_json::json!({
                            "ok": true,
                            "success": true,
                            "operation": "heartbeat",
                            "instance_id": "11111111-1111-4111-8111-111111111111",
                            "instance_short": "11111111",
                            "registered_at": 123,
                            "heartbeat_interval_secs": 10
                        }))
                        .into_response()
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = HttpRegistrationClient::new(format!("http://{addr}"))
            .unwrap()
            .with_retry_policy(RegistrationRetryPolicy::new(
                4,
                Duration::from_millis(1),
                Duration::from_millis(5),
            ));
        let response = client
            .heartbeat(&HttpInstanceHeartbeatRequest {
                instance_id: "11111111-1111-4111-8111-111111111111".to_string(),
                capabilities_fingerprint: Some("fp-2".to_string()),
                scene: Some("shot.ma".to_string()),
            })
            .await
            .unwrap();

        assert_eq!(response.operation.as_deref(), Some("heartbeat"));
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }
}

#[cfg(test)]
#[path = "http_registration_retry_tests.rs"]
mod retry_tests;
