//! Integration tests for `SharedSceneBuffer` and `chunked` (`R2-UC-29`).

use dcc_mcp_shm::SharedBuffer;
use dcc_mcp_shm::chunked::{read_chunked, write_chunked};
use dcc_mcp_shm::compress;
use dcc_mcp_shm::error::ShmError;
use dcc_mcp_shm::scene::{SceneDataKind, SharedSceneBuffer};

#[test]
fn test_compressed_flag_persisted_in_meta_and_json() {
    // 1. Compressible payload with use_compression=true -> compressed = true.
    let compressible: Vec<u8> = (0..32u8).cycle().take(1024).collect();
    let ssb_comp = SharedSceneBuffer::write(
        &compressible,
        SceneDataKind::Geometry,
        Some("Maya".into()),
        true,
    )
    .unwrap();
    assert!(ssb_comp.meta.compressed);
    let json_comp: serde_json::Value =
        serde_json::from_str(&ssb_comp.to_descriptor_json().unwrap()).unwrap();
    assert_eq!(
        json_comp["meta"]["compressed"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(ssb_comp.read().unwrap(), compressible);

    // 2. Incompressible payload with use_compression=true -> compressed = false.
    let mut state: u32 = 0x1234_5678;
    let incompressible: Vec<u8> = (0..256)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8
        })
        .collect();
    let ssb_incomp =
        SharedSceneBuffer::write(&incompressible, SceneDataKind::Arbitrary, None, true).unwrap();
    assert!(!ssb_incomp.meta.compressed);
    let json_incomp: serde_json::Value =
        serde_json::from_str(&ssb_incomp.to_descriptor_json().unwrap()).unwrap();
    assert_eq!(
        json_incomp["meta"]["compressed"],
        serde_json::Value::Bool(false)
    );
    assert_eq!(ssb_incomp.read().unwrap(), incompressible);

    // 3. Empty payload with use_compression=true -> compressed = false.
    let ssb_empty = SharedSceneBuffer::write(b"", SceneDataKind::Arbitrary, None, true).unwrap();
    assert!(!ssb_empty.meta.compressed);
    assert_eq!(ssb_empty.read().unwrap(), b"");

    // 4. Explicit use_compression=false -> compressed = false.
    let ssb_raw =
        SharedSceneBuffer::write(&compressible, SceneDataKind::Geometry, None, false).unwrap();
    assert!(!ssb_raw.meta.compressed);
    assert_eq!(ssb_raw.read().unwrap(), compressible);
}

#[test]
fn test_uncompressed_precompressed_lz4_bytes_not_speculatively_decompressed() {
    let original = b"Maya vertex cache payload ".repeat(32);
    let precompressed = compress::compress(&original).unwrap();

    let ssb =
        SharedSceneBuffer::write(&precompressed, SceneDataKind::Arbitrary, None, false).unwrap();
    assert!(!ssb.meta.compressed);
    // Must return the exact pre-compressed LZ4 bytes verbatim, NOT `original`.
    assert_eq!(ssb.read().unwrap(), precompressed);
}

#[test]
fn test_inline_read_detects_corrupt_lz4_and_never_falls_back() {
    let payload: Vec<u8> = (0..32u8).cycle().take(1024).collect();
    let ssb = SharedSceneBuffer::write(&payload, SceneDataKind::Geometry, None, true).unwrap();
    assert!(ssb.meta.compressed);

    let dj: serde_json::Value = serde_json::from_str(&ssb.to_descriptor_json().unwrap()).unwrap();
    let name = dj["storage"]["name"].as_str().unwrap();
    let id = dj["storage"]["id"].as_str().unwrap();

    let backing = SharedBuffer::open(name, id).unwrap();
    backing.write(b"not-valid-lz4").unwrap();

    let err = ssb.read().unwrap_err();
    assert!(
        matches!(err, ShmError::DecompressionError(_)),
        "expected DecompressionError, got {err:?}"
    );
}

#[test]
fn test_inline_read_rejects_oversized_lz4_bomb() {
    let payload: Vec<u8> = (0..32u8).cycle().take(512).collect();
    let ssb = SharedSceneBuffer::write(&payload, SceneDataKind::Geometry, None, true).unwrap();
    assert!(ssb.meta.compressed);

    let dj: serde_json::Value = serde_json::from_str(&ssb.to_descriptor_json().unwrap()).unwrap();
    let name = dj["storage"]["name"].as_str().unwrap();
    let id = dj["storage"]["id"].as_str().unwrap();
    let capacity = dj["storage"]["capacity"].as_u64().unwrap() as usize;

    let bomb = compress::compress(&vec![0u8; 4096]).unwrap();
    assert!(
        bomb.len() <= capacity,
        "test setup invariant: bomb ({}) must fit in capacity ({capacity})",
        bomb.len()
    );

    let backing = SharedBuffer::open(name, id).unwrap();
    backing.write(&bomb).unwrap();

    let err = ssb.read().unwrap_err();
    assert!(
        matches!(err, ShmError::DecompressionError(_)),
        "expected DecompressionError on LZ4 bomb, got {err:?}"
    );
}

#[test]
fn test_inline_read_rejects_truncated_lz4_output_length() {
    let payload: Vec<u8> = (0..32u8).cycle().take(512).collect();
    let ssb = SharedSceneBuffer::write(&payload, SceneDataKind::Geometry, None, true).unwrap();
    assert!(ssb.meta.compressed);

    let dj: serde_json::Value = serde_json::from_str(&ssb.to_descriptor_json().unwrap()).unwrap();
    let name = dj["storage"]["name"].as_str().unwrap();
    let id = dj["storage"]["id"].as_str().unwrap();

    // Valid LZ4 frame whose decompressed length (16) != meta.total_bytes (512).
    let shorter = compress::compress(&[0u8; 16]).unwrap();
    let backing = SharedBuffer::open(name, id).unwrap();
    backing.write(&shorter).unwrap();

    let err = ssb.read().unwrap_err();
    assert!(
        matches!(err, ShmError::DecompressionError(_)),
        "expected DecompressionError on length mismatch, got {err:?}"
    );
}

#[test]
fn test_inline_read_repeated_reuses_buffer() {
    let payload = b"Houdini particle frame ".repeat(200);
    let ssb = SharedSceneBuffer::write(
        &payload,
        SceneDataKind::AnimationCache,
        Some("Houdini".into()),
        true,
    )
    .unwrap();
    for _ in 0..25 {
        assert_eq!(ssb.read().unwrap(), payload);
    }
}

#[test]
fn test_chunked_mixed_compressible_and_incompressible_roundtrip() {
    // Chunk 0: compressible (512 bytes), Chunk 1: incompressible (512 bytes).
    let mut payload: Vec<u8> = (0..16u8).cycle().take(512).collect();
    let mut state: u32 = 0xDEAD_BEEF;
    for _ in 0..512 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        payload.push((state >> 24) as u8);
    }

    let (buffers, manifest) = write_chunked(&payload, 512, true).unwrap();
    assert_eq!(manifest.chunks.len(), 2);
    assert!(manifest.chunks[0].compressed);
    assert!(!manifest.chunks[1].compressed);

    let recovered = read_chunked(&manifest).unwrap();
    drop(buffers);
    assert_eq!(recovered, payload);
}

#[test]
fn test_chunked_read_rejects_oversized_lz4_chunk() {
    let payload: Vec<u8> = (0..32u8).cycle().take(2048).collect();
    let (buffers, manifest) = write_chunked(&payload, 1024, true).unwrap();
    assert_eq!(manifest.chunks.len(), 2);
    assert!(manifest.chunks[0].compressed);

    let bomb = compress::compress(&vec![0u8; 4096]).unwrap();
    assert!(
        bomb.len() <= manifest.chunks[0].descriptor.capacity,
        "bomb ({}) must fit in chunk 0 capacity ({})",
        bomb.len(),
        manifest.chunks[0].descriptor.capacity
    );

    let chunk0 = SharedBuffer::open(
        &manifest.chunks[0].descriptor.name,
        &manifest.chunks[0].descriptor.id,
    )
    .unwrap();
    chunk0.write(&bomb).unwrap();

    let err = read_chunked(&manifest).unwrap_err();
    drop(buffers);
    assert!(
        matches!(err, ShmError::DecompressionError(_)),
        "expected DecompressionError on oversized chunk, got {err:?}"
    );
}
