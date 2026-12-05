//! Import upstreams from a pasted MCP client configuration snippet.
//!
//! The only supported way to obtain a vendor bridge token is the vendor's own
//! UI copying a client config JSON blob. Shapes differ between applications,
//! so parsing is deliberately tolerant:
//!
//! ```json
//! {"mcpServers": {"maya-2027": {"url": "http://127.0.0.1:27210/mcp",
//!                              "headers": {"Authorization": "Bearer ..."}}}}
//! ```
//!
//! Accepted variations: the map may be under `mcpServers`, `servers` or
//! `mcp.servers`; entries may be wrapped in `{"server": {...}}`; `url` may be
//! spelled `endpoint`/`baseUrl`; `type` (for example `"http"`) is ignored; and
//! a bare single entry without a wrapper map also parses.

use std::collections::BTreeMap;

use serde_json::Value;

use super::config::UpstreamEntry;

/// One upstream recovered from a pasted config, plus how it was matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedUpstream {
    /// Entry ready for [`super::config::UpstreamConfigFile::upsert`].
    pub entry: UpstreamEntry,
    /// Whether the entry already carried an `Authorization` header.
    pub has_credentials: bool,
}

/// Import failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamImportError {
    /// The snippet is not valid JSON.
    InvalidJson(String),
    /// JSON parsed, but no MCP server entry was recognised.
    NoServerEntries,
    /// An entry was recognised but is missing a usable URL.
    MissingUrl(String),
    /// An entry failed [`UpstreamEntry::validate`].
    InvalidEntry {
        /// Entry name as parsed, when one was available.
        name: String,
        /// Validation message.
        message: String,
    },
    /// Two imported entries resolve to the same upstream name. Rejected as a
    /// whole so an import never silently overwrites part of itself.
    DuplicateName(String),
    /// A `name` override was given for a snippet with several servers.
    AmbiguousNameOverride(usize),
}

impl std::fmt::Display for UpstreamImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(err) => write!(f, "invalid JSON: {err}"),
            Self::NoServerEntries => write!(
                f,
                "no MCP server entries found (expected \"mcpServers\" or \"servers\")"
            ),
            Self::MissingUrl(name) => {
                write!(f, "entry {name:?} has no \"url\" (or \"endpoint\")")
            }
            Self::InvalidEntry { name, message } => {
                write!(f, "entry {name:?} is invalid: {message}")
            }
            Self::DuplicateName(name) => write!(
                f,
                "the snippet yields more than one upstream named {name:?}; nothing was imported"
            ),
            Self::AmbiguousNameOverride(count) => write!(
                f,
                "a name override applies to a single server, but the snippet has {count}; \
                 import without \"name\" or paste one server at a time"
            ),
        }
    }
}

impl std::error::Error for UpstreamImportError {}

/// Parse a pasted snippet into upstream entries.
///
/// `name_override` replaces every parsed name (useful when the pasted key is
/// opaque such as `"maya"`, or when several sessions share a template name).
/// `dcc_type_override` does the same for the bucket. When neither an override
/// nor anything inferable is available, the bucket falls back to the entry
/// name, which keeps custom hosts working without a hardcoded DCC list.
pub fn import_mcp_client_config(
    raw: &str,
    name_override: Option<&str>,
    dcc_type_override: Option<&str>,
) -> Result<Vec<ImportedUpstream>, UpstreamImportError> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| UpstreamImportError::InvalidJson(err.to_string()))?;
    let map = server_map(&value).ok_or(UpstreamImportError::NoServerEntries)?;
    if name_override.is_some_and(|name| !name.trim().is_empty()) && map.len() > 1 {
        return Err(UpstreamImportError::AmbiguousNameOverride(map.len()));
    }

    let mut out = Vec::with_capacity(map.len());
    let mut names = std::collections::HashSet::new();
    for (key, raw_entry) in map {
        let entry = import_entry(&key, raw_entry, name_override, dcc_type_override)?;
        if !names.insert(entry.entry.name.clone()) {
            return Err(UpstreamImportError::DuplicateName(entry.entry.name));
        }
        out.push(entry);
    }
    if out.is_empty() {
        return Err(UpstreamImportError::NoServerEntries);
    }
    Ok(out)
}

fn server_map(value: &Value) -> Option<Vec<(String, Value)>> {
    for pointer in ["/mcpServers", "/servers", "/mcp/servers"] {
        if let Some(object) = value.pointer(pointer).and_then(Value::as_object) {
            return Some(
                object
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            );
        }
    }
    // A bare single entry: {"url": ..., "headers": ...}
    if value.get("url").or_else(|| value.get("endpoint")).is_some() {
        return Some(vec![(
            value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("upstream")
                .to_string(),
            value.clone(),
        )]);
    }
    None
}

fn import_entry(
    key: &str,
    raw_entry: Value,
    name_override: Option<&str>,
    dcc_type_override: Option<&str>,
) -> Result<ImportedUpstream, UpstreamImportError> {
    // Some clients nest the real object under "server".
    let entry = raw_entry.get("server").unwrap_or(&raw_entry);
    let url = entry
        .get("url")
        .or_else(|| entry.get("endpoint"))
        .or_else(|| entry.get("baseUrl"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| UpstreamImportError::MissingUrl(key.to_string()))?;

    let headers = parse_headers(entry.get("headers"))?;
    let has_credentials = headers.keys().any(|key| {
        key.eq_ignore_ascii_case("authorization") || key.to_ascii_lowercase().contains("token")
    });

    let name = name_override
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(key)
        .to_string();
    let dcc_type = dcc_type_override
        .map(str::trim)
        .filter(|dcc| !dcc.is_empty())
        .map(str::to_string)
        .or_else(|| {
            entry
                .get("dcc_type")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| name.to_ascii_lowercase());

    let upstream = UpstreamEntry {
        name: name.clone(),
        url: url.to_string(),
        dcc_type,
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    };
    upstream
        .validate()
        .map_err(|message| UpstreamImportError::InvalidEntry { name, message })?;
    Ok(ImportedUpstream {
        entry: upstream,
        has_credentials,
    })
}

fn parse_headers(raw: Option<&Value>) -> Result<BTreeMap<String, String>, UpstreamImportError> {
    let mut headers = BTreeMap::new();
    match raw {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (key, value) in map {
                let value = match value {
                    Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                if !value.trim().is_empty() {
                    headers.insert(key.clone(), value);
                }
            }
        }
        Some(_) => {
            return Err(UpstreamImportError::InvalidJson(
                "\"headers\" must be an object".to_string(),
            ));
        }
    }
    Ok(headers)
}
