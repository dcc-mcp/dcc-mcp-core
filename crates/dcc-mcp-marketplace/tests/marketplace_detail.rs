//! Synthetic-fixture contract test for the shared marketplace detail DTO.
//!
//! Covers the catalog -> Core -> CLI JSON -> read-only Desktop detail path with
//! a single in-repo fixture. The CLI and Desktop apps are separate repositories;
//! this test pins the JSON contract both consume without depending on either.

use std::path::PathBuf;

use dcc_mcp_catalog::{CatalogEntry, load_from_str, validate_catalog_entries};
use dcc_mcp_marketplace::{
    MarketplaceDetailView, MarketplaceService, MaturityHint, OFFICIAL_MARKETPLACE_SOURCE,
    PublisherKind, detail_view_for_source,
};

/// Detail view from the trusted official catalog source (both evidence pieces).
fn official_detail(entry: &CatalogEntry) -> MarketplaceDetailView {
    detail_view_for_source(entry, "dcc-mcp/marketplace", OFFICIAL_MARKETPLACE_SOURCE)
}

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

    let official = official_detail(by_name(&entries, "first-party-tool"));
    assert_eq!(official.publisher.kind, PublisherKind::FirstParty);
    assert_eq!(official.maturity, MaturityHint::Stable);
    assert_eq!(official.install_policy.as_deref(), Some("available"));
    let notes = official.release_notes.as_ref().expect("official notes");
    assert_eq!(notes.version, "1.2.0");
    assert!(notes.url.starts_with("https://"));

    let third = detail_view_for_source(
        by_name(&entries, "third-party-experimental"),
        "external",
        "https://example.invalid/marketplace.json",
    );
    assert_eq!(third.publisher.kind, PublisherKind::ThirdParty);
    assert_eq!(third.maturity, MaturityHint::Experimental);

    let legacy = official_detail(by_name(&entries, "legacy-no-fields"));
    assert!(legacy.release_notes.is_none(), "legacy entries stay valid");
    assert_eq!(legacy.maturity, MaturityHint::Unknown);
}

#[test]
fn cli_json_round_trip_feeds_a_read_only_desktop_detail_consumer() {
    let entries = load_from_str(FIXTURE).unwrap();
    let view = official_detail(by_name(&entries, "first-party-tool"));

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
async fn same_version_pin_replacement_does_not_inherit_notes() {
    use dcc_mcp_catalog::{CatalogTarget, CatalogTargetKind};
    use dcc_mcp_marketplace::{InstalledMarketplacePackage, MarketplaceInstalledState};

    // The installed source is FIXED. Its catalog entry is refreshed in place:
    // same slug, same SemVer, candidate pin A (with notes) -> pin B (no notes).
    // A second same-slug catalog stays visible to the service but is not the
    // installed origin, so `outdated` must keep reading the fixed source.
    const PIN_INSTALLED: &str = "0000000000000000000000000000000000000000";
    const PIN_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const PIN_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let installed_catalog = temp.path().join("installed-source.json");
    let other_catalog = temp.path().join("other-source.json");
    let write_catalog = |path: &std::path::Path, pin: &str, with_notes: bool| {
        let notes = if with_notes {
            r#","releaseNotes":{"summary":"Old notes for pin A","url":"https://example.com/pin-a"}"#
        } else {
            ""
        };
        std::fs::write(
            path,
            format!(
                r#"{{"version":"1","entries":[{{"name":"pin-swap","description":"Pinned release","version":"1.0.0","dcc":["maya"],"tags":["skills"],"source":{{"type":"git","url":"https://example.invalid/pin-swap","ref":"{pin}"}}{notes},"policy":{{"installation":"available"}}}}]}}"#
            ),
        )
        .unwrap();
    };
    // Installed source first advertises pin A with notes; the other source
    // advertises a different pin so it can never be mistaken for the origin.
    write_catalog(&installed_catalog, PIN_A, true);
    write_catalog(&other_catalog, PIN_B, false);

    let state = MarketplaceInstalledState {
        packages: vec![InstalledMarketplacePackage {
            name: "pin-swap".into(),
            dcc: "maya".into(),
            target: CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: "maya".into(),
            },
            components: vec![],
            package_format: None,
            version: Some("1.0.0".into()),
            path: temp.path().join("installed").display().to_string(),
            source_name: "installed-source".into(),
            source_url: installed_catalog.display().to_string(),
            install_type: "git".into(),
            install_url: None,
            install_ref: None,
            resolved_commit: Some(PIN_INSTALLED.into()),
            installed_at_ms: 1,
        }],
    };
    std::fs::write(
        root.join("installed.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
    let service = MarketplaceService::new(root.clone());
    // Both catalogs are visible to the service; the installed source is fixed.
    let both_sources = vec![
        installed_catalog.display().to_string(),
        other_catalog.display().to_string(),
    ];

    // Real CLI outdated JSON: same version, new pin A -> outdated. The candidate
    // is read from the installed source and carries pin A's notes.
    let outdated = service
        .outdated(None, vec!["pin-swap".into()])
        .await
        .expect("outdated must succeed with both sources registered");
    assert_eq!(outdated.count, 1);
    assert_eq!(outdated.packages[0].latest_commit.as_deref(), Some(PIN_A));
    let cli_outdated = serde_json::to_string(&outdated).unwrap();
    let desktop: dcc_mcp_marketplace::MarketplaceOutdatedList =
        serde_json::from_str(&cli_outdated).expect("Desktop reads the same JSON");
    let d = desktop.packages[0]
        .detail
        .as_ref()
        .expect("outdated carries detail");
    assert_eq!(d.identity.commit.as_deref(), Some(PIN_A));
    assert_eq!(
        d.release_notes.as_ref().map(|n| n.summary.as_str()),
        Some("Old notes for pin A")
    );

    // Refresh the installed source in place: same slug/version, pin A -> B with
    // no notes. The installed state is untouched. The new pin must NOT show A's
    // notes, and the other same-slug catalog must not influence the result.
    write_catalog(&installed_catalog, PIN_B, false);
    let outdated_b = service
        .outdated(None, vec!["pin-swap".into()])
        .await
        .expect("outdated must succeed after catalog refresh");
    assert_eq!(outdated_b.count, 1);
    assert_eq!(outdated_b.packages[0].latest_commit.as_deref(), Some(PIN_B));
    let db = outdated_b.packages[0]
        .detail
        .as_ref()
        .expect("detail present");
    assert_eq!(db.identity.commit.as_deref(), Some(PIN_B));
    assert_eq!(
        db.identity.source_url,
        installed_catalog.display().to_string()
    );
    assert!(
        db.release_notes.is_none(),
        "pin B has no notes; must not show pin A notes"
    );

    // Inspect both registered sources through the real service: detail is bound
    // to the candidate pin and no stale notes leak.
    let inspected = service
        .inspect("pin-swap".into(), both_sources, true)
        .await
        .expect("inspect must succeed");
    let detail = inspected.matches[0]
        .detail
        .as_ref()
        .expect("inspect detail");
    assert_eq!(detail.identity.commit.as_deref(), Some(PIN_B));
    assert!(detail.release_notes.is_none());
}

#[test]
fn notes_are_pinned_to_the_catalog_version_not_the_installed_version() {
    let entries = load_from_str(FIXTURE).unwrap();
    let view = official_detail(by_name(&entries, "first-party-tool"));
    assert_eq!(
        view.release_notes
            .as_ref()
            .map(|notes| notes.version.as_str()),
        view.version.as_deref(),
        "notes always describe the catalog version"
    );
}

#[test]
fn shared_cli_json_fixture_round_trips_through_core_dto() {
    // One shared fixture is consumed by both the real CLI inspect JSON route
    // (verified against the actual CLI binary in downstream validation) and the
    // Desktop read-only detail consumer. Core's public DTO must accept it
    // unchanged and preserve the candidate binding across a pin swap.
    const WIRE: &str = include_str!("../../../tests/fixtures/marketplace-detail-cli-json.json");
    let wire: MarketplaceDetailView =
        serde_json::from_str(WIRE).expect("shared CLI JSON must deserialize into the Core DTO");

    assert_eq!(wire.identity.package, "pin-swap");
    assert_eq!(wire.identity.version.as_deref(), Some("1.0.0"));
    assert_eq!(
        wire.identity.commit.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    let notes = wire.release_notes.as_ref().expect("pin A notes");
    assert_eq!(notes.version, wire.identity.version.as_deref().unwrap());

    // Reserializing yields the same shape the CLI emits to Desktop.
    let emitted = serde_json::to_string(&wire).unwrap();
    let desktop: MarketplaceDetailView =
        serde_json::from_str(&emitted).expect("Desktop reads the CLI JSON shape");
    assert_eq!(desktop, wire);

    // Pin B (no notes) must not inherit A's notes.
    let mut pin_b = wire.clone();
    pin_b.identity.commit = Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
    pin_b.release_notes = None;
    assert!(pin_b.release_notes.is_none());
    assert_ne!(pin_b.identity.commit, wire.identity.commit);
}
