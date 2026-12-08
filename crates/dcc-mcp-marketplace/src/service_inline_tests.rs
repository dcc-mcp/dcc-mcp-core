use crate::service::*;

#[test]
fn path_component_rejects_empty() {
    assert!(path_component("name", "").is_err());
}

#[test]
fn path_component_rejects_dot_dot() {
    assert!(path_component("name", "..").is_err());
}

#[test]
fn path_component_rejects_special_chars() {
    assert!(path_component("name", "bad/name").is_err());
}

#[test]
fn path_component_allows_valid_name() {
    let result = path_component("name", "my-package_v1.0").unwrap();
    assert_eq!(result, "my-package_v1.0");
}

#[test]
fn path_component_trims_whitespace() {
    let result = path_component("name", "  hello  ").unwrap();
    assert_eq!(result, "hello");
}

#[test]
fn installed_state_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = MarketplaceService::new(tmp.path().to_path_buf());
    let pkg = InstalledMarketplacePackage {
        name: "test-skill".into(),
        dcc: "maya".into(),
        target: CatalogTarget {
            kind: CatalogTargetKind::Dcc,
            id: "maya".into(),
        },
        components: Vec::new(),
        package_format: None,
        version: Some("1.0.0".into()),
        path: "/tmp/test".into(),
        source_name: "dcc-mcp/marketplace".into(),
        source_url: "https://example.com".into(),
        install_type: "git".into(),
        install_url: None,
        install_ref: None,
        resolved_commit: None,
        installed_at_ms: 1000,
    };
    svc.upsert_installed(pkg.clone()).unwrap();
    let list = svc.list_installed(None).unwrap();
    assert_eq!(list.count, 1);
    assert_eq!(list.packages[0].name, "test-skill");
}

#[test]
fn default_sources_disabled_false_when_unset() {
    let _guard = dcc_mcp_test_utils::EnvVarGuard::set(ENV_MARKETPLACE_NO_DEFAULT_SOURCES, None);
    assert!(!default_sources_disabled());
}

#[test]
fn default_sources_disabled_respects_truthy_values() {
    for v in ["1", "true", "TRUE", "yes", "YES"] {
        let _g = dcc_mcp_test_utils::EnvVarGuard::set(ENV_MARKETPLACE_NO_DEFAULT_SOURCES, Some(v));
        assert!(default_sources_disabled(), "expected true for '{v}'");
    }
    for v in ["0", "false", "no", "", "FALSE", "NO"] {
        let _g = dcc_mcp_test_utils::EnvVarGuard::set(ENV_MARKETPLACE_NO_DEFAULT_SOURCES, Some(v));
        assert!(!default_sources_disabled(), "expected false for '{v}'");
    }
}
