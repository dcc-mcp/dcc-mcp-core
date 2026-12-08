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

/// Minimal shared detail DTO for CLI JSON and Desktop read-only consumption.
///
/// The CLI serializes this DTO directly; a non-MCP client can consume the same
/// shape. It intentionally contains no local paths, credentials, or install
/// side effects.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplaceDetailView {
    pub name: String,
    pub version: Option<String>,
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
/// signature. Only immutable git installs into `github.com/dcc-mcp/*` qualify.
const FIRST_PARTY_OWNER: &str = "dcc-mcp";

/// Classify an entry's publisher from its immutable install source.
pub fn classify_publisher(entry: &CatalogEntry) -> PublisherProvenance {
    let install = entry.install.as_ref();
    let source_url = install.and_then(|install| install.url.clone());
    let basis = match install {
        None => ProvenanceBasis::NoInstallSource,
        Some(install)
            if is_first_party_source(install.install_type.as_str(), install.url.as_deref()) =>
        {
            ProvenanceBasis::TrustedRepositoryRule
        }
        Some(_) => ProvenanceBasis::ExternalRepository,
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
        source_url,
    }
}

/// True only for immutable git installs into a project-owned GitHub repository.
///
/// Pinned zip/pip artifacts are deliberately excluded: their URLs point at a
/// package index or a release asset, which is not a stable ownership signal.
fn is_first_party_source(install_type: &str, url: Option<&str>) -> bool {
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
/// validation in `dcc_mcp_catalog::validate_entry`.
pub fn release_notes_view(entry: &CatalogEntry) -> Option<ReleaseNotesView> {
    let version = entry.version.as_deref()?;
    if version.trim().is_empty() {
        return None;
    }
    let CatalogReleaseNotes { summary, url } = entry.release_notes.as_ref()?;
    let view = ReleaseNotesView {
        version: version.to_owned(),
        summary: summary.clone(),
        url: url.clone(),
    };
    // Defense at the reuse boundary: never emit a view that failed validation,
    // even if a caller skipped catalog validation and passed the entry here.
    dcc_mcp_catalog::validate_release_notes_length(&view.summary, &view.url)
        .ok()
        .map(|()| view)
}

/// Build the shared detail view for a validated catalog entry.
pub fn detail_view(entry: &CatalogEntry) -> MarketplaceDetailView {
    MarketplaceDetailView {
        name: entry.name.clone(),
        version: entry.version.clone(),
        publisher: classify_publisher(entry),
        maturity: maturity_hint(entry),
        install_policy: entry
            .policy
            .as_ref()
            .map(|policy| policy.installation.clone()),
        release_notes: release_notes_view(entry),
    }
}

/// A non-official source must not silently substitute for an official entry.
///
/// Search/inspect order already prefers earlier sources; this guard stops a
/// later third-party source from shadowing a first-party entry with the same
/// name by returning `true` when the newcomer claims the name of an already
/// accepted first-party entry.
pub fn would_shadow_first_party(accepted: &CatalogEntry, candidate: &CatalogEntry) -> bool {
    accepted.name.eq_ignore_ascii_case(&candidate.name)
        && classify_publisher(accepted).kind == PublisherKind::FirstParty
        && classify_publisher(candidate).kind != PublisherKind::FirstParty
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
    fn first_party_requires_trusted_immutable_git_source() {
        let official = entry(
            Some("git"),
            Some("https://github.com/dcc-mcp/dcc-mcp-maya-mgear"),
            Some("someone-else"),
        );
        assert_eq!(
            classify_publisher(&official).kind,
            PublisherKind::FirstParty
        );

        // A maintainer claim or tag on a third-party repo cannot promote it.
        let mut third = entry(
            Some("git"),
            Some("https://github.com/outside/project"),
            Some("dcc-mcp"),
        );
        third.tags.push("official".into());
        assert_eq!(classify_publisher(&third).kind, PublisherKind::ThirdParty);

        let pip = entry(
            Some("pip"),
            Some("https://github.com/dcc-mcp/project/releases/x.whl"),
            None,
        );
        assert_eq!(classify_publisher(&pip).kind, PublisherKind::ThirdParty);

        let unknown = entry(None, None, None);
        assert_eq!(classify_publisher(&unknown).kind, PublisherKind::Unknown);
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
    fn rejected_notes_never_reach_the_view() {
        let mut entry = entry(None, None, None);
        entry.release_notes = Some(CatalogReleaseNotes {
            summary: "ok".into(),
            url: "javascript:alert(1)".into(),
        });
        assert!(release_notes_view(&entry).is_none());
        assert!(validate_release_notes_length("ok", "javascript:alert(1)").is_err());
    }

    #[test]
    fn shadow_guard_protects_an_official_name() {
        let official = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        let impostor = entry(Some("git"), Some("https://github.com/stranger/demo"), None);
        assert!(would_shadow_first_party(&official, &impostor));
        assert!(!would_shadow_first_party(&impostor, &official));
    }

    #[test]
    fn detail_view_keeps_policy_separate_from_provenance() {
        let mut entry = entry(Some("git"), Some("https://github.com/dcc-mcp/demo"), None);
        entry.tags.push("experimental".into());
        entry.policy = Some(CatalogPolicy {
            installation: "not_available".into(),
            reason: None,
        });
        let view = detail_view(&entry);
        assert_eq!(view.publisher.kind, PublisherKind::FirstParty);
        assert_eq!(view.maturity, MaturityHint::Experimental);
        assert_eq!(view.install_policy.as_deref(), Some("not_available"));
    }
}
