//! Immutable file manifests for Gateway review publications.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const PAGE_NAME: &str = "index.html";
pub const MAX_PAGE_BYTES: usize = 512 * 1024;
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_VERSION_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FILES: usize = 32;

pub fn valid_id(value: &str) -> bool {
    value.len() == 32 && lower_hex(value)
}

pub fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && lower_hex(value)
}

fn lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Paths are relative URL paths in a manifest. They never name files on a host.
pub fn valid_file_name(value: &str) -> bool {
    value.len() <= 180
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicationFile {
    pub digest: String,
    pub size_bytes: usize,
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer_job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

pub type PublicationFiles = BTreeMap<String, PublicationFile>;

#[derive(Debug, Clone, Serialize)]
pub struct PublicationSummary {
    pub id: String,
    pub version: i64,
    pub title: String,
    pub project_id: Option<String>,
    pub job_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct Publication {
    #[serde(flatten)]
    pub summary: PublicationSummary,
    pub files: PublicationFiles,
}
