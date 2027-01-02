use super::*;
use std::fs;

const SCOPE: Scope<'static> = Scope {
    account: "studio",
    project: "show",
};

fn roundtrip(bytes: &[u8]) -> Segment {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("1.segment");
    let second = root.path().join("2.segment");
    archive_closed(&first, SCOPE, bytes).unwrap();
    archive_closed(&second, SCOPE, bytes).unwrap();
    let encoded = fs::read(&first).unwrap();
    assert_eq!(encoded, fs::read(&second).unwrap());
    assert!(encoded.len() <= HEADER + bytes.len());
    let segment = Segment::read(encoded.as_slice(), SCOPE).unwrap();
    assert_eq!(segment.original(), bytes);
    segment
}

#[test]
fn mixed_endings_non_utf8_and_missing_final_newline_preserve_offsets() {
    let raw = b"\xff\x00\r\n42 cancelled\n\ttrace\r\nfailed failed\nfailed";
    let segment = roundtrip(raw);
    let matches = segment.find(b"failed", 1).unwrap();
    assert!(matches.truncated);
    assert_eq!(
        matches.hits,
        [Location {
            line: 4,
            offset: 25
        }]
    );
    let all = segment.find(b"failed", 2).unwrap();
    assert!(!all.truncated);
    assert_eq!(
        all.hits[1],
        Location {
            line: 5,
            offset: 39
        }
    );
    assert!(segment.find(b"unknown", 1).unwrap().hits.is_empty());
    assert!(segment.find(b"", 1).is_err());
    assert!(segment.find(b"a\nb", 1).is_err());
    assert!(segment.find(b"failure", 0).is_err());
    assert!(segment.find(b"failure", 1025).is_err());
}

#[test]
fn repeated_templates_preserve_lexical_numbers_and_literal_unicode() {
    let mut bytes = Vec::new();
    for id in 0..3000 {
        bytes.extend_from_slice(
            format!("trace={id:08} Δt=-0.000{id}ms host=blender\r\n").as_bytes(),
        );
        bytes.extend_from_slice(format!("task={id} maya cancelled\n").as_bytes());
    }
    let encoded = templates::encode(&bytes).unwrap();
    assert_eq!(templates::decode(&encoded).unwrap(), bytes);
    let segment = roundtrip(&bytes);
    assert_eq!(
        segment.find(b"trace=00001234", 1).unwrap().hits[0].line,
        2469
    );
}

#[test]
fn arbitrary_bytes_and_dictionary_overflow_fall_back_without_loss() {
    roundtrip(b"");
    let mut state = 123456789u32;
    let noise: Vec<_> = (0..32768)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    roundtrip(&noise);
    let mut many = Vec::new();
    for i in 0..512 {
        many.extend_from_slice(&[b'a' + (i / 26) as u8, b'a' + (i % 26) as u8, b'\n']);
    }
    assert!(templates::encode(&many).is_none());
    roundtrip(&many);
    roundtrip(&vec![b'0'; MAX_BYTES]);
}

#[test]
fn interrupted_and_conflicting_writes_leave_the_original_intact() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("closed.segment");
    archive_closed(&path, SCOPE, b"cancelled").unwrap();
    let encoded = fs::read(&path).unwrap();
    assert!(archive_closed(&path, SCOPE, b"ready").is_err());
    assert_eq!(fs::read(&path).unwrap(), encoded);
    assert!(archive_closed(&root.path().join("large"), SCOPE, &vec![0; MAX_BYTES + 1]).is_err());
    assert!(!root.path().join("large").exists());
    for end in 0..encoded.len() {
        assert!(Segment::read(&encoded[..end], SCOPE).is_err());
    }
    for i in 0..encoded.len() {
        let mut changed = encoded.clone();
        changed[i] ^= 1;
        assert!(Segment::read(changed.as_slice(), SCOPE).is_err());
    }
    for other in [
        Scope {
            account: "other",
            ..SCOPE
        },
        Scope {
            project: "other",
            ..SCOPE
        },
    ] {
        assert!(
            matches!(Segment::read(encoded.as_slice(),other), Err(e) if e.kind()==io::ErrorKind::PermissionDenied)
        );
    }
}

#[test]
fn malformed_template_references_and_expansion_are_bounded() {
    for bad in [
        &[0][..],
        &[255],
        &[255, 0, 0, 0],
        &[255, 33],
        &[255, 1, 0, 0, 0, 0, 1, b'x'],
    ] {
        assert!(templates::decode(bad).is_err());
    }
    let mut oversized = vec![255, 0, 0, 16];
    oversized.extend_from_slice(&[b'x'; 4096]);
    oversized.extend_from_slice(&[0; 1024]);
    assert!(templates::decode(&oversized).is_err());
}

#[test]
fn task_matches_agree_with_an_independent_linear_scan() {
    let mut bytes = Vec::new();
    let mut expected = Vec::new();
    for i in 0..512 {
        let outcome = match i % 4 {
            0 => "failed",
            1 => "cancelled",
            2 => "unknown",
            _ => "ok",
        };
        let line = format!(
            "task={} trace={i:08} outcome={outcome} private=[REDACTED]\r\n",
            i % 9
        );
        if let Some(pos) = line.find("task=3 ") {
            expected.push(Location {
                line: i + 1,
                offset: bytes.len() + pos,
            });
        }
        bytes.extend_from_slice(line.as_bytes());
    }
    let segment = roundtrip(&bytes);
    let matches = segment.find(b"task=3 ", 1024).unwrap();
    assert_eq!(matches.hits, expected);
    assert!(!matches.truncated);
    for event in [b"failed".as_slice(), b"cancelled", b"unknown", b"ok"] {
        assert_eq!(segment.find(event, 1024).unwrap().hits.len(), 128);
    }
}

#[test]
fn partition_boundaries_cannot_be_concatenated_or_omitted() {
    let a = Scope {
        account: "ab",
        project: "c",
    };
    let b = Scope {
        account: "a",
        project: "bc",
    };
    assert_ne!(a.key().unwrap(), b.key().unwrap());
    assert!(
        Scope {
            account: " ",
            ..SCOPE
        }
        .key()
        .is_err()
    );
    assert!(
        Scope {
            project: "",
            ..SCOPE
        }
        .key()
        .is_err()
    );
}
