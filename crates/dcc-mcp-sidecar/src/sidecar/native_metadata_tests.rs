use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use dcc_mcp_transport::discovery::file_registry::FileRegistry;
use dcc_mcp_transport::discovery::types::{ServiceEntry, ServiceKey};
use serde_json::{Value, json};

use super::*;

const BRIDGE_URL: &str = "http://127.0.0.1:27210/mcp";

fn sample(pid: u32, seq: u64, metadata: Value) -> Vec<u8> {
    json!({
        "schema": 1,
        "writer_pid": pid,
        "seq": seq,
        "probed_at_unix": 1_764_990_000u64,
        "metadata": metadata,
    })
    .to_string()
    .into_bytes()
}

fn write(path: &Path, body: &[u8]) {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body).unwrap();
    std::fs::rename(&tmp, path).unwrap();
}

fn registry_with_row(dcc: &str) -> (tempfile::TempDir, Arc<FileRegistry>, ServiceKey) {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::new(dir.path().join("registry")).unwrap());
    let mut entry = ServiceEntry::new(dcc, "127.0.0.1", 18_812);
    entry
        .metadata
        .insert("dcc_mcp_role".into(), "per-dcc-sidecar".into());
    entry
        .metadata
        .insert("dispatch_status".into(), "ready".into());
    let key = entry.key();
    registry.register(entry).unwrap();
    (dir, registry, key)
}

fn row(registry: &FileRegistry, key: &ServiceKey) -> BTreeMap<String, String> {
    registry.get(key).unwrap().metadata.into_iter().collect()
}

#[test]
fn a_valid_sample_parses() {
    let parsed = parse_sample(&sample(
        4242,
        3,
        json!({
            "native_mcp_bridge": "serving",
            "native_mcp_bridge_url": BRIDGE_URL,
            "native_mcp_bridge_tool_level": "read_only",
            "native_mcp_bridge_token_mode": "per_open",
            "native_mcp_bridge_probed_at_unix": "1764990000",
            "native_mcp_assistant": "",
        }),
    ))
    .unwrap();
    assert_eq!(parsed.writer_pid, 4242);
    assert_eq!(parsed.seq, 3);
    assert_eq!(parsed.metadata.len(), 6);
    assert_eq!(parsed.metadata["native_mcp_assistant"], "");
}

/// The same fixture is produced by the Python writer
/// (`tests/test_sidecar_metadata_file.py`), pinning one wire format.
#[test]
fn the_shared_contract_fixture_is_accepted() {
    let parsed = parse_sample(include_bytes!(
        "../../tests/fixtures/native_metadata_sample.json"
    ))
    .unwrap();
    assert_eq!((parsed.writer_pid, parsed.seq), (4242, 7));
    assert_eq!(parsed.probed_at_unix, 1_764_990_000);
    assert_eq!(parsed.metadata["native_mcp_bridge_url"], BRIDGE_URL);
    assert_eq!(parsed.metadata.len(), 6);
}

#[test]
fn keys_outside_the_whitelist_are_rejected() {
    for key in [
        "dispatch_status",
        "mcp_url",
        "dcc_mcp_role",
        "native_mcp_",
        "native_mcp_Bridge",
        "native_mcp_bridge-url",
        "native_mcp_bridge url",
        "NATIVE_MCP_BRIDGE",
        "native_mcp_bridge_token",
        "native_mcp_api_secret",
        "native_mcp_authorization",
        "native_mcp_session_cookie",
    ] {
        let rejected = parse_sample(&sample(1, 1, json!({ key: "x" })));
        assert!(
            matches!(rejected, Err(SampleRejection::InvalidKey(_))),
            "{key}: {rejected:?}"
        );
    }
    let longest = format!("native_mcp_{}", "a".repeat(MAX_KEY_SUFFIX_LEN));
    assert!(parse_sample(&sample(1, 1, json!({ longest.clone(): "x" }))).is_ok());
    let too_long = format!("{longest}a");
    assert!(parse_sample(&sample(1, 1, json!({ too_long: "x" }))).is_err());
}

#[test]
fn the_token_mode_suffix_only_exempts_the_token_marker() {
    assert!(
        parse_sample(&sample(
            1,
            1,
            json!({"native_mcp_bridge_token_mode": "per_open"})
        ))
        .is_ok()
    );
    for key in [
        "native_mcp_password_token_mode",
        "native_mcp_secret_token_mode",
        "native_mcp_cookie_token_mode",
        "native_mcp_authorization_token_mode",
        "native_mcp_credential_token_mode",
        "native_mcp_token_token_mode",
        "native_mcp_token_mode_value",
    ] {
        let rejected = parse_sample(&sample(1, 1, json!({ key: "x" })));
        assert!(
            matches!(rejected, Err(SampleRejection::InvalidKey(_))),
            "{key}: {rejected:?}"
        );
    }
}

#[test]
fn non_regular_paths_are_rejected_without_being_opened() {
    let dir = tempfile::tempdir().unwrap();
    let mut feed = NativeMetadataFeed::new(dir.path().to_path_buf());
    assert!(matches!(feed.poll(), Err(SampleRejection::Unreadable(_))));
}

#[cfg(unix)]
#[test]
fn a_fifo_path_never_blocks_the_poll() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("native.json");
    let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `c_path` is a valid NUL-terminated path for the call's duration.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    let link = dir.path().join("link.json");
    std::os::unix::fs::symlink(&fifo, &link).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let direct = NativeMetadataFeed::new(fifo).poll();
        let linked = NativeMetadataFeed::new(link).poll();
        let _ = tx.send((direct, linked));
    });
    let (direct, linked) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("polling a FIFO must not block");
    assert!(
        matches!(direct, Err(SampleRejection::Unreadable(_))),
        "{direct:?}"
    );
    assert!(
        matches!(linked, Err(SampleRejection::Unreadable(_))),
        "{linked:?}"
    );
}

#[test]
fn more_than_sixteen_keys_are_rejected() {
    let many: serde_json::Map<String, Value> = (0..=MAX_KEYS_PER_SAMPLE)
        .map(|n| (format!("native_mcp_k{n}"), json!("v")))
        .collect();
    assert_eq!(
        parse_sample(&sample(1, 1, Value::Object(many))),
        Err(SampleRejection::TooManyKeys(MAX_KEYS_PER_SAMPLE + 1))
    );
}

#[test]
fn values_must_be_short_printable_ascii_without_credentials() {
    for value in [
        "x".repeat(MAX_VALUE_BYTES + 1),
        "line\nbreak".to_string(),
        "tab\there".to_string(),
        "caf\u{e9}".to_string(),
        "Bearer abc".to_string(),
        "bearer abc".to_string(),
    ] {
        let rejected = parse_sample(&sample(1, 1, json!({ "native_mcp_bridge": value })));
        assert!(
            matches!(rejected, Err(SampleRejection::InvalidValue { .. })),
            "{rejected:?}"
        );
    }
    assert!(
        parse_sample(&sample(
            1,
            1,
            json!({ "native_mcp_bridge": "x".repeat(MAX_VALUE_BYTES) })
        ))
        .is_ok()
    );
    assert!(parse_sample(&sample(1, 1, json!({ "native_mcp_bridge": 7 }))).is_err());
}

#[test]
fn url_values_must_be_the_exact_loopback_mcp_form() {
    for bad in [
        "http://127.0.0.1:27210/mcp?x=1",
        "http://127.0.0.1:27210/mcp#frag",
        "http://user@127.0.0.1:27210/mcp",
        "https://127.0.0.1:27210/mcp",
        "http://localhost:27210/mcp",
        "http://127.0.0.2:27210/mcp",
        "http://192.168.1.20:27210/mcp",
        "http://127.0.0.1/mcp",
        "http://127.0.0.1:0/mcp",
        "http://127.0.0.1:65536/mcp",
        "http://127.0.0.1:123456/mcp",
        "http://127.0.0.1:27210/mcp/",
        "http://127.0.0.1:27210/other",
        "http://127.0.0.1:+1/mcp",
    ] {
        let rejected = parse_sample(&sample(1, 1, json!({ "native_mcp_bridge_url": bad })));
        assert!(
            matches!(rejected, Err(SampleRejection::InvalidValue { .. })),
            "{bad}: {rejected:?}"
        );
    }
    for good in [
        BRIDGE_URL,
        "http://127.0.0.1:1/mcp",
        "http://127.0.0.1:65535/mcp",
        "",
    ] {
        assert!(
            parse_sample(&sample(1, 1, json!({ "native_mcp_bridge_url": good }))).is_ok(),
            "{good}"
        );
    }
}

#[test]
fn malformed_envelopes_are_rejected() {
    let base = json!({
        "schema": 1, "writer_pid": 1, "seq": 1, "probed_at_unix": 1, "metadata": {}
    });
    assert!(parse_sample(base.to_string().as_bytes()).is_ok());
    for (field, value) in [
        ("schema", json!(2)),
        ("schema", json!("1")),
        ("writer_pid", json!(0)),
        ("writer_pid", json!(-1)),
        ("writer_pid", json!(u64::from(u32::MAX) + 1)),
        ("seq", json!(-1)),
        ("seq", json!(1.5)),
        ("probed_at_unix", Value::Null),
        ("metadata", json!([])),
    ] {
        let mut body = base.clone();
        body[field] = value.clone();
        assert!(
            matches!(
                parse_sample(body.to_string().as_bytes()),
                Err(SampleRejection::Malformed(_))
            ),
            "{field}={value}"
        );
    }
    assert!(parse_sample(b"not json").is_err());
    assert!(parse_sample(b"[]").is_err());
}

#[test]
fn only_strictly_newer_samples_from_the_same_writer_apply() {
    let (dir, registry, key) = registry_with_row("maya");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());

    write(
        &path,
        &sample(100, 5, json!({"native_mcp_bridge": "serving"})),
    );
    feed.sync(&registry, &key);
    assert_eq!(row(&registry, &key)["native_mcp_bridge"], "serving");

    for stale_seq in [5, 4, 0] {
        write(
            &path,
            &sample(100, stale_seq, json!({"native_mcp_bridge": "stopped"})),
        );
        assert!(matches!(feed.poll(), Err(SampleRejection::Stale { .. })));
        feed.sync(&registry, &key);
        assert_eq!(row(&registry, &key)["native_mcp_bridge"], "serving");
    }

    write(
        &path,
        &sample(100, 6, json!({"native_mcp_bridge": "stopped"})),
    );
    feed.sync(&registry, &key);
    assert_eq!(row(&registry, &key)["native_mcp_bridge"], "stopped");

    // A restarted writer (new pid) starts its own sequence again.
    write(
        &path,
        &sample(200, 1, json!({"native_mcp_bridge": "serving"})),
    );
    feed.sync(&registry, &key);
    assert_eq!(row(&registry, &key)["native_mcp_bridge"], "serving");
}

#[test]
fn empty_values_delete_and_absent_keys_are_kept() {
    let (dir, registry, key) = registry_with_row("maya");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());
    write(
        &path,
        &sample(
            7,
            1,
            json!({"native_mcp_bridge": "serving", "native_mcp_bridge_url": BRIDGE_URL}),
        ),
    );
    feed.sync(&registry, &key);
    assert_eq!(row(&registry, &key)["native_mcp_bridge_url"], BRIDGE_URL);

    write(
        &path,
        &sample(
            7,
            2,
            json!({"native_mcp_bridge": "stopped", "native_mcp_bridge_url": ""}),
        ),
    );
    feed.sync(&registry, &key);
    let metadata = row(&registry, &key);
    assert_eq!(metadata["native_mcp_bridge"], "stopped");
    assert!(!metadata.contains_key("native_mcp_bridge_url"));

    write(
        &path,
        &sample(7, 3, json!({"native_mcp_assistant": "enabled"})),
    );
    feed.sync(&registry, &key);
    let metadata = row(&registry, &key);
    assert_eq!(metadata["native_mcp_bridge"], "stopped", "absent key kept");
    assert_eq!(metadata["native_mcp_assistant"], "enabled");
}

#[test]
fn invalid_or_missing_files_keep_the_last_accepted_values_and_core_keys() {
    let (dir, registry, key) = registry_with_row("maya");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());

    feed.sync(&registry, &key);
    assert_eq!(feed.poll(), Err(SampleRejection::Missing));

    write(
        &path,
        &sample(9, 1, json!({"native_mcp_bridge": "serving"})),
    );
    feed.sync(&registry, &key);
    let accepted = row(&registry, &key);

    let attempts: Vec<Vec<u8>> = vec![
        b"{ truncated".to_vec(),
        sample(9, 2, json!({"dispatch_status": "unavailable"})),
        sample(
            9,
            3,
            json!({"native_mcp_bridge_url": "http://127.0.0.1:27210/mcp?t=1"}),
        ),
        sample(9, 4, json!({"native_mcp_bridge": "Bearer leaked"})),
        vec![b' '; (MAX_FILE_BYTES + 1) as usize],
    ];
    for body in attempts {
        write(&path, &body);
        feed.sync(&registry, &key);
        assert_eq!(row(&registry, &key), accepted);
    }
    std::fs::remove_file(&path).unwrap();
    feed.sync(&registry, &key);
    let metadata = row(&registry, &key);
    assert_eq!(metadata, accepted);
    assert_eq!(metadata["dispatch_status"], "ready", "core key untouched");
    assert_eq!(metadata["dcc_mcp_role"], "per-dcc-sidecar");
}

#[test]
fn a_rejected_sample_does_not_advance_the_sequence() {
    let (dir, registry, key) = registry_with_row("houdini");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());
    write(
        &path,
        &sample(5, 1, json!({"native_mcp_bridge": "serving"})),
    );
    feed.sync(&registry, &key);

    write(
        &path,
        &sample(5, 2, json!({"native_mcp_bridge_token": "x"})),
    );
    feed.sync(&registry, &key);
    write(
        &path,
        &sample(5, 2, json!({"native_mcp_bridge": "stopped"})),
    );
    feed.sync(&registry, &key);
    assert_eq!(row(&registry, &key)["native_mcp_bridge"], "stopped");
}

#[test]
fn merged_state_is_capped() {
    let (dir, registry, key) = registry_with_row("blender");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());
    let batch = |start: usize| -> Value {
        Value::Object(
            (start..start + 10)
                .map(|n| (format!("native_mcp_k{n}"), json!("v")))
                .collect(),
        )
    };
    write(&path, &sample(1, 1, batch(0)));
    feed.sync(&registry, &key);
    write(&path, &sample(1, 2, batch(10)));
    assert_eq!(feed.poll(), Err(SampleRejection::TooManyKeys(20)));
    feed.sync(&registry, &key);
    let adapter_keys = row(&registry, &key)
        .keys()
        .filter(|name| name.starts_with(KEY_PREFIX))
        .count();
    assert_eq!(adapter_keys, 10);
}

#[test]
fn a_rewritten_row_is_healed_and_unchanged_files_cause_no_writes() {
    let (dir, registry, key) = registry_with_row("maya");
    let path = dir.path().join("native.json");
    let mut feed = NativeMetadataFeed::new(path.clone());
    write(
        &path,
        &sample(3, 1, json!({"native_mcp_bridge": "serving"})),
    );
    feed.sync(&registry, &key);
    assert!(
        !feed.reconcile(&registry, &key).unwrap(),
        "no-op when in sync"
    );

    registry
        .patch_entry(&key, |entry| {
            entry.metadata.remove("native_mcp_bridge");
            true
        })
        .unwrap();
    assert!(feed.reconcile(&registry, &key).unwrap());
    assert_eq!(row(&registry, &key)["native_mcp_bridge"], "serving");
}

#[tokio::test]
async fn the_metadata_feed_task_merges_adapter_metadata_into_the_row() {
    let (dir, registry, key) = registry_with_row("maya");
    let path = dir.path().join("native.json");
    write(
        &path,
        &sample(
            11,
            1,
            json!({"native_mcp_bridge": "serving", "native_mcp_bridge_url": BRIDGE_URL}),
        ),
    );
    let handle = super::super::lifecycle::spawn_sidecar_metadata_feed(
        registry.clone(),
        key.clone(),
        Duration::from_millis(20),
        NativeMetadataFeed::new(path.clone()),
    );
    let wait_for = |expected: &'static str| {
        let registry = registry.clone();
        let key = key.clone();
        async move {
            for _ in 0..200 {
                if registry
                    .get(&key)
                    .and_then(|entry| entry.metadata.get("native_mcp_bridge").cloned())
                    .as_deref()
                    == Some(expected)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("row never reported native_mcp_bridge={expected}");
        }
    };
    wait_for("serving").await;
    assert_eq!(row(&registry, &key)["native_mcp_bridge_url"], BRIDGE_URL);

    write(
        &path,
        &sample(11, 2, json!({"native_mcp_bridge": "stopped"})),
    );
    wait_for("stopped").await;

    write(
        &path,
        &sample(11, 1, json!({"native_mcp_bridge": "serving"})),
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        row(&registry, &key)["native_mcp_bridge"],
        "stopped",
        "old seq dropped"
    );
    handle.abort();
}
