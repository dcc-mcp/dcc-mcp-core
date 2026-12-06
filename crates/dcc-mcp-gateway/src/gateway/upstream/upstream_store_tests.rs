//! Store, import, and redaction unit tests.

use std::collections::BTreeMap;

use super::config::{
    REDACTED, UpstreamConfigFile, UpstreamEntry, read_config, redact_secrets, write_config,
};
use super::import::{UpstreamImportError, import_mcp_client_config};

fn entry(name: &str) -> UpstreamEntry {
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_string(),
        "Bearer super-secret-token".to_string(),
    );
    UpstreamEntry {
        name: name.to_string(),
        url: "http://127.0.0.1:27210/mcp".to_string(),
        dcc_type: "maya".to_string(),
        headers,
        native: true,
        protocol_version: None,
        tool_ttl_secs: None,
        enabled: true,
    }
}

#[test]
fn imported_maya_client_config_maps_to_native_upstream() {
    let raw = r#"{
        "mcpServers": {
            "maya": {
                "type": "http",
                "url": "http://127.0.0.1:27210/mcp",
                "headers": {"Authorization": "Bearer abc123"}
            }
        }
    }"#;
    let imported = import_mcp_client_config(raw, Some("maya-2027"), Some("maya")).unwrap();
    assert_eq!(imported.len(), 1);
    let entry = &imported[0].entry;
    assert_eq!(entry.name, "maya-2027");
    assert_eq!(entry.dcc_type, "maya");
    assert!(entry.native);
    assert!(imported[0].has_credentials);
    assert_eq!(entry.headers["Authorization"], "Bearer abc123");
}

#[test]
fn import_accepts_alternate_config_shapes() {
    for raw in [
        r#"{"servers": {"blender": {"url": "http://127.0.0.1:9000/mcp"}}}"#,
        r#"{"mcp": {"servers": {"blender": {"endpoint": "http://127.0.0.1:9000/mcp"}}}}"#,
        r#"{"mcpServers": {"blender": {"server": {"url": "http://127.0.0.1:9000/mcp"}}}}"#,
        r#"{"name": "blender", "url": "http://127.0.0.1:9000/mcp"}"#,
    ] {
        let imported = import_mcp_client_config(raw, None, Some("blender"))
            .unwrap_or_else(|err| panic!("{raw} failed: {err}"));
        assert_eq!(imported[0].entry.url, "http://127.0.0.1:9000/mcp");
        assert_eq!(imported[0].entry.dcc_type, "blender");
    }
}

#[test]
fn import_rejects_missing_url_and_bad_names() {
    let err = import_mcp_client_config(r#"{"mcpServers": {"maya": {"headers": {}}}}"#, None, None)
        .unwrap_err();
    assert!(matches!(err, UpstreamImportError::MissingUrl(_)));

    let err = import_mcp_client_config(
        r#"{"mcpServers": {"bad name": {"url": "http://127.0.0.1:1/mcp"}}}"#,
        None,
        None,
    )
    .unwrap_err();
    assert!(matches!(err, UpstreamImportError::InvalidEntry { .. }));

    assert_eq!(
        import_mcp_client_config("not json", None, None).unwrap_err(),
        UpstreamImportError::InvalidJson("expected ident at line 1 column 2".to_string())
    );
}

#[test]
fn redacted_entry_never_leaks_header_values() {
    let redacted = entry("maya").redacted().to_string();
    assert!(redacted.contains(REDACTED));
    assert!(!redacted.contains("super-secret-token"));
}

#[test]
fn redact_secrets_masks_bearer_values_in_error_text() {
    let text = r#"upstream said: Authorization: Bearer abc.def-123 ... WWW-Authenticate: Bearer realm="Maya MCP""#;
    let redacted = redact_secrets(text);
    assert!(!redacted.contains("abc.def-123"));
    assert!(redacted.contains(REDACTED));
    // Realm hints are still useful, and `realm="Maya MCP"` is left readable.
    assert!(redacted.contains("Maya MCP"));
}

#[test]
fn validation_rejects_embedded_credentials_and_unknown_buckets() {
    let mut bad = entry("maya");
    bad.url = "http://user:pass@127.0.0.1:27210/mcp".to_string();
    assert!(bad.validate().is_err());

    let mut bad = entry("maya");
    bad.dcc_type = "Maya 2027".to_string();
    assert!(bad.validate().is_err());

    let mut ok = entry("maya-2027");
    ok.dcc_type = "maya".to_string();
    assert!(ok.validate().is_ok());
}

#[test]
fn config_round_trips_and_upsert_preserves_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway").join("upstreams.json");
    let mut config = UpstreamConfigFile::default();
    config.upsert(entry("first"));
    config.upsert(entry("second"));
    write_config(&path, &config).unwrap();

    let mut reloaded = read_config(&path).unwrap();
    assert_eq!(reloaded.upstreams.len(), 2);
    assert_eq!(reloaded.upstreams[0].name, "first");

    let mut updated = entry("first");
    updated.dcc_type = "blender".to_string();
    reloaded.upsert(updated);
    assert_eq!(reloaded.upstreams[0].name, "first");
    assert_eq!(reloaded.upstreams[0].dcc_type, "blender");

    assert!(reloaded.remove("second"));
    assert!(!reloaded.remove("missing"));
    assert_eq!(reloaded.upstreams.len(), 1);
}

#[test]
fn missing_config_file_reads_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    let config = read_config(&dir.path().join("absent.json")).unwrap();
    assert!(config.upstreams.is_empty());
}

#[cfg(unix)]
#[test]
fn written_config_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway").join("upstreams.json");
    let mut config = UpstreamConfigFile::default();
    config.upsert(entry("maya"));
    write_config(&path, &config).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
