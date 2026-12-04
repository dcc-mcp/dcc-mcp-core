//! `SharedSceneBuffer` — high-level wrapper for sharing DCC scene data
//! between processes.
//!
//! This is the primary user-facing type that upper-layer crates (e.g.
//! `dcc-mcp-ipc`) interact with.
//!
//! # Data Model
//! A `SharedSceneBuffer` holds a single *scene snapshot*:
//!  - Geometry vertices
//!  - Animation cache frames
//!  - Screenshot / framebuffer captures
//!
//! Data ≤ `INLINE_THRESHOLD` (default 256 MiB) is written into a single
//! `SharedBuffer`.  Larger data uses the chunked protocol.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::buffer::{BufferDescriptor, SharedBuffer, short_id};
use crate::chunked::{self, ChunkManifest, DEFAULT_CHUNK_SIZE};
use crate::compress;
use crate::error::{ShmError, ShmResult};

/// Payloads smaller than this are stored inline; larger payloads use chunked
/// transfer.
pub const INLINE_THRESHOLD: usize = DEFAULT_CHUNK_SIZE;

/// Kind of DCC scene data stored in this buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneDataKind {
    /// Raw geometry vertices / normals / UVs.
    Geometry,
    /// Animation cache (per-frame transforms / blend-shapes).
    AnimationCache,
    /// Framebuffer / screenshot (PNG, JPEG, raw RGBA).
    Screenshot,
    /// Arbitrary / unknown data kind.
    #[default]
    Arbitrary,
}

/// Thin envelope holding either an inline buffer or a chunk manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "storage", rename_all = "snake_case")]
pub enum StorageKind {
    /// Small payload stored in a single buffer.
    Inline(BufferDescriptor),
    /// Large payload stored as multiple chunks.
    Chunked(ChunkManifest),
}

/// Metadata attached to every `SharedSceneBuffer`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneBufferMeta {
    /// Unique transfer id.
    pub id: String,
    /// What kind of data is stored.
    pub kind: SceneDataKind,
    /// Total logical byte count (before any compression).
    pub total_bytes: usize,
    /// Whether the stored payload is LZ4-compressed.
    #[serde(default)]
    pub compressed: bool,
    /// DCC that produced this data.
    pub source_dcc: Option<String>,
    /// ISO-8601 timestamp (UTC).
    pub created_at: String,
}

/// High-level shared scene buffer, suitable for cross-process DCC data
/// exchange with zero-copy semantics within the same machine.
pub struct SharedSceneBuffer {
    pub meta: SceneBufferMeta,
    storage: StorageKind,
    /// Inline buffer (kept alive so the file is not deleted).
    _inline_buf: Option<SharedBuffer>,
    /// Chunk buffers (kept alive).
    _chunk_bufs: Vec<SharedBuffer>,
}

impl SharedSceneBuffer {
    /// Write `data` into a new `SharedSceneBuffer`.
    ///
    /// Automatically selects inline vs chunked storage.
    /// Set `use_compression = true` to compress with LZ4.
    pub fn write(
        data: &[u8],
        kind: SceneDataKind,
        source_dcc: Option<String>,
        use_compression: bool,
    ) -> ShmResult<Self> {
        let id = short_id();
        let now = chrono_lite_now();
        let total_bytes = data.len();

        let (storage, inline_buf, chunk_bufs, actual_compressed) =
            if total_bytes <= INLINE_THRESHOLD {
                // ── Inline path ──────────────────────────────────────────────────
                let (to_write, compressed): (Cow<'_, [u8]>, bool) = if use_compression {
                    let c = compress::compress(data)?;
                    if compress::should_compress(total_bytes, c.len()) {
                        (Cow::Owned(c), true)
                    } else {
                        (Cow::Borrowed(data), false)
                    }
                } else {
                    (Cow::Borrowed(data), false)
                };

                let buf = SharedBuffer::create(to_write.len().max(1))?;
                buf.write_with_compression(&to_write, compressed)?;
                let desc = BufferDescriptor::from_buffer(&buf)?;

                (StorageKind::Inline(desc), Some(buf), vec![], compressed)
            } else {
                // ── Chunked path ─────────────────────────────────────────────────
                let (bufs, manifest) =
                    chunked::write_chunked(data, DEFAULT_CHUNK_SIZE, use_compression)?;
                let any_compressed = manifest.chunks.iter().any(|c| c.compressed);
                (StorageKind::Chunked(manifest), None, bufs, any_compressed)
            };

        let meta = SceneBufferMeta {
            id,
            kind,
            total_bytes,
            compressed: actual_compressed,
            source_dcc,
            created_at: now,
        };

        tracing::debug!(
            id = %meta.id,
            kind = ?meta.kind,
            total_bytes,
            compressed = meta.compressed,
            storage = match &storage { StorageKind::Inline(_) => "inline", StorageKind::Chunked(_) => "chunked" },
            "SharedSceneBuffer written"
        );

        Ok(Self {
            meta,
            storage,
            _inline_buf: inline_buf,
            _chunk_bufs: chunk_bufs,
        })
    }

    /// Read the original (uncompressed) bytes back out.
    pub fn read(&self) -> ShmResult<Vec<u8>> {
        match &self.storage {
            StorageKind::Inline(desc) => {
                let opened;
                let buf = match self._inline_buf.as_ref() {
                    Some(b) => b,
                    None => {
                        opened = SharedBuffer::open(&desc.name, &desc.id)?;
                        &opened
                    }
                };
                let (raw, header_compressed) = buf.read_with_compressed()?;
                if self.meta.compressed || header_compressed {
                    let decompressed =
                        compress::decompress_with_limit(&raw, self.meta.total_bytes)?;
                    if decompressed.len() != self.meta.total_bytes {
                        return Err(ShmError::DecompressionError(format!(
                            "decompressed length {} does not match expected total_bytes {}",
                            decompressed.len(),
                            self.meta.total_bytes
                        )));
                    }
                    Ok(decompressed)
                } else {
                    Ok(raw)
                }
            }
            StorageKind::Chunked(manifest) => {
                let cached = if self._chunk_bufs.is_empty() {
                    None
                } else {
                    Some(self._chunk_bufs.as_slice())
                };
                chunked::read_chunked_with_buffers(manifest, cached)
            }
        }
    }

    /// Serialise the descriptor (meta + storage info) to JSON for
    /// cross-process handoff.
    pub fn to_descriptor_json(&self) -> ShmResult<String> {
        let obj = serde_json::json!({
            "meta": &self.meta,
            "storage": &self.storage,
        });
        serde_json::to_string(&obj).map_err(|e| ShmError::Internal(e.to_string()))
    }

    /// Whether data is stored in a single inline buffer.
    pub fn is_inline(&self) -> bool {
        matches!(self.storage, StorageKind::Inline(_))
    }

    /// Whether data is stored across multiple chunks.
    pub fn is_chunked(&self) -> bool {
        matches!(self.storage, StorageKind::Chunked(_))
    }
}

// Minimal timestamp without pulling in `chrono`.
fn chrono_lite_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{}", secs)
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    mod test_inline {
        use super::*;

        #[test]
        fn test_small_payload_is_inline() {
            let data = b"small geometry chunk";
            let ssb =
                SharedSceneBuffer::write(data, SceneDataKind::Geometry, Some("Maya".into()), false)
                    .unwrap();
            assert!(ssb.is_inline());
            assert!(!ssb.is_chunked());
        }

        #[test]
        fn test_read_roundtrip_inline() {
            let data: Vec<u8> = (0..1024).map(|i| (i % 256) as u8).collect();
            let ssb = SharedSceneBuffer::write(&data, SceneDataKind::AnimationCache, None, false)
                .unwrap();
            let out = ssb.read().unwrap();
            assert_eq!(out, data);
        }

        #[test]
        fn test_metadata_kind_set() {
            let ssb = SharedSceneBuffer::write(
                b"frame",
                SceneDataKind::Screenshot,
                Some("Blender".into()),
                false,
            )
            .unwrap();
            assert_eq!(ssb.meta.kind, SceneDataKind::Screenshot);
            assert_eq!(ssb.meta.source_dcc.as_deref(), Some("Blender"));
        }

        #[test]
        fn test_descriptor_json_contains_meta() {
            let ssb =
                SharedSceneBuffer::write(b"test", SceneDataKind::Arbitrary, None, false).unwrap();
            let json = ssb.to_descriptor_json().unwrap();
            assert!(json.contains("total_bytes"));
        }
    }

    mod test_inline_compressed {
        use super::*;

        #[test]
        fn test_compressed_inline_roundtrip() {
            let data = vec![0xCCu8; 8192]; // highly compressible
            let ssb = SharedSceneBuffer::write(&data, SceneDataKind::Geometry, None, true).unwrap();
            assert!(ssb.is_inline());
            let out = ssb.read().unwrap();
            assert_eq!(out.len(), data.len());
        }
    }

    mod test_chunked {
        use super::*;

        #[test]
        fn test_large_payload_uses_chunked() {
            // Build data just above INLINE_THRESHOLD to force chunked path.
            // But that's 256 MiB — too large for a unit test.  Instead we
            // use a very small INLINE_THRESHOLD via chunked API directly.
            let data: Vec<u8> = (0..2000).map(|i| (i % 256) as u8).collect();
            // Use chunked API directly to verify read_chunked.
            let (buffers, manifest) = chunked::write_chunked(&data, 500, false).unwrap();
            let out = chunked::read_chunked(&manifest).unwrap();
            drop(buffers); // keep temp files alive until after read
            assert_eq!(out, data);
        }
    }
}
