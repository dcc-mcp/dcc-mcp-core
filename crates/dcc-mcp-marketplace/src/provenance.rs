//! Publisher provenance and version-scoped release notes for marketplace views.
//!
//! This module owns the shared metadata DTO consumed by CLI JSON and by
//! read-only Desktop detail panels. It deliberately separates four questions
//! that catalog records often conflate:
//!
//! - **Catalog inclusion** — is the entry in a catalog we fetched? Every
//!   [`MarketplaceHit`] is included; inclusion alone proves nothing about the
//!   publisher.
//! - **Publisher provenance** — who is responsible for the release? Derived
//!   only from a trusted project rule, never from an entry's `maintainer`
//!   string, a tag such as `official`, or an external catalog's attestation.
//! - **Experimental status** — advertised by the publisher, surfaced as a hint
//!   and never used to widen install policy.
//! - **Install policy** — the existing `policy.installation` gate, unchanged.
//!
//! A catalog attestation authenticates the *bytes of a catalog document*. It
//! is not a publisher signature over an entry or its artifact. The first-party
//! rule below therefore checks the entry's immutable install source against a
//! fixed allowlist of project-owned repositories, not the attestation itself.

use dcc_mcp_catalog::{CatalogEntry, CatalogReleaseNotes};
use serde::{Deserialize, Serialize};

/// Who owns an entry, according to the trusted first-party rule.
///
/// `Unknown` is the default: absence of a matching rule is never evidence of
/// first-party ownership.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherKind {
    FirstParty,
    ThirdParty,
    Unknown,
}

impl PublisherKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstParty => "first_party",
            Self::ThirdParty => "third_party",
            Self::Unknown => "unknown",
        }
    }
}

/// Readiness hint advertised by the publisher. Independent from install policy.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaturityHint {
    Stable,
    Experimental,
    #[default]
    Unknown,
}

impl MaturityHint {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Experimental => "experimental",
            Self::Unknown => "unknown",
        }
    }
}

/// The reason an entry was classified into its provenance bucket.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceBasis {
    /// Immutable install source matched a trusted project-owned repository.
    TrustedRepositoryRule,
    /// Install source is external to the trusted repository set.
    ExternalRepository,
    /// No install source was declared, so ownership cannot be determined.
    NoInstallSource,
}

impl ProvenanceBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TrustedRepositoryRule => "trusted_repository_rule",
            Self::ExternalRepository => "external_repository",
            Self::NoInstallSource => "no_install_source",
        }
    }
}

/// Publisher provenance attached to a catalog entry in a shared view.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublisherProvenance {
    pub kind: PublisherKind,
    pub basis: ProvenanceBasis,
    /// The publisher name advertised by the entry. Never used as evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_maintainer: Option<String>,
    /// The immutable install source this classification was derived from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
}

/// Version-scoped release notes ready for display.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseNotesView {
    /// The exact `version` these notes describe, copied from the entry.
    ///
    /// A consumer must not display these notes for a different installed
    /// version: catalog metadata always describes the catalog's version.
    pub version: String,
    pub summary: String,
    pub url: String,
}

/// Identity of the candidate a detail view describes.
///
/// A detail view is bound to exactly one source, package, version, and commit so
/// a consumer can never attach release notes to a different artifact. All four
/// values come from the catalog entry / source that produced the view.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CandidateIdentity {
    /// Catalog source name (which marketplace the entry came from).
    pub source_name: String,
    /// Catalog source URL.
    pub source_url: String,
    /// Package name.
    pub package: String,
    /// Catalog version, when declared.
    pub version: Option<String>,
    /// Immutable install pin (full git object id or artifact digest), when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// Minimal shared detail DTO for CLI JSON and Desktop read-only consumption.
///
/// The CLI serializes this DTO directly; a non-MCP client can consume the same
/// shape. It intentionally contains no local paths, credentials, or install
/// side effects. `identity` binds the notes to one source/package/version/commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplaceDetailView {
    pub name: String,
    pub version: Option<String>,
    /// Source/package/version/commit the metadata belongs to.
    pub identity: CandidateIdentity,
    /// Provenance classification derived from a trusted rule, not from the catalog.
    pub publisher: PublisherProvenance,
    /// Publisher-advertised maturity hint; never widens install policy.
    pub maturity: MaturityHint,
    /// Display policy string from the catalog (`available`, `not_available`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_policy: Option<String>,
    /// Notes scoped to `version`; absent for entries or versions without notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<ReleaseNotesView>,
}

/// Repository owners trusted for the first-party rule.
///
/// This is a project rule, deliberately narrow and code-owned: an external
/// catalog cannot promote a publisher by adding a `maintainer`, a tag, or a
/// signature. It is only consulted *after* an independent project-owned source
/// has been established; it is never sufficient on its own.
const FIRST_PARTY_OWNER: &str = "dcc-mcp";

/// Classify an entry's publisher given the catalog source it came from.
///
/// First-party status requires two independent pieces of evidence:
/// 1. the entry was fetched from the **official attested catalog source**, and
/// 2. its immutable git install source matches a project-owned repository.
///
/// A Git URL owner declared by an external catalog is *not* evidence: any
/// third party can write `github.com/dcc-mcp/...` into its own catalog. Without
/// the trusted source, the result is conservatively `third_party` (or `unknown`
/// when the entry declares no install source). `maintainer`, tags, and catalog
/// attestations are display data only and never influence this classification.
pub fn classify_publisher(entry: &CatalogEntry, catalog_source_url: &str) -> PublisherProvenance {
    let install = entry.install.as_ref();
    let install_url = install.and_then(|install| install.url.clone());
    let project_owned_install = install.as_ref().is_some_and(|install| {
        is_project_owned_git_source(install.install_type.as_str(), install.url.as_deref())
    });
    let trusted_source = is_trusted_catalog_source(catalog_source_url);
    // First-party also requires the validated immutable pin: a first_party
    // label without a candidate commit cannot bind notes to a specific release.
    let has_immutable_pin = install
        .as_ref()
        .is_some_and(|install| is_full_git_pin(install.ref_.as_deref().unwrap_or_default()));
    let basis = match (trusted_source, install) {
        (_, None) => ProvenanceBasis::NoInstallSource,
        (true, Some(_)) if project_owned_install && has_immutable_pin => {
            ProvenanceBasis::TrustedRepositoryRule
        }
        (true, Some(_)) | (false, Some(_)) => ProvenanceBasis::ExternalRepository,
    };
    let kind = match basis {
        ProvenanceBasis::TrustedRepositoryRule => PublisherKind::FirstParty,
        ProvenanceBasis::ExternalRepository => PublisherKind::ThirdParty,
        ProvenanceBasis::NoInstallSource => PublisherKind::Unknown,
    };
    PublisherProvenance {
        kind,
        basis,
        declared_maintainer: entry.maintainer.clone(),
        source_url: install_url,
    }
}

/// True only for immutable git installs into a project-owned GitHub repository.
///
/// This is a *necessary* condition for first-party, never sufficient on its own:
/// it must be paired with a trusted catalog source (see [`classify_publisher`]).
/// Pinned zip/pip artifacts are excluded because a package index or release
/// asset URL is not a stable ownership signal.
fn is_project_owned_git_source(install_type: &str, url: Option<&str>) -> bool {
    if install_type != "git" {
        return false;
    }
    let Some(url) = url else {
        return false;
    };
    let Some(rest) = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git+https://github.com/"))
    else {
        return false;
    };
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let owner = rest.split('/').next().unwrap_or_default();
    owner.eq_ignore_ascii_case(FIRST_PARTY_OWNER) && rest.split('/').count() >= 2
}

/// Read the publisher-advertised maturity from catalog tags.
///
/// `experimental` is an explicit opt-in hint; it is never inferred from a
/// missing tag or a missing policy.
pub fn maturity_hint(entry: &CatalogEntry) -> MaturityHint {
    if entry
        .tags
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case("experimental"))
    {
        MaturityHint::Experimental
    } else if entry
        .tags
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case("stable"))
    {
        MaturityHint::Stable
    } else {
        MaturityHint::Unknown
    }
}

/// Build release notes for display, scoped to the catalog entry's own version.
///
/// An entry without notes, or notes without a version, produces `None`: notes
/// can never be presented as describing a version they were not declared for.
/// All notes reaching this function have already passed the single boundary
/// validation in `dcc_mcp_catalog::validate_entry`. This renderer deliberately
/// does not re-validate: validation lives at exactly one boundary.
pub fn release_notes_view(entry: &CatalogEntry) -> Option<ReleaseNotesView> {
    let version = entry.version.as_deref()?;
    if version.trim().is_empty() {
        return None;
    }
    let CatalogReleaseNotes { summary, url } = entry.release_notes.as_ref()?;
    Some(ReleaseNotesView {
        version: version.to_owned(),
        summary: summary.clone(),
        url: url.clone(),
    })
}

/// True for a full 40-character hex git object id.
pub fn is_full_git_pin(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// True for a SHA-256 digest, with or without the `sha256:` prefix.
pub fn is_sha256_pin(value: &str) -> bool {
    let hex = value.strip_prefix("sha256:").unwrap_or(value);
    hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Build the shared detail view for a validated catalog entry from a known source.
///
/// The source name/URL are supplied by the caller because a `CatalogEntry`
/// itself carries no source identity. Passing them explicitly makes the
/// candidate binding impossible to forge from entry data alone.
pub fn detail_view_for_source(
    entry: &CatalogEntry,
    source_name: &str,
    source_url: &str,
) -> MarketplaceDetailView {
    // Bind the candidate to the *actual* immutable pin for its install type:
    // git -> full commit ref; zip/pip -> SHA-256 digest. Never fall back to a
    // mutable value (pip_package) or mix the two kinds of pin.
    let commit = entry
        .install
        .as_ref()
        .and_then(|install| match install.install_type.as_str() {
            "git" => install.ref_.clone().filter(|value| is_full_git_pin(value)),
            "zip" | "pip" => install.sha256.clone().filter(|value| is_sha256_pin(value)),
            _ => None,
        });
    MarketplaceDetailView {
        name: entry.name.clone(),
        version: entry.version.clone(),
        identity: CandidateIdentity {
            source_name: source_name.to_owned(),
            source_url: source_url.to_owned(),
            package: entry.name.clone(),
            version: entry.version.clone(),
            commit: commit.clone(),
        },
        publisher: classify_publisher(entry, source_url),
        maturity: maturity_hint(entry),
        install_policy: entry
            .policy
            .as_ref()
            .map(|policy| policy.installation.clone()),
        release_notes: commit.as_ref().map(|_| release_notes_view(entry)).flatten(),
    }
}

/// Build a detail view without source identity (for entry-only consumers).
pub fn detail_view(entry: &CatalogEntry) -> MarketplaceDetailView {
    detail_view_for_source(entry, "", "")
}

/// Build a detail view from a possibly-unvalidated entry, gating optional notes
/// through the single catalog boundary check.
///
/// Used by paths such as `outdated` that must not fail the whole catalog on a
/// malformed notes field: an invalid notes block is simply omitted from the
/// read-only view, leaving update/outdated selection untouched.
pub fn detail_view_unchecked_notes(
    entry: &CatalogEntry,
    source_name: &str,
    source_url: &str,
) -> MarketplaceDetailView {
    let mut view = detail_view_for_source(entry, source_name, source_url);
    if let Some(notes) = entry.release_notes.as_ref()
        && dcc_mcp_catalog::validate_release_notes_length(&notes.summary, &notes.url).is_err()
    {
        view.release_notes = None;
    }
    view
}

/// Whether a catalog *source* is trusted for name-collision resolution.
///
/// This is about catalog trust, not publisher identity: only the canonical
/// official marketplace URL qualifies. A third-party catalog cannot promote
/// itself by ordering, maintainer claims, tags, or attestations.
pub fn is_trusted_catalog_source(source_url: &str) -> bool {
    source_url == crate::types::OFFICIAL_MARKETPLACE_SOURCE
}

/// Resolve same-name collisions across catalog sources, independent of source order.
///
/// Given all hits that share a package name, exactly one is kept:
/// 1. a hit from the trusted official catalog source wins, regardless of where
///    that source appeared in the query;
/// 2. if several trusted hits exist, the first is kept (catalog-internal order);
/// 3. if none are trusted, the first hit is kept (existing behavior).
///
/// Publisher provenance is deliberately *not* used here: a first-party package
/// can be legitimately listed by a third-party catalog, and a third-party
/// package can appear in the official catalog. Catalog trust and publisher
/// identity are separate questions.
pub fn dedupe_by_trusted_source(
    hits: Vec<crate::types::MarketplaceHit>,
) -> Vec<crate::types::MarketplaceHit> {
    let mut best: std::collections::HashMap<String, (bool, usize, crate::types::MarketplaceHit)> =
        std::collections::HashMap::new();
    for (index, hit) in hits.into_iter().enumerate() {
        let name = hit.entry.name.clone();
        let trusted = is_trusted_catalog_source(&hit.source.url);
        let replace = match best.get(&name) {
            None => true,
            Some((best_trusted, best_index, _)) => {
                trusted && (!*best_trusted || index < *best_index)
            }
        };
        if replace {
            best.insert(name, (trusted, index, hit));
        }
    }
    let mut ordered: Vec<(usize, crate::types::MarketplaceHit)> = best
        .into_values()
        .map(|(_, index, hit)| (index, hit))
        .collect();
    ordered.sort_by_key(|(index, _)| *index);
    ordered.into_iter().map(|(_, hit)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_catalog::{
        CatalogEntry, CatalogInstall, CatalogPolicy, CatalogReleaseNotes,
        validate_release_notes_length,
    };

    fn entry(
        install_type: Option<&str>,
        url: Option<&str>,
        maintainer: Option<&str>,
    ) -> CatalogEntry {
        CatalogEntry {
            name: "demo".into(),
            description: "desc".into(),
            dcc: vec!["maya".into()],
            targets: vec![],
            url: None,
            issues_url: None,
            tags: vec![],
            version: Some("0.1.0".into()),
            min_core_version: None,
            core_requirement: None,
            install: install_type.map(|kind| CatalogInstall {
                install_type: kind.into(),
                url: url.map(str::to_owned),
                ref_: None,
                sha256: None,
                skill_roots: None,
                pip_package: None,
                pip_extras: None,
                python_path: None,
                entry_point: None,
                probe_tool: None,
                instructions_url: None,
                sop_version: None,
                sop_schema_digest: None,
                adobe: None,
            }),
            package: None,
            maintainer: maintainer.map(str::to_owned),
            category: None,
            release_notes: None,
            policy: None,
            requires: None,
            icon: None,
            showcase: None,
        }
    }

    #[test]
    fn first_party_requires_independent_trusted_source_and_owned_repo() {
        let official_url = crate::OFFICIAL_MARKETPLACE_SOURCE;
        let external_url = "https://example.invalid/marketplace.json";

        // Both pieces of evidence present -> first_party (with immutable pin).
        let mut official = entry(
            Some("git"),
            Some("https://github.com/dcc-mcp/dcc-mcp-maya-mgear"),
            Some("someone-else"),
        );
        official.install.as_mut().unwrap().ref_ =
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
        assert_eq!(
            classify_publisher(&official, official_url).kind,
            PublisherKind::FirstParty
        );

        // No immutable pin -> not first_party even with trusted source + owner.
        let unpinned = entry(
            Some("git"),
            Some("https://github.com/dcc-mcp/dcc-mcp-maya-mgear"),
            None,
        );
        assert_eq!(
            classify_publisher(&unpinned, official_url).kind,
            PublisherKind::ThirdParty
        );

        // Same declared dcc-mcp Git URL from an EXTERNAL catalog is NOT evidence:
        // any third party can write that URL into its own catalog.
        assert_eq!(
            classify_publisher(&official, external_url).kind,
            PublisherKind::ThirdParty
        );

        // A maintainer claim or tag on a third-party repo cannot promote it,
        // even from the trusted catalog source.
        let mut third = entry(
            Some("git"),
            Some("https://github.com/outside/project"),
            Some("dcc-mcp"),
        );
        third.tags.push("official".into());
        assert_eq!(
            classify_publisher(&third, official_url).kind,
            PublisherKind::ThirdParty
        );

        let pip = entry(
            Some("pip"),
            Some("https://github.com/dcc-mcp/project/releases/x.whl"),
            None,
        );
        assert_eq!(
            classify_publisher(&pip, official_url).kind,
            PublisherKind::ThirdParty
        );

        let unknown = entry(None, None, None);
        assert_eq!(
            classify_publisher(&unknown, official_url).kind,
            PublisherKind::Unknown
        );
    }

    #[test]
    fn maturity_is_an_explicit_hint_only() {
        let mut entry = entry(None, None, None);
        assert_eq!(maturity_hint(&entry), MaturityHint::Unknown);
        entry.tags.push("experimental".into());
        assert_eq!(maturity_hint(&entry), MaturityHint::Experimental);
    }

    #[test]
    fn release_notes_are_scoped_to_the_declared_version() {
        let mut entry = entry(None, None, None);
        assert!(release_notes_view(&entry).is_none());

        entry.release_notes = Some(CatalogReleaseNotes {
            summary: "Fixed rig import".into(),
            url: "https://github.com/dcc-mcp/demo/releases/tag/v0.1.0".into(),
        });
        let view = release_notes_view(&entry).expect("valid notes should produce a view");
        assert_eq!(view.version, "0.1.0");

        // No version means no version to attach the notes to.
        entry.version = None;
        assert!(release_notes_view(&entry).is_none());
    }

    #[test]
    fn notes_are_validated_only_at_the_catalog_boundary() {
        // The renderer deliberately does not re-validate; the single boundary
        // check is what rejects malformed notes before a view is ever built.
        assert!(validate_release_notes_length("ok", "javascript:alert(1)").is_err());
        assert!(validate_release_notes_length("ok", "https://example.com/r").is_ok());
    }

    #[test]
    fn collision_resolution_prefers_trusted_catalog_source_in_any_order() {
        use crate::types::{MarketplaceHit, MarketplaceSource, MarketplaceSourceOrigin};

        let mut official_entry = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        official_entry.version = Some("1.0.0".into());
        let mut impostor_entry = entry(Some("git"), Some("https://github.com/stranger/demo"), None);
        impostor_entry.version = Some("9.9.9".into());
        let official_source = MarketplaceSource {
            name: "official".into(),
            url: crate::OFFICIAL_MARKETPLACE_SOURCE.into(),
            origin: MarketplaceSourceOrigin::Builtin,
        };
        let external_source = MarketplaceSource {
            name: "external".into(),
            url: "https://example.invalid/marketplace.json".into(),
            origin: MarketplaceSourceOrigin::Config,
        };
        let make_hit = |entry: &CatalogEntry, source: &MarketplaceSource| MarketplaceHit {
            detail: None,
            source: source.clone(),
            entry: entry.clone(),
        };

        // Official source listed first.
        let ordered = vec![
            make_hit(&official_entry, &official_source),
            make_hit(&impostor_entry, &external_source),
        ];
        // External source listed first — must still resolve to the official.
        let reversed = vec![
            make_hit(&impostor_entry, &external_source),
            make_hit(&official_entry, &official_source),
        ];
        for hits in [ordered, reversed] {
            let resolved = dedupe_by_trusted_source(hits);
            assert_eq!(resolved.len(), 1);
            assert_eq!(resolved[0].entry.version.as_deref(), Some("1.0.0"));
            assert_eq!(resolved[0].source.url, crate::OFFICIAL_MARKETPLACE_SOURCE);
        }
        // No trusted source: first hit wins (existing behavior).
        let only_external = vec![make_hit(&impostor_entry, &external_source)];
        assert_eq!(dedupe_by_trusted_source(only_external).len(), 1);
    }

    #[test]
    fn detail_notes_require_an_immutable_pin() {
        let mut entry = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        entry.version = Some("1.0.0".into());
        entry.install.as_mut().unwrap().ref_ = Some("main".into());
        entry.release_notes = Some(dcc_mcp_catalog::CatalogReleaseNotes {
            summary: "Notes".into(),
            url: "https://example.com/notes".into(),
        });
        let view = detail_view_for_source(&entry, "official", crate::OFFICIAL_MARKETPLACE_SOURCE);
        assert!(view.identity.commit.is_none());
        assert!(view.release_notes.is_none());
    }

    #[test]
    fn case_different_package_names_stay_separate() {
        use crate::types::{MarketplaceHit, MarketplaceSource, MarketplaceSourceOrigin};
        let mut upper = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        upper.name = "Demo".into();
        let mut lower = upper.clone();
        lower.name = "demo".into();
        let source = MarketplaceSource {
            name: "external".into(),
            url: "https://example.invalid/marketplace.json".into(),
            origin: MarketplaceSourceOrigin::Config,
        };
        let hits = vec![
            MarketplaceHit {
                detail: None,
                source: source.clone(),
                entry: upper,
            },
            MarketplaceHit {
                detail: None,
                source,
                entry: lower,
            },
        ];
        assert_eq!(dedupe_by_trusted_source(hits).len(), 2);
    }

    #[test]
    fn detail_view_keeps_policy_separate_from_provenance() {
        let mut entry = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        entry.install.as_mut().unwrap().ref_ =
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
        entry.tags.push("experimental".into());
        entry.policy = Some(CatalogPolicy {
            installation: "not_available".into(),
            reason: None,
        });
        let view = detail_view_for_source(&entry, "", crate::OFFICIAL_MARKETPLACE_SOURCE);
        assert_eq!(view.publisher.kind, PublisherKind::FirstParty);
        assert_eq!(view.maturity, MaturityHint::Experimental);
        assert_eq!(view.install_policy.as_deref(), Some("not_available"));
    }
}
