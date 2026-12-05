//! On-disk upstream configuration.
//!
//! Upstreams are operator-owned local data, so they live next to the other
//! per-user gateway state under [`dcc_mcp_paths::get_config_dir()`] rather than
//! in a repo checkout. The file can carry `Authorization` headers, so it is
//! written atomically and — on Unix — with owner-only permissions.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Environment variable that overrides the upstream config location.
pub const ENV_UPSTREAMS_PATH: &str = "DCC_MCP_UPSTREAMS_PATH";

/// Default TTL for a federated `tools/list` snapshot.
///
/// Vendor bridges do not emit `listChanged` notifications (Maya's bridge
/// documents "no SSE stream"), so freshness is time-based: within the TTL the
/// cached snapshot is served, after it the next access refetches.
pub const DEFAULT_UPSTREAM_TOOL_TTL_SECS: u64 = 300;

/// Longest accepted upstream name.
///
/// Gateway tool names are <upstream>__<native> and share the adapter tool-name
/// ceiling (64). Capping the upstream at 32 leaves room for the separator, a
/// readable native-name prefix, and the collision hash suffix, so a long
/// upstream name can never make every one of its tools unaddressable.
pub const MAX_UPSTREAM_NAME_LEN: usize = 32;

/// Mask used wherever a secret is rendered.
pub const REDACTED: &str = "********";

/// One configured external MCP upstream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamEntry {
    /// Operator-facing name; also the slug instance segment and the tool
    /// namespace prefix. Must be slug-safe (`[a-z0-9_-]`).
    pub name: String,
    /// Streamable HTTP endpoint, for example `http://127.0.0.1:27210/mcp`.
    pub url: String,
    /// Registry bucket the upstream's tools are indexed under, so
    /// `search --dcc-type maya` finds them next to adapter tools.
    pub dcc_type: String,
    /// Request headers. Treated as secret: never echoed by the API or CLI.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// True when this is the host application's own MCP server.
    #[serde(default)]
    pub native: bool,
    /// Optional protocol version to request during `initialize`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    /// Snapshot TTL in seconds; defaults to [`DEFAULT_UPSTREAM_TOOL_TTL_SECS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_ttl_secs: Option<u64>,
    /// Disabled upstreams stay on disk but are skipped by the gateway.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl UpstreamEntry {
    /// TTL applied to this upstream's tool snapshot.
    #[must_use]
    pub fn tool_ttl(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.tool_ttl_secs
                .unwrap_or(DEFAULT_UPSTREAM_TOOL_TTL_SECS)
                .max(1),
        )
    }

    /// Validate the fields that must be slug-safe and non-empty.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("upstream name must not be empty".to_string());
        }
        if name != self.name || self.dcc_type.trim() != self.dcc_type {
            return Err(
                "upstream name and dcc_type must not have leading or trailing whitespace"
                    .to_string(),
            );
        }
        if name.len() > MAX_UPSTREAM_NAME_LEN
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!(
                "upstream name {name:?} must be 1-{MAX_UPSTREAM_NAME_LEN} ASCII letters, digits, '_' or '-'"
            ));
        }
        if name.contains("__") {
            return Err(format!(
                "upstream name {name:?} must not contain \"__\"; it is the tool namespace separator"
            ));
        }
        let dcc = self.dcc_type.trim();
        if !dcc_mcp_gateway_core::capability::is_valid_dcc_bucket(dcc) {
            return Err(format!(
                "dcc_type {dcc:?} must be a lower-case slug-safe bucket such as \"maya\""
            ));
        }
        let url = reqwest::Url::parse(self.url.trim())
            .map_err(|err| format!("url {:?} is invalid: {err}", self.url))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("url must use http or https".to_string());
        }
        if url.username() != "" || url.password().is_some() {
            return Err("url must not embed credentials; use headers instead".to_string());
        }
        if url.scheme() == "http" && !is_loopback_host(&url) {
            return Err(
                "url must use https unless it targets a loopback host (127.0.0.1, ::1, localhost)"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// Serialise this entry with every header value masked.
    #[must_use]
    pub fn redacted(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "name": self.name,
            "url": self.url,
            "dcc_type": self.dcc_type,
            "native": self.native,
            "enabled": self.enabled,
        });
        if let Some(protocol_version) = &self.protocol_version {
            value["protocol_version"] = serde_json::json!(protocol_version);
        }
        if let Some(ttl) = self.tool_ttl_secs {
            value["tool_ttl_secs"] = serde_json::json!(ttl);
        }
        value["header_names"] = serde_json::json!(self.headers.keys().collect::<Vec<_>>());
        // Never emit raw header values: they carry bearer credentials.
        value["headers"] = serde_json::json!(redact_headers(&self.headers));
        value
    }
}

/// Whether `url` addresses the local machine, the only place plain HTTP may
/// carry upstream credentials.
pub(crate) fn is_loopback_host(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// Whole on-disk file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamConfigFile {
    /// Schema version, bumped only for breaking layout changes.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Configured upstreams in insertion order.
    #[serde(default)]
    pub upstreams: Vec<UpstreamEntry>,
}

fn default_schema_version() -> u32 {
    1
}

impl UpstreamConfigFile {
    /// Find an entry by exact name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&UpstreamEntry> {
        self.upstreams.iter().find(|entry| entry.name == name)
    }

    /// Insert or replace an entry by name, preserving position.
    pub fn upsert(&mut self, entry: UpstreamEntry) {
        match self
            .upstreams
            .iter_mut()
            .find(|existing| existing.name == entry.name)
        {
            Some(existing) => *existing = entry,
            None => self.upstreams.push(entry),
        }
    }

    /// Remove an entry by name; returns whether anything was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.upstreams.len();
        self.upstreams.retain(|entry| entry.name != name);
        self.upstreams.len() != before
    }
}

/// Read the config file, returning an empty config when it does not exist.
pub fn read_config(path: &Path) -> Result<UpstreamConfigFile, String> {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            if raw.trim().is_empty() {
                return Ok(UpstreamConfigFile::default());
            }
            serde_json::from_str(&raw)
                .map_err(|err| format!("{}: invalid upstream config: {err}", path.display()))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(UpstreamConfigFile::default()),
        Err(err) => Err(format!(
            "{}: cannot read upstream config: {err}",
            path.display()
        )),
    }
}

/// Split a parsed config into entries that pass [`UpstreamEntry::validate`]
/// (and have a unique name) and the names of the ones that do not.
///
/// A hand-edited file can contain entries the API would refuse, for example a
/// credential-bearing non-loopback `http://` URL. Such entries must never be
/// able to connect, so callers drop or reject them before publishing.
#[must_use]
pub fn partition_valid(config: UpstreamConfigFile) -> (UpstreamConfigFile, Vec<String>) {
    let mut valid = UpstreamConfigFile {
        schema_version: config.schema_version,
        upstreams: Vec::with_capacity(config.upstreams.len()),
    };
    let mut rejected = Vec::new();
    for entry in config.upstreams {
        if entry.validate().is_ok() && valid.get(&entry.name).is_none() {
            valid.upstreams.push(entry);
        } else {
            rejected.push(entry.name);
        }
    }
    (valid, rejected)
}

/// Whether two endpoint URLs are the same endpoint for credential reuse.
///
/// Scheme and host are case-insensitive and default ports are implied (URL
/// parsing normalises both); path, query, and trailing slashes are compared
/// exactly because they can address different resources.
#[must_use]
pub fn same_endpoint(a: &str, b: &str) -> bool {
    match (reqwest::Url::parse(a.trim()), reqwest::Url::parse(b.trim())) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.trim() == b.trim(),
    }
}

/// Write the config atomically, creating the parent directory with restricted
/// permissions and truncating the file mode to owner-only on Unix.
pub fn write_config(path: &Path, config: &UpstreamConfigFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("{}: cannot create directory: {err}", parent.display()))?;
        restrict_directory(parent)?;
    }
    let body = serde_json::to_string_pretty(config)
        .map_err(|err| format!("cannot serialise upstream config: {err}"))?;
    let temp_path = temp_sibling(path);
    {
        let mut file = std::fs::File::create(&temp_path)
            .map_err(|err| format!("{}: cannot create temp file: {err}", temp_path.display()))?;
        file.write_all(body.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|err| format!("{}: cannot write temp file: {err}", temp_path.display()))?;
    }
    restrict_file(&temp_path)?;
    std::fs::rename(&temp_path, path).map_err(|err| {
        let _ = std::fs::remove_file(&temp_path);
        format!("{}: cannot replace upstream config: {err}", path.display())
    })?;
    restrict_file(path)?;
    Ok(())
}

fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    path.with_file_name(name)
}

#[cfg(unix)]
fn restrict_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|err| format!("{}: cannot restrict permissions: {err}", path.display()))
}

#[cfg(not(unix))]
fn restrict_file(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn restrict_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|err| format!("{}: cannot restrict permissions: {err}", path.display()))
}

#[cfg(not(unix))]
fn restrict_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Default config path: `<config dir>/gateway/upstreams.json`.
pub fn default_upstreams_path() -> PathBuf {
    dcc_mcp_paths::get_config_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("gateway")
        .join("upstreams.json")
}

/// Resolve the config path, honouring [`ENV_UPSTREAMS_PATH`].
#[must_use]
pub fn resolve_upstreams_path() -> PathBuf {
    match std::env::var(ENV_UPSTREAMS_PATH) {
        Ok(raw) if !raw.trim().is_empty() => PathBuf::from(raw.trim()),
        _ => default_upstreams_path(),
    }
}

/// Replace every header value with [`REDACTED`].
#[must_use]
pub fn redact_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .keys()
        .map(|key| (key.clone(), REDACTED.to_string()))
        .collect()
}

/// Redact secrets from a free-form string (error bodies, probe output).
///
/// Vendor bridges echo the rejected credential in some failure bodies. Any
/// `Bearer <value>` occurrence is masked before the text reaches a log line,
/// an API response, or the CLI.
#[must_use]
pub fn redact_secrets(text: &str) -> String {
    const BEARER: &str = "Bearer ";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find(BEARER) {
        let (head, tail) = rest.split_at(idx + BEARER.len());
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
            .unwrap_or(tail.len());
        if end > 0 {
            out.push_str(REDACTED);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Redact every configured header value of `entry` from `text`, then apply
/// [`redact_secrets`].
///
/// Upstreams may echo any credential, not only `Bearer` tokens (for example an
/// `X-Api-Key`), so each non-empty configured value — and the token part of
/// `Bearer <token>` values — is masked wherever it appears.
#[must_use]
pub fn redact_entry_secrets(entry: &UpstreamEntry, text: &str) -> String {
    redact_secrets(&mask_spans(text, &entry_secret_values(entry)))
}

/// Redact configured secrets from every string (and key) inside a JSON value.
///
/// Must run on the decoded value *before* serialisation: JSON escaping turns a
/// secret containing `"` or `\` into a different byte sequence that a textual
/// redactor would no longer match.
pub fn redact_entry_json(entry: &UpstreamEntry, value: &mut serde_json::Value) {
    let secrets = entry_secret_values(entry);
    redact_json_strings(value, &|text| redact_secrets(&mask_spans(text, &secrets)));
}

fn redact_json_strings(value: &mut serde_json::Value, redact: &dyn Fn(&str) -> String) {
    match value {
        serde_json::Value::String(text) => *text = redact(text),
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_strings(item, redact);
            }
        }
        serde_json::Value::Object(map) => {
            let entries = std::mem::take(map);
            for (key, mut item) in entries {
                redact_json_strings(&mut item, redact);
                map.insert(redact(&key), item);
            }
        }
        _ => {}
    }
}

/// Every configured header value plus the token part of `Bearer` values.
fn entry_secret_values(entry: &UpstreamEntry) -> Vec<String> {
    let mut secrets = Vec::new();
    for value in entry.headers.values() {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        secrets.push(value.to_string());
        if let Some(token) = value
            .get(..7)
            .filter(|prefix| prefix.eq_ignore_ascii_case("bearer "))
            .and_then(|_| value.get(7..))
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            secrets.push(token.to_string());
        }
    }
    secrets
}

/// Mask every occurrence of every secret, matched against the *original*
/// text: all spans are collected first, overlapping spans are merged, and each
/// merged span is replaced once. Sequential `replace` calls would let a short
/// secret corrupt a longer one (`abc` vs `abcdef`) and leak its suffix.
fn mask_spans(text: &str, secrets: &[String]) -> String {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        let mut from = 0;
        while let Some(offset) = text[from..].find(secret.as_str()) {
            let start = from + offset;
            spans.push((start, start + secret.len()));
            from = start + 1;
            while !text.is_char_boundary(from) {
                from += 1;
            }
        }
    }
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in merged {
        out.push_str(&text[cursor..start]);
        out.push_str(REDACTED);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// Result of a one-shot connectivity probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamProbeOutcome {
    /// Whether `initialize` + `tools/list` both succeeded.
    pub ok: bool,
    /// Negotiated protocol version on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    /// Number of tools advertised by the upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_count: Option<usize>,
    /// Stable failure kind on error (`unreachable`, `auth-expired`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Redacted human-readable detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}
