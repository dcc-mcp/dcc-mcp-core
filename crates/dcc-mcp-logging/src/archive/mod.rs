//! Optional immutable segments for already closed, caller-authorized log bytes.
//!
//! No active file discovery, retention, or transport. The embedding application
//! authenticates the caller and supplies the authorized account and project.
//! Scope checks detect misrouting, not forgery. Protect the directory as you
//! would the original logs. Never return raw bytes to an untrusted viewer.

#[cfg(feature = "python-bindings")]
pub mod python;
mod templates;

use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::Path;
use tempfile::NamedTempFile;

/// Maximum raw payload for a single closed segment.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAGIC: &[u8] = b"DCCLOG\x01";
const HASH_LEN: usize = 32;
const HEADER: usize = MAGIC.len() + HASH_LEN + 1 + HASH_LEN;
const RAW: u8 = 0;
const ZSTD: u8 = 1;
const TEMPLATES: u8 = 2;

/// Trusted partition supplied by the application, independent of query text.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub account: &'a str,
    pub project: &'a str,
}

impl Scope<'_> {
    fn key(self) -> io::Result<[u8; HASH_LEN]> {
        let mut digest = Sha256::new();
        for field in [self.account, self.project] {
            if field.trim().is_empty() || field.len() > 256 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            digest.update((field.len() as u32).to_le_bytes());
            digest.update(field.as_bytes());
        }
        Ok(digest.finalize().into())
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid log segment")
}

/// Publish exactly once. The caller supplies a new destination in an existing
/// private directory. A failed write cannot replace an earlier segment.
pub fn archive_closed(path: &Path, scope: Scope<'_>, bytes: &[u8]) -> io::Result<()> {
    let key = scope.key()?;
    if bytes.len() > MAX_BYTES {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut payload = zstd::bulk::compress(bytes, 3)?;
    let mut codec = ZSTD;
    if let Some(encoded) = templates::encode(bytes) {
        let compressed = zstd::bulk::compress(&encoded, 3)?;
        if compressed.len() < payload.len() {
            (codec, payload) = (TEMPLATES, compressed);
        }
    }
    let data = if payload.len() < bytes.len() {
        payload.as_slice()
    } else {
        codec = RAW;
        bytes
    };
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(MAGIC)?;
    temp.write_all(&key)?;
    temp.write_all(&[codec])?;
    temp.write_all(&checksum(&key, codec, data))?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

fn checksum(key: &[u8], codec: u8, bytes: &[u8]) -> [u8; HASH_LEN] {
    Sha256::new()
        .chain_update(key)
        .chain_update([codec])
        .chain_update(bytes)
        .finalize()
        .into()
}

/// A verified in-memory segment. No Debug implementation to avoid leaking logs.
pub struct Segment(Vec<u8>);

impl Segment {
    /// Validate a single segment from an already scoped reader.
    pub fn read(mut source: impl Read, scope: Scope<'_>) -> io::Result<Self> {
        let key = scope.key()?;
        let mut header = [0; HEADER];
        source.read_exact(&mut header)?;
        if !header.starts_with(MAGIC) {
            return Err(invalid());
        }
        let codec_at = MAGIC.len() + HASH_LEN;
        if header[MAGIC.len()..codec_at] != key {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let codec = header[codec_at];
        let mut payload = Vec::new();
        source
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut payload)?;
        if payload.len() > MAX_BYTES || checksum(&key, codec, &payload) != header[codec_at + 1..] {
            return Err(invalid());
        }
        match codec {
            RAW => Ok(Self(payload)),
            ZSTD | TEMPLATES => {
                let mut decoder = zstd::bulk::Decompressor::new()?;
                decoder.window_log_max(22)?;
                let decoded = decoder.decompress(&payload, MAX_BYTES)?;
                if codec == ZSTD {
                    Ok(Self(decoded))
                } else {
                    templates::decode(&decoded).map(Self)
                }
            }
            _ => Err(invalid()),
        }
    }

    /// Original bytes for an authorized local restore. No transcoding.
    pub fn original(&self) -> &[u8] {
        &self.0
    }

    /// Return the first literal match per LF-delimited record. Results expose
    /// positions only. The embedding application owns any redaction for export.
    pub fn find(&self, needle: &[u8], limit: usize) -> io::Result<Matches> {
        if needle.is_empty()
            || needle.len() > 1024
            || !(1..=1024).contains(&limit)
            || needle.contains(&b'\n')
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let search = memchr::memmem::Finder::new(needle);
        let mut hits = Vec::new();
        let mut offset = 0;
        for (index, line) in self.0.split_inclusive(|&b| b == b'\n').enumerate() {
            if let Some(pos) = search.find(line) {
                if hits.len() == limit {
                    return Ok(Matches {
                        hits,
                        truncated: true,
                    });
                }
                hits.push(Location {
                    line: index + 1,
                    offset: offset + pos,
                });
            }
            offset += line.len();
        }
        Ok(Matches {
            hits,
            truncated: false,
        })
    }
}

/// One-based source line and zero-based byte offset of the literal match.
#[derive(Debug, PartialEq, Eq)]
pub struct Location {
    pub line: usize,
    pub offset: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Matches {
    pub hits: Vec<Location>,
    pub truncated: bool,
}

#[cfg(test)]
mod tests;
