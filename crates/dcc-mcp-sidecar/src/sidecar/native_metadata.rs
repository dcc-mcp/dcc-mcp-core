//! Adapter-published registry metadata fed through a sidecar-watched file.
//!
//! In GUI hosts the per-DCC registry row is owned by the Rust sidecar, so an
//! in-process adapter has no channel to add facts that only it can observe
//! (for example whether the host's own MCP bridge is serving). Pulling them
//! over host RPC would run on the host's main thread, which is exactly what
//! the sidecar exists to avoid. Instead the adapter atomically replaces a
//! small JSON file and the sidecar merges validated keys into its row on every
//! heartbeat tick.
//!
//! # File format (`schema` 1)
//!
//! ```json
//! {"schema": 1, "writer_pid": 4242, "seq": 7, "probed_at_unix": 1764990000,
//!  "metadata": {"native_mcp_bridge": "serving",
//!               "native_mcp_bridge_url": "http://127.0.0.1:27210/mcp"}}
//! ```
//!
//! # Contract
//!
//! * Keys match `^native_mcp_[a-z0-9_]{1,48}$`; at most
//!   [`MAX_KEYS_PER_SAMPLE`] per sample and [`MAX_ACCEPTED_KEYS`] merged. Core
//!   keys never use that prefix, so an adapter cannot overwrite them.
//! * Values are printable ASCII up to [`MAX_VALUE_BYTES`] bytes. Keys ending in
//!   `_url` must be exactly `http://127.0.0.1:<port>/mcp`. Credential-like keys
//!   and `Bearer` values are refused: the file must never carry tokens.
//! * An empty value deletes that key; absent keys are left unchanged.
//! * A sample is accepted only when its `seq` is strictly greater than the
//!   last accepted one from the same `writer_pid`; a new `writer_pid` resets
//!   the sequence.
//! * A sample is accepted or rejected as a whole. A missing, unreadable, or
//!   invalid file keeps the last accepted values and is logged at debug level
//!   only, so it can never disturb the heartbeat or registration.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceKey};
use serde_json::Value;

/// Only supported file schema.
pub(crate) const SCHEMA_VERSION: u64 = 1;
/// Prefix every adapter-published key must carry.
pub(crate) const KEY_PREFIX: &str = "native_mcp_";
/// Longest allowed key suffix after [`KEY_PREFIX`].
pub(crate) const MAX_KEY_SUFFIX_LEN: usize = 48;
/// Most keys one sample may carry.
pub(crate) const MAX_KEYS_PER_SAMPLE: usize = 16;
/// Most non-deleted keys the merged state may hold.
pub(crate) const MAX_ACCEPTED_KEYS: usize = 16;
/// Longest allowed value, in bytes.
pub(crate) const MAX_VALUE_BYTES: usize = 256;
/// Larger files are rejected without being parsed.
const MAX_FILE_BYTES: u64 = 16 * 1024;
/// Key fragments that always indicate a credential.
const CREDENTIAL_KEY_MARKERS: [&str; 5] = [
    "secret",
    "password",
    "authorization",
    "credential",
    "cookie",
];
/// Fragment that indicates a credential unless it is part of the one
/// allowed `_token_mode` suffix, which describes the token *policy*.
const TOKEN_KEY_MARKER: &str = "token";
const ALLOWED_TOKEN_KEY_SUFFIX: &str = "_token_mode";

/// One validated file sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetadataSample {
    pub writer_pid: u32,
    pub seq: u64,
    pub probed_at_unix: u64,
    /// Key → value; an empty value requests deletion.
    pub metadata: BTreeMap<String, String>,
}

/// Why a sample was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SampleRejection {
    Missing,
    Unreadable(String),
    TooLarge,
    Malformed(String),
    InvalidKey(String),
    InvalidValue {
        key: String,
        reason: &'static str,
    },
    TooManyKeys(usize),
    Stale {
        writer_pid: u32,
        seq: u64,
        last_seq: u64,
    },
}

impl std::fmt::Display for SampleRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "metadata file does not exist"),
            Self::Unreadable(err) => write!(f, "metadata file is unreadable: {err}"),
            Self::TooLarge => write!(f, "metadata file exceeds {MAX_FILE_BYTES} bytes"),
            Self::Malformed(err) => write!(f, "metadata file is malformed: {err}"),
            Self::InvalidKey(key) => write!(f, "metadata key {key:?} is not allowed"),
            Self::InvalidValue { key, reason } => {
                write!(f, "metadata value for {key:?} is invalid: {reason}")
            }
            Self::TooManyKeys(count) => write!(f, "metadata would hold {count} keys"),
            Self::Stale {
                writer_pid,
                seq,
                last_seq,
            } => write!(
                f,
                "metadata sample seq {seq} from pid {writer_pid} is not newer than {last_seq}"
            ),
        }
    }
}

/// Parse and validate one file body.
pub(crate) fn parse_sample(raw: &[u8]) -> Result<MetadataSample, SampleRejection> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|err| SampleRejection::Malformed(err.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| SampleRejection::Malformed("top level must be an object".into()))?;
    let unsigned = |field: &str| {
        object.get(field).and_then(Value::as_u64).ok_or_else(|| {
            SampleRejection::Malformed(format!("`{field}` must be an unsigned integer"))
        })
    };
    let schema = unsigned("schema")?;
    if schema != SCHEMA_VERSION {
        return Err(SampleRejection::Malformed(format!(
            "unsupported schema {schema}"
        )));
    }
    let writer_pid = u32::try_from(unsigned("writer_pid")?)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| SampleRejection::Malformed("`writer_pid` must be a positive u32".into()))?;
    let seq = unsigned("seq")?;
    let probed_at_unix = unsigned("probed_at_unix")?;
    let entries = object
        .get("metadata")
        .and_then(Value::as_object)
        .ok_or_else(|| SampleRejection::Malformed("`metadata` must be an object".into()))?;
    if entries.len() > MAX_KEYS_PER_SAMPLE {
        return Err(SampleRejection::TooManyKeys(entries.len()));
    }
    let mut metadata = BTreeMap::new();
    for (key, value) in entries {
        validate_key(key)?;
        let value = value
            .as_str()
            .ok_or_else(|| SampleRejection::InvalidValue {
                key: key.clone(),
                reason: "must be a string",
            })?;
        validate_value(key, value)?;
        metadata.insert(key.clone(), value.to_string());
    }
    Ok(MetadataSample {
        writer_pid,
        seq,
        probed_at_unix,
        metadata,
    })
}

fn validate_key(key: &str) -> Result<(), SampleRejection> {
    let suffix_ok = key.strip_prefix(KEY_PREFIX).is_some_and(|suffix| {
        (1..=MAX_KEY_SUFFIX_LEN).contains(&suffix.len())
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    });
    // The suffix exemption applies to the `token` marker only: every other
    // credential marker is rejected wherever it appears.
    let token_part = key.strip_suffix(ALLOWED_TOKEN_KEY_SUFFIX).unwrap_or(key);
    let names_a_credential = CREDENTIAL_KEY_MARKERS
        .iter()
        .any(|marker| key.contains(marker))
        || token_part.contains(TOKEN_KEY_MARKER);
    if suffix_ok && !names_a_credential {
        Ok(())
    } else {
        Err(SampleRejection::InvalidKey(key.to_string()))
    }
}

fn validate_value(key: &str, value: &str) -> Result<(), SampleRejection> {
    let invalid = |reason| {
        Err(SampleRejection::InvalidValue {
            key: key.to_string(),
            reason,
        })
    };
    if value.len() > MAX_VALUE_BYTES {
        return invalid("longer than 256 bytes");
    }
    if !value.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return invalid("must be printable ASCII");
    }
    if value.to_ascii_lowercase().contains("bearer") {
        return invalid("must not carry credentials");
    }
    if key.ends_with("_url") && !value.is_empty() && !is_loopback_mcp_url(value) {
        return invalid("must be http://127.0.0.1:<port>/mcp");
    }
    Ok(())
}

/// `http://127.0.0.1:<1-5 digit port in 1..=65535>/mcp`, nothing else.
fn is_loopback_mcp_url(value: &str) -> bool {
    value
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix("/mcp"))
        .filter(|port| (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port > 0)
}

/// Watches one metadata file and keeps the sidecar row in sync with it.
#[derive(Debug)]
pub(crate) struct NativeMetadataFeed {
    path: PathBuf,
    /// `(writer_pid, seq)` of the last accepted sample.
    last: Option<(u32, u64)>,
    /// Accepted non-empty values the row must carry.
    accepted: BTreeMap<String, String>,
    /// Keys a sample deleted that may still be on the row.
    pending_deletes: BTreeSet<String>,
}

impl NativeMetadataFeed {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            last: None,
            accepted: BTreeMap::new(),
            pending_deletes: BTreeSet::new(),
        }
    }

    /// Read the file and, if it holds a newer valid sample, merge it.
    ///
    /// Returns the accepted sample, or why the file was not taken.
    pub(crate) fn poll(&mut self) -> Result<MetadataSample, SampleRejection> {
        let raw = read_bounded(&self.path)?;
        let sample = parse_sample(&raw)?;
        self.accept(sample)
    }

    fn accept(&mut self, sample: MetadataSample) -> Result<MetadataSample, SampleRejection> {
        if let Some((pid, last_seq)) = self.last
            && pid == sample.writer_pid
            && sample.seq <= last_seq
        {
            return Err(SampleRejection::Stale {
                writer_pid: sample.writer_pid,
                seq: sample.seq,
                last_seq,
            });
        }
        let mut accepted = self.accepted.clone();
        let mut deletes = self.pending_deletes.clone();
        for (key, value) in &sample.metadata {
            if value.is_empty() {
                accepted.remove(key);
                deletes.insert(key.clone());
            } else {
                accepted.insert(key.clone(), value.clone());
                deletes.remove(key);
            }
        }
        if accepted.len() > MAX_ACCEPTED_KEYS {
            return Err(SampleRejection::TooManyKeys(accepted.len()));
        }
        self.accepted = accepted;
        self.pending_deletes = deletes;
        self.last = Some((sample.writer_pid, sample.seq));
        Ok(sample)
    }

    /// Make the registry row carry exactly the accepted values.
    ///
    /// Reads the row first and writes only when something differs, so an
    /// unchanged file costs no registry write. A row that was rewritten by
    /// someone else is healed on the next call.
    pub(crate) fn reconcile(
        &mut self,
        registry: &FileRegistry,
        key: &ServiceKey,
    ) -> anyhow::Result<bool> {
        let Some(entry) = registry.get(key) else {
            return Ok(false);
        };
        if !self.differs(&entry) {
            self.pending_deletes.clear();
            return Ok(false);
        }
        let found = registry.patch_entry(key, |entry| {
            let changed = self.differs(entry);
            for (name, value) in &self.accepted {
                entry.metadata.insert(name.clone(), value.clone());
            }
            for name in &self.pending_deletes {
                entry.metadata.remove(name);
            }
            changed
        })?;
        if found {
            self.pending_deletes.clear();
        }
        Ok(found)
    }

    fn differs(&self, entry: &ServiceEntry) -> bool {
        self.accepted
            .iter()
            .any(|(name, value)| entry.metadata.get(name) != Some(value))
            || self
                .pending_deletes
                .iter()
                .any(|name| entry.metadata.contains_key(name))
    }

    /// One heartbeat tick: poll the file, then reconcile the row. Never fails:
    /// problems are logged at debug level and the last accepted values stay.
    pub(crate) fn sync(&mut self, registry: &FileRegistry, key: &ServiceKey) {
        match self.poll() {
            Ok(sample) => tracing::debug!(
                writer_pid = sample.writer_pid,
                seq = sample.seq,
                keys = sample.metadata.len(),
                "accepted sidecar metadata sample"
            ),
            Err(SampleRejection::Stale { .. }) => {}
            Err(rejection) => tracing::debug!(
                path = %self.path.display(),
                reason = %rejection,
                "sidecar metadata file not applied; keeping last accepted values"
            ),
        }
        if let Err(err) = self.reconcile(registry, key) {
            tracing::debug!(error = %err, "sidecar metadata reconcile failed; will retry");
        }
    }
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, SampleRejection> {
    // Only regular files are read: opening a FIFO or device could block
    // indefinitely. `metadata` follows symlinks, so a link to one is
    // rejected too.
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(SampleRejection::Unreadable("not a regular file".into())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(SampleRejection::Missing);
        }
        Err(err) => return Err(SampleRejection::Unreadable(err.to_string())),
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(SampleRejection::Missing);
        }
        Err(err) => return Err(SampleRejection::Unreadable(err.to_string())),
    };
    let mut raw = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|err| SampleRejection::Unreadable(err.to_string()))?;
    if raw.len() as u64 > MAX_FILE_BYTES {
        return Err(SampleRejection::TooLarge);
    }
    Ok(raw)
}

#[cfg(test)]
#[path = "native_metadata_tests.rs"]
mod tests;
