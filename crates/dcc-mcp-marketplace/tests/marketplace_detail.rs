//! Synthetic-fixture contract test for the shared marketplace detail DTO.
//!
//! Covers the catalog -> Core -> CLI JSON -> read-only Desktop detail path with
//! a single in-repo fixture. The CLI and Desktop apps are separate repositories;
//! this test pins the JSON contract both consume without depending on either.

use std::path::PathBuf;

use dcc_mcp_catalog::{CatalogEntry, load_from_str, validate_catalog_entries};
use dcc_mcp_marketplace::{
    MarketplaceDetailView, MarketplaceService, MaturityHint, PublisherKind, detail_view,
};

const FIXTURE: &str = include_str!("fixtures/marketplace-detail-v1.json");

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/marketplace-detail-v1.json")
}

fn by_name<'a>(entries: &'a [CatalogEntry], name: &str) -> &'a CatalogEntry {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("fixture is missing entry '{name}'"))
}

#[test]
fn synthetic_fixture_parses_and_validates_except_invalid_link() {
    let entries = load_from_str(FIXTURE).expect("fixture must parse");
    assert_eq!(entries.len(), 6);

    // Every entry with notes except the deliberately invalid one is valid.
    let mut valid = 0;
    for entry in &entries {
        if entry.name == "invalid-release-link" {
            assert!(validate_catalog_entries(std::slice::from_ref(entry)).is_err());
        } else {
            validate_catalog_entries(std::slice::from_ref(entry))
                .unwrap_or_else(|err| panic!("{} should be valid: {err}", entry.name));
            valid += 1;
        }
    }
    assert_eq!(valid, 5);
}

#[test]
fn detail_dto_distinguishes_provenance_maturity_and_policy() {
    let entries = load_from_str(FIXTURE).unwrap();

    let official = detail_view(by_name(&entries, "first-party-tool"));
    assert_eq!(official.publisher.kind, PublisherKind::FirstParty);
    assert_eq!(official.maturity, MaturityHint::Stable);
    assert_eq!(official.install_policy.as_deref(), Some("available"));
    let notes = official.release_notes.as_ref().expect("official notes");
    assert_eq!(notes.version, "1.2.0");
    assert!(notes.url.starts_with("https://"));

    let third = detail_view(by_name(&entries, "third-party-experimental"));
    assert_eq!(third.publisher.kind, PublisherKind::ThirdParty);
    assert_eq!(third.maturity, MaturityHint::Experimental);

    let legacy = detail_view(by_name(&entries, "legacy-no-fields"));
    assert!(legacy.release_notes.is_none(), "legacy entries stay valid");
    assert_eq!(legacy.maturity, MaturityHint::Unknown);
}

#[test]
fn cli_json_round_trip_feeds_a_read_only_desktop_detail_consumer() {
    let entries = load_from_str(FIXTURE).unwrap();
    let view = detail_view(by_name(&entries, "first-party-tool"));

    // The CLI serializes this DTO into its JSON output.
    let cli_json = serde_json::to_string_pretty(&view).expect("detail view must serialize");
    // A Desktop detail panel consumes the same shape without any side effects.
    let desktop: MarketplaceDetailView =
        serde_json::from_str(&cli_json).expect("Desktop must read the CLI JSON shape");

    assert_eq!(desktop, view);
    assert_eq!(desktop.publisher.kind.as_str(), "first_party");
    assert_eq!(
        desktop.release_notes.map(|notes| notes.version),
        Some("1.2.0".into())
    );
}

#[tokio::test]
async fn service_inspect_shadows_and_legacy_entries() {
    let service = MarketplaceService::new(std::env::temp_dir().join("marketplace-detail-fixture"));
    let source = fixture_path().display().to_string();

    // With validation enabled the fixture's deliberately invalid link would
    // fail the whole catalog (fail closed); the skip-validation path filters
    // invalid entries and is the documented behavior for mixed catalogs.
    let result = service
        .inspect("first-party-tool".into(), vec![source.clone()], true)
        .await
        .expect("inspect must succeed");
    assert_eq!(
        result.count, 1,
        "a third-party namesake must not shadow the official entry"
    );
    assert_eq!(
        result.matches[0].entry.version.as_deref(),
        Some("1.2.0"),
        "the official version, not the impostor's 9.9.9"
    );
    // The real CLI serializes this result directly: detail must be present with
    // source/package/version/commit identity bound to the candidate.
    let detail = result.matches[0]
        .detail
        .as_ref()
        .expect("real inspect JSON must carry shared detail");
    assert_eq!(detail.identity.package, "first-party-tool");
    assert_eq!(detail.identity.version.as_deref(), Some("1.2.0"));
    assert_eq!(
        detail.identity.commit.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert!(!detail.identity.source_url.is_empty());

    let legacy = service
        .inspect("legacy-no-fields".into(), vec![source.clone()], true)
        .await
        .expect("legacy entry must remain inspectable");
    assert_eq!(legacy.count, 1);
    assert!(legacy.matches[0].entry.release_notes.is_none());

    let search = service
        .search(None, None, vec![source], None, true)
        .await
        .expect("search must succeed");
    // 6 fixture entries minus the rejected invalid-link and shadowing namesake.
    assert_eq!(search.count, 4);
}

#[tokio::test]
async fn same_version_with_a_different_pin_is_reported_outdated() {
    use dcc_mcp_catalog::{CatalogTarget, CatalogTargetKind};
    use dcc_mcp_marketplace::{InstalledMarketplacePackage, MarketplaceInstalledState};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    // A clean single-entry catalog: the shared fixture deliberately contains an
    // invalid-link entry, which the validated outdated path must reject.
    let clean_catalog = temp.path().join("clean-marketplace.json");
    std::fs::write(
        &clean_catalog,
        serde_json::to_string_pretty(&serde_json::json!({
            "version": "1",
            "entries": [{
                "name": "same-version-new-pin",
                "description": "Pinned release",
                "version": "1.0.0",
                "dcc": ["maya"],
                "tags": ["skills"],
                "source": {
                    "type": "git",
                    "url": "https://github.com/dcc-mcp/same-version-new-pin",
                    "ref": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                },
                "releaseNotes": {
                    "summary": "Security fix at a new pinned commit",
                    "url": "https://github.com/dcc-mcp/same-version-new-pin/releases/tag/v1.0.0"
                },
                "policy": { "installation": "available" }
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let state = MarketplaceInstalledState {
        packages: vec![InstalledMarketplacePackage {
            name: "same-version-new-pin".into(),
            dcc: "maya".into(),
            target: CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: "maya".into(),
            },
            components: vec![],
            package_format: None,
            version: Some("1.0.0".into()),
            path: temp.path().join("installed").display().to_string(),
            // The outdated path reloads the catalog by source URL.
            source_name: "fixture".into(),
            source_url: clean_catalog.display().to_string(),
            install_type: "git".into(),
            install_url: None,
            install_ref: None,
            resolved_commit: Some("0000000000000000000000000000000000000000".into()),
            installed_at_ms: 1,
        }],
    };
    std::fs::write(
        root.join("installed.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
    // The outdated path reloads entries from each installed package's own
    // source_url, so no default source or network fetch is involved.
    let service = MarketplaceService::new(root);

    let outdated = service
        .outdated(None, vec!["same-version-new-pin".into()])
        .await
        .expect("outdated must succeed with a local catalog");
    assert_eq!(outdated.count, 1);
    assert_eq!(
        outdated.packages[0].installed_version.as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        outdated.packages[0].latest_version.as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        outdated.packages[0].latest_commit.as_deref(),
        Some("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"),
        "a new immutable pin must surface even when the version string is unchanged"
    );
}

#[test]
fn notes_are_pinned_to_the_catalog_version_not_the_installed_version() {
    let entries = load_from_str(FIXTURE).unwrap();
    let view = detail_view(by_name(&entries, "first-party-tool"));
    assert_eq!(
        view.release_notes
            .as_ref()
            .map(|notes| notes.version.as_str()),
        view.version.as_deref(),
        "notes always describe the catalog version"
    );
}
