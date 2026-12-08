//! Public DCC-MCP catalog for ecosystem discovery.
//!
//! Provides [`CatalogEntry`] (a typed YAML/JSON record), lightweight
//! [`CatalogSearchHit`] results, and two discovery functions — [`search`] and
//! [`describe`] — that can be wired up as
//! gateway MCP tools (`dcc_catalog__search` / `dcc_catalog__describe`).
//!
//! # YAML format (`dcc-mcp-catalog.yml`)
//!
//! ```yaml
//! version: "1"
//! entries:
//!   - name: "dcc-mcp-maya-skills"
//!     description: "Maya skill pack for DCC-MCP"
//!     dcc: ["maya"]
//!     url: "https://example.com/dcc-mcp-maya-skills"
//!     tags: ["skills", "maya", "official"]
//! ```

use std::path::Path;

use dcc_mcp_gateway_search::{SearchQuery, SearchRecord, rank_all};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod error;
pub use error::{CatalogError, CatalogValidationError};
mod validation;
pub use validation::{
    RELEASE_NOTES_SUMMARY_MAX, RELEASE_NOTES_URL_MAX, ReleaseNotesIssue, validate_catalog_entries,
    validate_entry, validate_entry_for_install, validate_release_notes_length,
};

mod core_bounds;
pub use core_bounds::{
    BoundKind, CORE_DISTRIBUTION, CORE_IMPORT_NAME, CoreBoundCode, CoreBoundComparison,
    CoreBoundPolicy, CoreBoundReport, CoreRequirement, CoreRuntimeReport, CoreVersion,
    DeclarationDrift, RuntimeVerdict, check_runtime, compare_declarations, derive_requirement,
    evaluate,
};

// ── types ─────────────────────────────────────────────────────────────────────

/// A single entry in the public DCC-MCP catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogEntry {
    /// Unique package / adapter name (e.g. `"dcc-mcp-maya-skills"`).
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// DCC application(s) this entry targets (e.g. `["maya", "blender"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dcc: Vec<String>,
    /// Generic application targets for this package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<CatalogTarget>,
    /// Canonical URL (GitHub repo, docs site, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Canonical public GitHub issues URL for machine-readable feedback routing.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "issuesUrl")]
    pub issues_url: Option<String>,
    /// Searchable tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Package version advertised by a marketplace catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Minimum dcc-mcp-core version required by this package.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "minCoreVersion"
    )]
    pub min_core_version: Option<String>,
    /// Bounded `dcc-mcp-core` requirement declared by this package.
    ///
    /// A PEP 440 specifier set such as `">=0.20.14,<0.21.0"`. Unlike
    /// [`Self::min_core_version`] it carries the upper bound required by the
    /// core version-bound contract; see [`core_bounds`].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "coreRequirement"
    )]
    pub core_requirement: Option<String>,
    /// Installation metadata for CLI-driven marketplace installs.
    ///
    /// Also deserializes from `source` (marketplace.json format) so that
    /// the same `CatalogEntry` struct can ingest both catalog.yml (`install`)
    /// and marketplace.json (`source`) install metadata.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "source")]
    pub install: Option<CatalogInstall>,
    /// Portable package metadata used to display Agent Plugins and multi-skill bundles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<CatalogPackage>,
    /// Maintainer or publishing organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer: Option<String>,
    /// Marketplace category used for curation and browse UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Human-readable notes describing a specific `version` of this package.
    ///
    /// The notes are metadata from the catalog only: consumers must pair them
    /// with the version they describe and must never present them as evidence
    /// that an artifact was signed by its publisher.
    // `deserialize_with` keeps malformed optional presentation metadata from
    // failing the whole catalog at parse time: a notes object missing required
    // strings becomes `None`, leaving package loading / update selection intact.
    // Content validity is still checked at the single validation boundary.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "releaseNotes",
        alias = "release_notes",
        deserialize_with = "deserialize_optional_release_notes"
    )]
    pub release_notes: Option<CatalogReleaseNotes>,
    /// Installation availability policy declared by the marketplace publisher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<CatalogPolicy>,
    /// External runtime prerequisites declared by the package publisher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<CatalogRequirements>,
    /// Icon path or URL (e.g. `"icon.png"` for repo-relative, or an absolute URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// 16:9 showcase image or animated GIF path relative to the repository root,
    /// or an absolute URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub showcase: Option<String>,
}

/// Portable package shape advertised by a marketplace entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogPackage {
    /// Package format. `agent-plugin` follows agent-plugins.org; `skill-bundle`
    /// is the legacy DCC-MCP multi-skill layout.
    pub format: CatalogPackageFormat,
    /// Agent Skill names included in the package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Typed installable components contained by this package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<CatalogComponent>,
}

/// A generic marketplace target, independent from DCC adapters.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct CatalogTarget {
    pub kind: CatalogTargetKind,
    pub id: String,
}

impl std::fmt::Display for CatalogTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}", self.kind, self.id)
    }
}

/// Supported target namespaces.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogTargetKind {
    Dcc,
    Application,
    Game,
    Web,
}

impl std::fmt::Display for CatalogTargetKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Dcc => "dcc",
            Self::Application => "application",
            Self::Game => "game",
            Self::Web => "web",
        })
    }
}

/// Portable package formats with explicit install semantics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogPackageFormat {
    Skill,
    SkillBundle,
    AgentPlugin,
    CuaProfile,
    Composite,
}

/// A typed package component and its safe package-relative root.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogComponent {
    pub kind: CatalogComponentKind,
    pub id: String,
    pub root: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogComponentKind {
    Skill,
    CuaProfile,
}

/// Installation policy attached to a marketplace package.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogPolicy {
    /// Whether a package may be installed by the current marketplace.
    pub installation: String,
    /// Publisher explanation for a curated version hold or installation withdrawal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Short, version-scoped release notes advertised by a catalog entry.
///
/// `summary` is plain text: consumers must not render it as markup. `url` must
/// be an absolute HTTPS link. Neither field is fetched or verified here —
/// validation is a single boundary check performed when the catalog is loaded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogReleaseNotes {
    /// Plain-text, human-readable summary (1–500 characters).
    pub summary: String,
    /// Absolute HTTPS URL to the full release notes (8–2048 characters).
    pub url: String,
}

/// Tolerant deserializer for optional release notes.
///
/// Optional presentation metadata must never break loading the package records
/// needed for install/outdated/update decisions. A `releaseNotes` value that is
/// not a well-formed `{summary: string, url: string}` object is dropped to
/// `None` instead of failing deserialization. Content validity (HTTPS, lengths)
/// is enforced separately at the single catalog validation boundary.
fn deserialize_optional_release_notes<'de, D>(
    deserializer: D,
) -> Result<Option<CatalogReleaseNotes>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| {
        let object = value.as_object()?;
        let summary = object.get("summary")?.as_str()?;
        let url = object.get("url")?.as_str()?;
        Some(CatalogReleaseNotes {
            summary: summary.to_owned(),
            url: url.to_owned(),
        })
    }))
}

/// External prerequisites needed to use a marketplace package.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CatalogRequirements {
    /// Required environment variable names. Values are never stored in the catalog.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    /// Required executable names that must be available on PATH.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bins: Vec<String>,
    /// Required Python package or import-module names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub python: Vec<String>,
    /// Required DCC-MCP skill names supplied by another package or adapter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
}

/// Installation metadata for a marketplace catalog entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogInstall {
    /// Install source type (`git`, `zip`, `path`, `pip`, ...).
    #[serde(rename = "type")]
    pub install_type: String,
    /// Source URL or local path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Full 40-character Git commit object ID for `git` installs.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
    /// Required SHA-256 content hash for `zip` and `pip` artifact installs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Repository-relative roots that contain the skills this package is allowed to install.
    #[serde(
        default,
        rename = "skillRoots",
        alias = "skill_roots",
        skip_serializing_if = "Option::is_none"
    )]
    pub skill_roots: Option<Vec<String>>,
    /// Pip package name (required when type is `pip`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pip_package: Option<String>,
    /// Optional pip extras (e.g. `["maya", "blender"]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pip_extras: Option<Vec<String>>,
    /// Python interpreter path for per-DCC installation (e.g. mayapy, hython, blender python).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "mayapy_path"
    )]
    pub python_path: Option<String>,
    /// Python entry point for running the adapter (e.g. `dcc_mcp_maya.cli:main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_point: Option<String>,
    /// Read-only MCP tool used to verify adapter readiness after installation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_tool: Option<String>,
    /// Agent-facing installation runbook, usually the adapter repo's raw install.md.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_url: Option<String>,
    /// Revision of the published Install SOP schema artifact (`-vN`) that this
    /// adapter's runbook targets.
    ///
    /// Mirrors `INSTALL_SOP_SCHEMA_REVISION` from
    /// `dcc_mcp_core.deployment.install_sop`. Absent means the adapter has not
    /// reported a revision yet, which keeps every pre-existing entry valid.
    ///
    /// This is the *artifact* revision, an independent counter from the report
    /// document's own `schema_version` field: the schema pins that field to a
    /// separate `const`, so an emitter must not copy this value into a report.
    /// Read the report field through
    /// `install_sop_report_schema_version()`.
    ///
    /// This is a declaration by the adapter author, not a verified conformance
    /// result: nothing here checks the runbook against the schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sop_version: Option<u32>,
    /// Lowercase hex SHA-256 digest of the Install SOP schema *document*.
    ///
    /// Lets a consumer pin the exact schema bytes an adapter was authored
    /// against instead of trusting [`CatalogInstall::sop_version`] alone. It
    /// anchors the schema file's bytes only; it is not evidence that the
    /// adapter's runbook conforms to that schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sop_schema_digest: Option<String>,
    /// Optional Adobe host plugin installation metadata for debug-link installs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adobe: Option<CatalogAdobeInstall>,
}

/// Adobe host-side plugin metadata.
///
/// The CLI receives source and debug-root paths from the operator. Catalogs
/// describe adapter-owned relative paths only, so public catalogs never embed
/// a developer workstation or studio mount.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogAdobeInstall {
    /// Adobe product identifier, for example `premierepro` or `aftereffects`.
    pub product: String,
    /// Host extension family (`uxp` or `cep`).
    #[serde(rename = "extensionType", alias = "extension_type")]
    pub extension_type: String,
    /// Plugin directory name under the configured Adobe debug root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    /// Relative plugin directory under the supplied source root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_subpath: Option<String>,
    /// Optional relative manifest path used for local verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    /// Optional relative target path under the configured Adobe debug root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_subpath: Option<String>,
}

/// Top-level catalog document.
#[derive(Debug, Deserialize)]
struct CatalogDoc {
    #[allow(dead_code)]
    #[serde(default)]
    version: Option<String>,
    #[serde(default, alias = "items", alias = "skills")]
    entries: Vec<CatalogEntry>,
}

// ── loading ───────────────────────────────────────────────────────────────────

/// Load catalog entries from a YAML file on disk.
///
/// Returns an empty `Vec` if the file does not exist (so callers that embed a
/// bundled catalog path don't hard-fail when the file is absent in tests or
/// minimal installs).
pub fn load_from_file(path: impl AsRef<Path>) -> Result<Vec<CatalogEntry>, CatalogError> {
    let path = path.as_ref();
    if !path.exists() {
        return Ok(vec![]);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| CatalogError::Io(path.display().to_string(), e))?;
    load_from_str(&text)
}

/// Parse catalog entries from a JSON or YAML string.
///
/// Tries JSON first (marketplace repo uses `marketplace.json`), then falls
/// back to YAML for backward compatibility with `dcc-mcp-catalog.yml`.
pub fn load_from_str(text: &str) -> Result<Vec<CatalogEntry>, CatalogError> {
    let trimmed = text.trim();
    // JSON detection: starts with `{` or `[` and doesn't start with `---`.
    let looks_like_json = trimmed.starts_with('{') || trimmed.starts_with('[');
    if looks_like_json && let Ok(doc) = serde_json::from_str::<CatalogDoc>(trimmed) {
        return Ok(doc.entries);
    }
    let doc: CatalogDoc =
        serde_yaml_ng::from_str(text).map_err(|e| CatalogError::Parse(e.to_string()))?;
    Ok(doc.entries)
}

// ── search / describe ─────────────────────────────────────────────────────────

/// A scored reference into the catalog entry slice.
///
/// Storing indices instead of full [`CatalogEntry`] clones avoids allocating
/// hundreds of entries before the caller trims to a paginated page.
#[derive(Debug, Clone, Copy)]
pub struct CatalogSearchHit {
    /// Index into the source `&[CatalogEntry]` slice.
    pub index: usize,
    /// Match quality score (higher = better match).
    pub score: u32,
}

/// Deprecated name for [`CatalogSearchHit`].
///
/// This catalog-local index reference is intentionally distinct from the
/// record-bearing `dcc_mcp_gateway_search::SearchHit` ranking result.
#[deprecated(since = "0.20.9", note = "use CatalogSearchHit")]
pub type SearchHit = CatalogSearchHit;

#[derive(Clone, Copy)]
struct CatalogSearchRecord<'a> {
    index: usize,
    entry: &'a CatalogEntry,
    search_tokens: &'a [String],
}

impl SearchRecord for CatalogSearchRecord<'_> {
    fn tool_slug(&self) -> &str {
        &self.entry.name
    }

    fn backend_tool(&self) -> &str {
        &self.entry.name
    }

    fn summary(&self) -> &str {
        &self.entry.description
    }

    fn skill_name(&self) -> Option<&str> {
        None
    }

    fn tags(&self) -> &[String] {
        &self.entry.tags
    }

    fn search_tokens(&self) -> &[String] {
        self.search_tokens
    }

    fn dcc_type(&self) -> &str {
        self.entry.dcc.first().map_or("", String::as_str)
    }

    fn instance_id(&self) -> Uuid {
        Uuid::nil()
    }

    fn loaded(&self) -> bool {
        true
    }
}

fn catalog_search_tokens(entry: &CatalogEntry) -> Vec<String> {
    let mut tokens = entry.dcc.clone();
    tokens.extend(
        entry
            .targets
            .iter()
            .flat_map(|target| [target.kind.to_string(), target.id.clone()]),
    );
    tokens.extend(entry.url.iter().cloned());
    tokens.extend(entry.version.iter().cloned());
    tokens.extend(entry.min_core_version.iter().cloned());
    tokens.extend(entry.core_requirement.iter().cloned());
    tokens.extend(entry.maintainer.iter().cloned());
    tokens.extend(entry.category.iter().cloned());
    if let Some(policy) = &entry.policy {
        tokens.push(policy.installation.clone());
    }
    if let Some(requires) = &entry.requires {
        tokens.extend(requires.env.iter().cloned());
        tokens.extend(requires.bins.iter().cloned());
        tokens.extend(requires.python.iter().cloned());
        tokens.extend(requires.skills.iter().cloned());
    }
    if let Some(package) = &entry.package {
        tokens.extend(package.skills.iter().cloned());
        tokens.extend(
            package
                .components
                .iter()
                .flat_map(|component| [component.id.clone(), component.root.clone()]),
        );
    }

    if let Some(install) = &entry.install {
        tokens.push(install.install_type.clone());
        tokens.extend(install.url.iter().cloned());
        tokens.extend(install.instructions_url.iter().cloned());
        tokens.extend(install.pip_package.iter().cloned());
        if let Some(extras) = &install.pip_extras {
            tokens.extend(extras.iter().cloned());
        }
    }

    tokens
}

/// Score every matching entry and return lightweight index references.
///
/// `query` is matched case-insensitively with fuzzy, token-aware ranking across
/// `name`, `description`, `dcc`, `tags`, version/maintainer/category metadata,
/// runtime requirements, and package URLs. An empty or whitespace-only query
/// returns all entries in source order with a score of 1.
///
/// Non-empty results are already ordered by descending relevance. Callers can
/// paginate the lightweight hits before cloning entries via [`materialise_page`].
pub fn search_hits(entries: &[CatalogEntry], query: &str) -> Vec<CatalogSearchHit> {
    if query.trim().is_empty() {
        return entries
            .iter()
            .enumerate()
            .map(|(i, _)| CatalogSearchHit { index: i, score: 1 })
            .collect();
    }

    let search_tokens: Vec<Vec<String>> = entries.iter().map(catalog_search_tokens).collect();
    let records: Vec<CatalogSearchRecord<'_>> = entries
        .iter()
        .enumerate()
        .zip(&search_tokens)
        .map(|((index, entry), tokens)| CatalogSearchRecord {
            index,
            entry,
            search_tokens: tokens,
        })
        .collect();
    let ranked = rank_all(
        &records,
        &SearchQuery {
            query: query.to_owned(),
            ..Default::default()
        },
    );

    ranked
        .into_iter()
        .map(|hit| CatalogSearchHit {
            index: hit.record.index,
            score: hit.score,
        })
        .collect()
}

/// Clone entries for a sorted page of [`CatalogSearchHit`]s.
///
/// `hits` is typically the result of [`search_hits`] after sorting and
/// slicing to `offset..offset+limit`. Only the entries referenced by the
/// final window are cloned.
pub fn materialise_page(entries: &[CatalogEntry], hits: &[CatalogSearchHit]) -> Vec<CatalogEntry> {
    hits.iter().map(|h| entries[h.index].clone()).collect()
}

/// Search catalog entries (backward-compatible convenience wrapper).
///
/// Returns cloned entries for every match.  Prefer [`search_hits`] +
/// [`materialise_page`] for paginated or score-aware callers.
pub fn search(entries: &[CatalogEntry], query: &str) -> Vec<CatalogEntry> {
    let hits = search_hits(entries, query);
    materialise_page(entries, &hits)
}

/// Look up a single entry by exact name.
pub fn describe(entries: &[CatalogEntry], name: &str) -> Option<CatalogEntry> {
    entries.iter().find(|e| e.name == name).cloned()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
