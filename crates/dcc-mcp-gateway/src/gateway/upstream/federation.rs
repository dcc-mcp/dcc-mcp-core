//! MCP handshake, namespacing, snapshots, and call routing for one upstream.
//!
//! Each upstream is represented in the capability index as one deterministic
//! instance UUID, so no new routing table is required. Tool names are
//! namespaced as `<upstream>__<native tool name>`: the double underscore is the
//! gateway's existing skill/action separator, which means adapter tools and
//! vendor-native tools can never collide, and the `search → describe → call`
//! contract keeps working unchanged.

use std::time::{Duration, Instant};

use dcc_mcp_client::{McpClientError, McpHttpClient};
use dcc_mcp_jsonrpc::{MCP_PROTOCOL_VERSION_HEADER, MCP_SESSION_HEADER, McpTool};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use uuid::Uuid;

use dcc_mcp_gateway_core::capability::CapabilityRecord;

use super::config::{UpstreamEntry, redact_entry_json, redact_entry_secrets};

/// One tool as advertised by an upstream, plus its namespaced gateway name.
#[derive(Debug, Clone)]
pub struct UpstreamTool {
    /// Name the upstream expects in `tools/call`.
    pub native_name: String,
    /// Name exposed through the gateway (`<upstream>__<native>`).
    pub gateway_name: String,
    /// Tool definition with the namespaced name substituted.
    pub definition: McpTool,
    /// `_meta` preserved verbatim, including MCP Apps UI hints.
    pub meta: Option<serde_json::Map<String, Value>>,
}

/// Cached `tools/list` view of one upstream.
#[derive(Debug, Clone)]
pub struct UpstreamSnapshot {
    /// Tools in upstream order.
    pub tools: Vec<UpstreamTool>,
    /// Protocol version negotiated by `initialize`.
    pub protocol_version: String,
    /// When the snapshot was fetched.
    pub fetched_at: Instant,
}

impl UpstreamSnapshot {
    /// Whether the snapshot is still inside `ttl`.
    #[must_use]
    pub fn is_fresh(&self, ttl: Duration) -> bool {
        self.fetched_at.elapsed() < ttl
    }

    /// Capability records for the index.
    #[must_use]
    pub fn records(
        &self,
        entry: &UpstreamEntry,
        linked_instance_id: Option<Uuid>,
    ) -> Vec<CapabilityRecord> {
        let instance_id = upstream_instance_id(&entry.name);
        let handle = dcc_mcp_gateway_core::capability::ExternalUpstreamRef {
            upstream: &entry.name,
            dcc_type: &entry.dcc_type,
            native: entry.native,
            linked_instance_id,
        };
        let tools: Vec<McpTool> = self
            .tools
            .iter()
            .map(|tool| tool.definition.clone())
            .collect();
        dcc_mcp_gateway_core::capability::build_records_from_external_upstream(
            instance_id,
            handle,
            &tools,
        )
        .records
    }
}

/// Deterministic instance UUID for an upstream name.
///
/// Using a v5 UUID keeps slugs stable across gateway restarts and across
/// reregistration, so a slug an agent cached stays valid as long as the
/// upstream entry keeps its name.
#[must_use]
pub fn upstream_instance_id(name: &str) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("dcc-mcp-upstream:{name}").as_bytes(),
    )
}

/// Namespaced gateway tool name for one upstream tool.
///
/// Names that fit the adapter tool-name ceiling are `<upstream>__<native>`.
/// Longer names keep a readable prefix of the native name and end with an
/// 8-hex-digit FNV-1a hash of the full native name, so two native names that
/// share a long prefix still map to distinct gateway names. The hash is
/// stable across builds, which keeps cached slugs valid across restarts.
#[must_use]
pub fn namespaced_tool_name(upstream: &str, native_name: &str) -> String {
    let name = format!("{upstream}__{native_name}");
    if name.len() <= dcc_mcp_naming::MAX_TOOL_NAME_LEN {
        return name;
    }
    let hash = format!("{:08x}", fnv1a_32(native_name.as_bytes()));
    // `<upstream>__<prefix>_<hash>`
    let budget =
        dcc_mcp_naming::MAX_TOOL_NAME_LEN.saturating_sub(upstream.len() + 2 + 1 + hash.len());
    let prefix: String = native_name.chars().take(budget).collect();
    format!("{upstream}__{prefix}_{hash}")
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Failure classes surfaced to agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamCallError {
    /// The bridge is not answering at all (stopped, port closed, DNS, timeouts).
    Unreachable {
        /// Redacted detail.
        message: String,
    },
    /// The upstream rejected the credential.
    AuthExpired {
        /// Redacted detail.
        message: String,
    },
    /// Any other HTTP-level failure.
    Http {
        /// Status line.
        status: String,
        /// Redacted body.
        message: String,
    },
    /// The tool ran and returned an error result. Carried verbatim, including
    /// consent/approval errors, so agents can react to the original payload.
    ToolError {
        /// The raw `tools/call` result.
        result: Value,
    },
    /// A protocol-level problem (bad handshake, unsupported version, …).
    Protocol {
        /// Redacted detail.
        message: String,
    },
}

impl UpstreamCallError {
    /// Stable machine-readable kind for the gateway error envelope.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Unreachable { .. } => "upstream-unavailable",
            Self::AuthExpired { .. } => "upstream-auth-expired",
            Self::Http { .. } => "upstream-http-error",
            Self::ToolError { .. } => "upstream-tool-error",
            Self::Protocol { .. } => "upstream-protocol-error",
        }
    }

    /// Agent-facing message. Never contains raw credentials.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unreachable { message } => format!(
                "external MCP upstream is unreachable: {message}. The host application's MCP \
                 bridge may be switched off; enable it in the application and retry."
            ),
            Self::AuthExpired { message } => format!(
                "external MCP upstream rejected the credential ({message}). The token is very \
                 likely stale: reopen the application's MCP preferences page and copy the client \
                 configuration JSON again, then import it with the same upstream name."
            ),
            Self::Http { status, message } => {
                format!("external MCP upstream returned HTTP {status}: {message}")
            }
            Self::ToolError { .. } => {
                "external MCP upstream returned a tool error; see the preserved result payload"
                    .to_string()
            }
            Self::Protocol { message } => {
                format!("external MCP upstream protocol error: {message}")
            }
        }
    }

    /// Whether the failure means the upstream should be marked unavailable.
    #[must_use]
    pub fn marks_unavailable(&self) -> bool {
        matches!(self, Self::Unreachable { .. } | Self::Protocol { .. })
    }
}

/// Build a client for one upstream.
///
/// Headers are applied verbatim; `Origin` is never added because vendor
/// bridges reject browser-style origins. Protocol/session headers are owned by
/// the client so a malformed operator-supplied value cannot desync the
/// handshake.
pub fn build_client(
    entry: &UpstreamEntry,
    timeout: Duration,
) -> Result<McpHttpClient, UpstreamCallError> {
    let mut headers = HeaderMap::new();
    for (key, value) in &entry.headers {
        let name = HeaderName::from_bytes(key.trim().as_bytes()).map_err(|err| {
            UpstreamCallError::Protocol {
                message: format!("invalid header name {key:?}: {err}"),
            }
        })?;
        let value =
            HeaderValue::from_str(value.trim()).map_err(|_| UpstreamCallError::Protocol {
                message: format!("invalid value for header {key:?}"),
            })?;
        headers.insert(name, value);
    }
    headers.remove(CONTENT_TYPE);
    headers.remove(MCP_SESSION_HEADER);
    headers.remove(MCP_PROTOCOL_VERSION_HEADER);

    let mut client = McpHttpClient::with_timeout(entry.url.trim(), timeout)
        .map_err(|err| UpstreamCallError::Protocol {
            message: redact_entry_secrets(entry, &err.to_string()),
        })?
        .with_headers(headers);
    if let Some(protocol_version) = entry.protocol_version.as_deref() {
        client = client
            .with_protocol_version(protocol_version)
            .map_err(|err| UpstreamCallError::Protocol {
                message: err.to_string(),
            })?;
    }
    Ok(client)
}

/// Run `initialize` + `tools/list` and build a snapshot.
///
/// Any server session created during `initialize` is terminated in a detached
/// bounded task via [`SessionCleanupGuard`], so a slow `DELETE` never causes a
/// discovery timeout to discard valid fetched tools and a cancelled discovery
/// still cleans up its session.
pub async fn fetch_snapshot(
    entry: &UpstreamEntry,
    timeout: Duration,
) -> Result<UpstreamSnapshot, UpstreamCallError> {
    let mut guard = SessionCleanupGuard::new(build_client(entry, timeout)?, entry);
    let initialized = guard
        .client_mut()
        .initialize()
        .await
        .map_err(|err| map_client_error(entry, err))?;
    let tools = guard
        .client_mut()
        .tools_list_all()
        .await
        .map_err(|err| map_client_error(entry, err))?;

    Ok(UpstreamSnapshot {
        tools: namespace_tools(&entry.name, tools),
        protocol_version: initialized.protocol_version,
        fetched_at: Instant::now(),
    })
}

/// Map native tools to unique gateway names, independent of listing order.
///
/// Names that are not slug-safe are skipped. When two or more native tools map
/// to the same gateway name, *all* of them are excluded: keeping a "winner"
/// would let a reordered listing silently route a saved gateway name to a
/// different native tool.
pub(crate) fn namespace_tools(upstream: &str, tools: Vec<McpTool>) -> Vec<UpstreamTool> {
    let mut candidates = Vec::with_capacity(tools.len());
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for tool in tools {
        let gateway_name = namespaced_tool_name(upstream, &tool.name);
        if gateway_name == tool.name || dcc_mcp_naming::validate_tool_name(&gateway_name).is_err() {
            tracing::warn!(
                upstream = %upstream,
                tool = %tool.name,
                "skipping upstream tool whose namespaced name is not slug-safe"
            );
            continue;
        }
        *counts.entry(gateway_name.clone()).or_insert(0) += 1;
        candidates.push((gateway_name, tool));
    }

    let mut namespaced = Vec::with_capacity(candidates.len());
    for (gateway_name, mut tool) in candidates {
        if counts.get(&gateway_name).copied().unwrap_or(0) > 1 {
            tracing::warn!(
                upstream = %upstream,
                tool = %tool.name,
                gateway_name = %gateway_name,
                "excluding upstream tools whose namespaced names collide"
            );
            continue;
        }
        let native_name = std::mem::replace(&mut tool.name, gateway_name.clone());
        let meta = tool.meta.clone();
        namespaced.push(UpstreamTool {
            native_name,
            gateway_name,
            definition: tool,
            meta,
        });
    }
    namespaced
}

/// Describe one namespaced tool by returning the upstream's own definition.
#[must_use]
pub fn describe_upstream_tool(snapshot: &UpstreamSnapshot, gateway_name: &str) -> Option<McpTool> {
    snapshot
        .tools
        .iter()
        .find(|tool| tool.gateway_name == gateway_name)
        .map(|tool| tool.definition.clone())
}

/// Invoke one namespaced tool on the upstream.
///
/// `meta` is forwarded unchanged so MCP Apps and progress tokens keep working.
/// Tool-level errors are returned verbatim as [`UpstreamCallError::ToolError`];
/// nothing is retried and no consent token is synthesized.
pub async fn call_upstream_tool(
    entry: &UpstreamEntry,
    timeout: Duration,
    snapshot: &UpstreamSnapshot,
    gateway_name: &str,
    arguments: Value,
    meta: Option<Value>,
) -> Result<Value, UpstreamCallError> {
    let tool = snapshot
        .tools
        .iter()
        .find(|tool| tool.gateway_name == gateway_name)
        .ok_or_else(|| UpstreamCallError::Protocol {
            message: format!("tool {gateway_name:?} is no longer advertised by the upstream"),
        })?;

    let mut guard = SessionCleanupGuard::new(build_client(entry, timeout)?, entry);
    guard
        .client_mut()
        .initialize()
        .await
        .map_err(|err| map_client_error(entry, err))?;
    let result = guard
        .client_mut()
        .tools_call(tool.native_name.clone(), arguments, meta)
        .await
        .map_err(|err| map_client_error(entry, err))?;

    let value = serde_json::to_value(&result).unwrap_or(Value::Null);
    if result.is_error {
        return Err(UpstreamCallError::ToolError { result: value });
    }
    Ok(value)
}

const SESSION_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Ensures any stateful `Mcp-Session-Id` acquired by a short-lived client is
/// terminated in a detached bounded task when the operation finishes or is
/// cancelled (e.g. by a cold-discovery timeout).
struct SessionCleanupGuard {
    client: Option<McpHttpClient>,
    entry: UpstreamEntry,
}

impl SessionCleanupGuard {
    fn new(client: McpHttpClient, entry: &UpstreamEntry) -> Self {
        Self {
            client: Some(client),
            entry: entry.clone(),
        }
    }

    fn client_mut(&mut self) -> &mut McpHttpClient {
        self.client.as_mut().expect("client present until drop")
    }
}

impl Drop for SessionCleanupGuard {
    fn drop(&mut self) {
        let Some(mut client) = self.client.take() else {
            return;
        };
        if client.session_id().is_none() {
            return;
        }
        let entry = self.entry.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                match tokio::time::timeout(SESSION_CLOSE_TIMEOUT, client.close()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        tracing::debug!(
                            upstream = %entry.name,
                            error = %redact_entry_secrets(&entry, &err.to_string()),
                            "failed to terminate short-lived upstream MCP session"
                        );
                    }
                    Err(_) => {
                        tracing::debug!(
                            upstream = %entry.name,
                            "timed out terminating short-lived upstream MCP session"
                        );
                    }
                }
            });
        }
    }
}

/// Map a transport/protocol failure to an agent-facing error.
///
/// Every free-form string is passed through [`redact_entry_secrets`] so neither
/// `Bearer` tokens nor any other configured header value can leak through an
/// upstream that echoes credentials back in error bodies or JSON-RPC messages.
pub(crate) fn map_client_error(entry: &UpstreamEntry, err: McpClientError) -> UpstreamCallError {
    let redact = |text: &str| redact_entry_secrets(entry, text);
    match err {
        McpClientError::HttpStatus { status, body } => {
            let body = redact(&body);
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                UpstreamCallError::AuthExpired {
                    message: format!("HTTP {status}: {}", truncate(&body)),
                }
            } else {
                UpstreamCallError::Http {
                    status: status.to_string(),
                    message: truncate(&body),
                }
            }
        }
        McpClientError::Request(err) => UpstreamCallError::Unreachable {
            message: redact(&err.to_string()),
        },
        McpClientError::JsonRpc {
            code,
            message,
            data,
        } => {
            // Classify on the complete, unredacted diagnostic so a marker past
            // the truncation point (or inside a masked span) still counts.
            let raw_data = data.as_ref().map(Value::to_string).unwrap_or_default();
            let auth_failure = code == -32001
                || [message.as_str(), raw_data.as_str()]
                    .iter()
                    .any(|text| looks_like_credential_failure(text));
            // Redact decoded JSON strings before serialising: escaping would
            // otherwise hide a secret containing `"` or `\` from the redactor.
            let detail = match data {
                Some(mut data) => {
                    redact_entry_json(entry, &mut data);
                    format!("code {code}: {} ({data})", redact(&message))
                }
                None => format!("code {code}: {}", redact(&message)),
            };
            let detail = truncate(&detail);
            if auth_failure {
                UpstreamCallError::AuthExpired { message: detail }
            } else {
                UpstreamCallError::Protocol { message: detail }
            }
        }
        other => UpstreamCallError::Protocol {
            message: redact(&other.to_string()),
        },
    }
}

fn truncate(text: &str) -> String {
    const MAX: usize = 400;
    if text.chars().count() <= MAX {
        return text.trim().to_string();
    }
    let mut out: String = text.chars().take(MAX).collect();
    out.push('…');
    out
}

/// Whether a JSON-RPC diagnostic reports a rejected credential.
///
/// User-approval failures (`consent_token` missing, unknown, used, expired)
/// mention tokens too, but they are tool-level decisions that must reach the
/// agent unchanged, never be relabeled as an expired bridge credential.
fn looks_like_credential_failure(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("consent") {
        return false;
    }
    ["unauthorized", "401", "bearer", "token"]
        .iter()
        .any(|marker| lower.contains(marker))
}
