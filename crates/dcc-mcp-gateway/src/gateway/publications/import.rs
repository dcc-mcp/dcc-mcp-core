use base64::{Engine, engine::general_purpose::STANDARD};
use dcc_mcp_artefact::publication::{MAX_FILE_BYTES, PublicationFile, valid_sha256};
use dcc_mcp_artefact::{hash_bytes_sha256, parse_sha256_uri};
use dcc_mcp_gateway_core::resource_uri::{decode_resource_uri, encode_resource_uri};
use serde::Deserialize;
use serde_json::Value;

use super::{ServiceError, bad_request, validate_key};
use crate::gateway::backend_client::ops::read_resource_with_limit;
use crate::gateway::capability_service::ensure_safe_backend_target;
use crate::gateway::http_registration::entry_discovery_mcp_url;
use crate::gateway::state::GatewayState;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Source {
    Uri(String),
    FileRef(SourceRef),
}

/// DCC tools return both complete FileRefs and projections of their optional fields.
#[derive(Default, Deserialize)]
pub(super) struct SourceRef {
    uri: String,
    instance_id: Option<String>,
    digest: Option<String>,
    size_bytes: Option<u64>,
    mime: Option<String>,
    producer_job_id: Option<String>,
    tool_call_id: Option<String>,
}

impl Source {
    pub(super) async fn fetch(
        self,
        gs: &GatewayState,
        default_owner: Option<&str>,
        budget: usize,
    ) -> Result<(PublicationFile, Vec<u8>), ServiceError> {
        let source = match self {
            Source::Uri(uri) => SourceRef {
                uri,
                ..Default::default()
            },
            Source::FileRef(source) => source,
        };
        let (qualified_owner, uri) = match decode_resource_uri(&source.uri) {
            Some((owner, uri)) => (Some(owner), uri),
            None => (None, source.uri),
        };
        let hex = parse_sha256_uri(&uri)
            .filter(|hex| valid_sha256(hex))
            .ok_or_else(|| bad_request("Use a content-addressed artefact FileRef"))?;
        let digest = format!("sha256:{hex}");
        if source.digest.as_ref().is_some_and(|value| value != &digest) {
            return Err(bad_request("FileRef digest does not match its URI"));
        }
        let limit = budget.min(MAX_FILE_BYTES);
        if source.size_bytes.is_some_and(|size| size > limit as u64) {
            return Err(bad_request("FileRef exceeds the publication size limit"));
        }
        validate_key(source.producer_job_id.as_deref(), "producer_job_id")?;
        let owner = source
            .instance_id
            .as_deref()
            .or(qualified_owner.as_deref())
            .or(default_owner)
            .filter(|owner| !owner.trim().is_empty())
            .ok_or_else(|| {
                bad_request("An unqualified FileRef requires the producing instance_id")
            })?;
        let entry = gs
            .resolve_instance_async(Some(owner), None)
            .await
            .map_err(|e| bad_request(format!("Cannot resolve producing instance: {e}")))?;
        if qualified_owner.as_ref().is_some_and(|prefix| {
            !entry
                .instance_id
                .simple()
                .to_string()
                .starts_with(&prefix.to_ascii_lowercase())
        }) {
            return Err(bad_request(
                "FileRef instance_id disagrees with its qualified URI",
            ));
        }
        if !gs.policy.allows_dcc(&entry.dcc_type) {
            return Err(ServiceError::new(
                "policy-denied",
                "Gateway policy excludes the producing DCC",
            ));
        }
        ensure_safe_backend_target(&entry)?;
        let url = entry_discovery_mcp_url(&entry);
        if url.is_empty() {
            return Err(bad_request("Producing instance has no resource endpoint"));
        }
        let response = read_resource_with_limit(
            &gs.http_client,
            &gs.resilience,
            &url,
            &uri,
            gs.backend_timeout,
            Some(limit.div_ceil(3) * 4 + 8192),
        )
        .await
        .map_err(|e| ServiceError::new("backend-error", e))?;
        let Some([item]) = response
            .get("contents")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return Err(bad_request(
                "Expected one resource from the producing instance",
            ));
        };
        if item.get("uri").and_then(Value::as_str) != Some(&uri) {
            return Err(bad_request(
                "Producing instance returned a different resource URI",
            ));
        }
        let bytes = match (
            item.get("blob").and_then(Value::as_str),
            item.get("text").and_then(Value::as_str),
        ) {
            (Some(blob), None) if blob.len() <= limit.div_ceil(3) * 4 => STANDARD
                .decode(blob)
                .map_err(|_| bad_request("Invalid base64 FileRef body"))?,
            (None, Some(text)) if text.len() <= limit => text.as_bytes().to_vec(),
            _ => return Err(bad_request("Invalid or oversized FileRef body")),
        };
        if bytes.len() > limit
            || source
                .size_bytes
                .is_some_and(|size| size != bytes.len() as u64)
            || hash_bytes_sha256(&bytes) != hex
        {
            return Err(bad_request(
                "FileRef body failed size or SHA-256 verification",
            ));
        }
        let mime = source
            .mime
            .as_deref()
            .or_else(|| item.get("mimeType").and_then(Value::as_str))
            .unwrap_or("application/octet-stream");
        if mime.len() > 128 || mime.chars().any(char::is_control) {
            return Err(bad_request("Invalid FileRef MIME type"));
        }
        if source
            .tool_call_id
            .as_ref()
            .is_some_and(|id| id.len() > 256 || id.chars().any(char::is_control))
        {
            return Err(bad_request("Invalid FileRef tool_call_id"));
        }
        Ok((
            PublicationFile {
                digest,
                size_bytes: bytes.len(),
                mime: mime.into(),
                source_uri: encode_resource_uri(&entry.instance_id, &uri),
                instance_id: Some(entry.instance_id.to_string()),
                producer_job_id: source.producer_job_id,
                tool_call_id: source.tool_call_id,
            },
            bytes,
        ))
    }
}
