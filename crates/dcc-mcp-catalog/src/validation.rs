use super::{CatalogEntry, CatalogInstall};
use crate::CatalogValidationError;
use crate::core_bounds::{CoreBoundPolicy, derive_requirement, evaluate};

// ── release-notes boundary ────────────────────────────────────────────────────

/// Reason a `releaseNotes` value is not safe to expose to consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseNotesIssue {
    MissingSummary,
    SummaryTooLong,
    MissingUrl,
    UrlTooLong,
    UrlNotHttps,
    UrlHasFragmentOrQuery,
    UrlHasWhitespace,
    /// The URL did not parse as an absolute URL at all.
    UrlInvalid,
    /// The parsed URL has no host.
    UrlHostMissing,
    /// The URL embeds userinfo credentials.
    UrlHasCredentials,
}

impl ReleaseNotesIssue {
    /// Stable machine-readable code for CLI / Desktop error reporting.
    pub fn code(self) -> &'static str {
        match self {
            Self::MissingSummary => "summary_empty",
            Self::SummaryTooLong => "summary_too_long",
            Self::MissingUrl => "url_empty",
            Self::UrlTooLong => "url_too_long",
            Self::UrlNotHttps => "url_not_https",
            Self::UrlHasFragmentOrQuery => "url_has_fragment_or_query",
            Self::UrlHasWhitespace => "url_has_whitespace",
            Self::UrlInvalid => "url_invalid",
            Self::UrlHostMissing => "url_host_missing",
            Self::UrlHasCredentials => "url_has_credentials",
        }
    }
}

/// Maximum length of the plain-text `summary`, in bytes.
pub const RELEASE_NOTES_SUMMARY_MAX: usize = 500;
/// Maximum length of the absolute HTTPS `url`, in bytes.
pub const RELEASE_NOTES_URL_MAX: usize = 2048;

/// Validate release notes at the single external-directory boundary.
///
/// Entries without notes are valid. Notes are pure metadata: this check does
/// not fetch the URL and does not attest that a publisher signed the release.
/// Length limits are byte limits so oversized multibyte input cannot inflate a
/// catalog response or a Desktop detail panel.
pub fn validate_release_notes_length(summary: &str, url: &str) -> Result<(), ReleaseNotesIssue> {
    if summary.trim().is_empty() {
        return Err(ReleaseNotesIssue::MissingSummary);
    }
    if summary.len() > RELEASE_NOTES_SUMMARY_MAX {
        return Err(ReleaseNotesIssue::SummaryTooLong);
    }
    if url.len() > RELEASE_NOTES_URL_MAX {
        return Err(ReleaseNotesIssue::UrlTooLong);
    }
    if url.is_empty() {
        return Err(ReleaseNotesIssue::MissingUrl);
    }
    if url
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte == b'\\')
    {
        return Err(ReleaseNotesIssue::UrlHasWhitespace);
    }
    if url.contains('#') || url.contains('?') {
        return Err(ReleaseNotesIssue::UrlHasFragmentOrQuery);
    }
    if !url.starts_with("https://") {
        return Err(ReleaseNotesIssue::UrlNotHttps);
    }
    // Parse with a real URL parser so malformed authorities (bad ports, empty
    // registrable names, stray characters) cannot slip through a regex.
    let parsed = url::Url::parse(url).map_err(|_| ReleaseNotesIssue::UrlInvalid)?;
    if parsed.scheme() != "https" || !url.starts_with("https://") {
        return Err(ReleaseNotesIssue::UrlNotHttps);
    }
    if parsed.host_str().unwrap_or_default().is_empty() {
        return Err(ReleaseNotesIssue::UrlHostMissing);
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err(ReleaseNotesIssue::UrlHasCredentials);
    }
    Ok(())
}

// ── schema validation ─────────────────────────────────────────────────────────

/// JSON Schema (Draft 2020-12) for marketplace-v2 catalog entries.
///
/// Each entry must declare at least `name` and `description`; all other
/// fields are optional.  `additionalProperties: false` on both the top-level
/// document and each entry catches typos early.
const MARKETPLACE_V2_SCHEMA_JSON: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://dcc-mcp.github.io/schemas/marketplace-v2.schema.json",
  "title": "DCC-MCP Marketplace Catalog",
  "description": "Schema for marketplace.json catalog entries",
  "type": "object",
  "required": ["entries"],
  "properties": {
    "version": { "type": "string" },
    "entries": {
      "type": "array",
      "items": { "$ref": "#/$defs/entry" }
    }
  },
  "additionalProperties": false,
  "$defs": {
    "entry": {
      "type": "object",
      "required": ["name", "description"],
      "properties": {
        "name":        { "type": "string", "minLength": 1 },
        "description": { "type": "string", "minLength": 1 },
        "dcc":         { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
        "targets": {
          "type": "array",
          "minItems": 1,
          "items": {
            "type": "object",
            "required": ["kind", "id"],
            "properties": {
              "kind": { "type": "string", "enum": ["dcc", "application", "game", "web"] },
              "id": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
          },
          "uniqueItems": true
        },
        "url":         { "type": "string" },
        "issues_url":  { "type": "string", "pattern": "^https://github\\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/issues/?$" },
        "tags":        { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
        "version":          { "type": "string" },
        "min_core_version": { "type": "string" },
        "core_requirement": { "type": "string", "minLength": 1 },
        "maintainer":       { "type": "string" },
        "category":         { "type": "string" },
        "releaseNotes": {
          "type": "object",
          "required": ["summary", "url"],
          "properties": {
            "summary": { "type": "string", "minLength": 1, "maxLength": 500 },
            "url": { "type": "string", "minLength": 8, "maxLength": 2048, "pattern": "^https://" }
          },
          "additionalProperties": false
        },
        "policy": {
          "type": "object",
          "required": ["installation"],
          "properties": {
            "installation": { "type": "string" },
            "reason": { "type": "string", "minLength": 1 }
          },
          "additionalProperties": false
        },
        "requires": {
          "type": "object",
          "properties": {
            "env": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
            "bins": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
            "python": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
            "skills": { "type": "array", "items": { "type": "string" }, "uniqueItems": true }
          },
          "additionalProperties": false
        },
        "icon":        { "type": "string" },
        "showcase": {
          "type": "string",
          "pattern": "^(https?://[^\\s]+|[A-Za-z0-9][A-Za-z0-9._-]*(/[A-Za-z0-9][A-Za-z0-9._-]*)*\\.(png|jpg|jpeg|webp|avif|gif))$"
        },
        "package": {
          "type": "object",
          "required": ["format"],
          "properties": {
            "format": { "type": "string", "enum": ["skill", "agent-plugin", "skill-bundle", "cua-profile", "composite"] },
            "skills": {
              "type": "array",
              "items": { "type": "string", "minLength": 1 },
              "uniqueItems": true
            },
            "components": {
              "type": "array",
              "items": {
                "type": "object",
                "required": ["kind", "id", "root"],
                "properties": {
                  "kind": { "type": "string", "enum": ["skill", "cua-profile"] },
                  "id": { "type": "string", "minLength": 1 },
                  "root": { "type": "string", "minLength": 1 }
                },
                "additionalProperties": false
              }
            }
          },
          "allOf": [
            {
              "if": { "properties": { "format": { "enum": ["skill", "agent-plugin", "skill-bundle"] } } },
              "then": { "required": ["skills"], "properties": { "skills": { "minItems": 1 } } }
            },
            {
              "if": { "properties": { "format": { "const": "skill-bundle" } } },
              "then": { "properties": { "skills": { "minItems": 2 } } }
            },
            {
              "if": { "properties": { "format": { "const": "cua-profile" } } },
              "then": { "required": ["components"], "properties": { "components": { "minItems": 1, "maxItems": 1 } } }
            }
          ],
          "additionalProperties": false
        },
        "install": {
          "type": "object",
          "required": ["type"],
          "properties": {
            "type":        { "type": "string", "enum": ["git", "zip", "path", "pip"] },
            "url":         { "type": "string" },
            "ref":         { "type": "string" },
            "sha256":      { "type": "string" },
            "skillRoots":  { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
            "pip_package": { "type": "string", "pattern": "^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$" },
            "pip_extras":  { "type": "array", "items": { "type": "string", "pattern": "^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$" }, "uniqueItems": true },
            "python_path": { "type": "string" },
            "entry_point": { "type": "string" },
            "probe_tool": { "type": "string", "minLength": 1 },
            "instructions_url": { "type": "string" },
            "sop_version": { "type": "integer", "minimum": 1 },
            "sop_schema_digest": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
            "adobe": {
              "type": "object",
              "required": ["product", "extensionType"],
              "properties": {
                "product": { "type": "string", "minLength": 1 },
                "extensionType": { "type": "string", "enum": ["uxp", "cep"] },
                "plugin_id": { "type": "string", "minLength": 1 },
                "source_subpath": { "type": "string", "minLength": 1 },
                "manifest_path": { "type": "string", "minLength": 1 },
                "target_subpath": { "type": "string", "minLength": 1 }
              },
              "additionalProperties": false
            }
          },
          "allOf": [
            {
              "if": { "properties": { "type": { "const": "git" } } },
              "then": {
                "required": ["url", "ref"],
                "properties": { "ref": { "pattern": "^[0-9a-fA-F]{40}$" } }
              }
            },
            {
              "if": { "properties": { "type": { "const": "zip" } } },
              "then": {
                "required": ["url", "sha256"],
                "properties": { "sha256": { "pattern": "^(sha256:)?[0-9a-fA-F]{64}$" } }
              }
            },
            {
              "if": { "properties": { "type": { "const": "pip" } } },
              "then": {
                "required": ["url", "sha256", "pip_package"],
                "properties": {
                  "url": { "pattern": "^https://" },
                  "sha256": { "pattern": "^(sha256:)?[0-9a-fA-F]{64}$" },
                  "pip_package": { "minLength": 1 }
                }
              }
            }
          ],
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    }
  }
}"##;

/// Validate a single [`CatalogEntry`] against the marketplace-v2 JSON Schema.
///
/// Returns `Ok(())` if the entry is valid, or a
/// [`CatalogValidationError::ValidationFailed`] with a human-readable message
/// describing what failed.
pub fn validate_entry(entry: &CatalogEntry) -> Result<(), CatalogValidationError> {
    validate_entry_contract(entry, true)
}

/// Validate the install-relevant contract of an entry.
///
/// This runs the same schema, integrity, and core-bound checks as
/// [`validate_entry`] but skips the optional `releaseNotes` boundary check.
/// Display metadata must never decide whether an otherwise valid package can
/// be installed or updated.
pub fn validate_entry_for_install(entry: &CatalogEntry) -> Result<(), CatalogValidationError> {
    validate_entry_contract(entry, false)
}

fn validate_entry_contract(
    entry: &CatalogEntry,
    include_release_notes: bool,
) -> Result<(), CatalogValidationError> {
    let mut value = serde_json::to_value(entry).map_err(|e| {
        CatalogValidationError::SchemaError(format!(
            "failed to serialize entry '{}' for validation: {e}",
            entry.name
        ))
    })?;
    if !include_release_notes {
        if let Some(object) = value.as_object_mut() {
            object.remove("releaseNotes");
        }
    }

    let schema = entry_schema()?;
    let validation = schema.validate(&value);
    if let Err(err) = validation {
        return Err(CatalogValidationError::ValidationFailed {
            name: entry.name.clone(),
            message: format!("  - {}: {}", err.instance_path, err),
        });
    }
    if let Some(install) = entry
        .install
        .as_ref()
        .filter(|install| install.install_type == "pip")
    {
        validate_pip_artifact_binding(entry, install)?;
    }
    validate_core_requirement(entry)?;
    if include_release_notes {
        validate_entry_release_notes(entry)?;
    }
    Ok(())
}

/// Apply the byte-length and URL boundary check once, after the schema pass.
fn validate_entry_release_notes(entry: &CatalogEntry) -> Result<(), CatalogValidationError> {
    let Some(notes) = entry.release_notes.as_ref() else {
        return Ok(());
    };
    validate_release_notes_length(&notes.summary, &notes.url).map_err(|issue| {
        CatalogValidationError::ValidationFailed {
            name: entry.name.clone(),
            message: format!("  - /releaseNotes: {}", issue.code()),
        }
    })
}

fn validate_pip_artifact_binding(
    entry: &CatalogEntry,
    install: &CatalogInstall,
) -> Result<(), CatalogValidationError> {
    let package = install.pip_package.as_deref().unwrap_or_default().trim();
    let version = entry.version.as_deref().unwrap_or_default().trim();
    let artifact_url = install.url.as_deref().unwrap_or_default().trim();
    let filename = artifact_url.rsplit('/').next().unwrap_or_default();
    let normalized_package = package
        .chars()
        .map(|character| match character {
            '-' | '.' => '_',
            other => other.to_ascii_lowercase(),
        })
        .collect::<String>();
    let expected_prefix = format!("{normalized_package}-{version}-");
    let valid = !version.is_empty()
        && !artifact_url.contains('#')
        && !artifact_url.contains('?')
        && filename
            .to_ascii_lowercase()
            .starts_with(&expected_prefix.to_ascii_lowercase())
        && filename.ends_with("-py3-none-any.whl");
    if valid {
        return Ok(());
    }
    Err(CatalogValidationError::ValidationFailed {
        name: entry.name.clone(),
        message: format!(
            "  - /install/url: pip artifact must be an immutable py3-none-any wheel for {package}=={version}"
        ),
    })
}

/// Reject a `core_requirement` that violates the core version-bound contract.
///
/// `dcc-mcp-core` ships breaking changes on every minor bump, so a catalog
/// entry may only claim a bounded range that admits one minor line. Entries
/// that only publish `min_core_version` stay valid: the field is a floor, not a
/// range, and the adapter's true upper bound is not core's to invent.
fn validate_core_requirement(entry: &CatalogEntry) -> Result<(), CatalogValidationError> {
    let Some(requirement) = entry.core_requirement.as_deref() else {
        return Ok(());
    };
    let policy = CoreBoundPolicy::default();
    let report = evaluate(requirement, &policy);
    if report.is_ok() {
        return Ok(());
    }
    let mut message = format!(
        "  - /core_requirement: '{}' violates the core version-bound contract: {}",
        requirement,
        report
            .codes
            .iter()
            .map(|code| code.description())
            .collect::<Vec<_>>()
            .join("; ")
    );
    if let Some(suggestion) = report.suggestion.as_deref() {
        message.push_str(&format!("; use '{suggestion}'"));
    } else if let Some(derived) = entry
        .min_core_version
        .as_deref()
        .and_then(derive_requirement)
    {
        message.push_str(&format!("; from min_core_version use '{derived}'"));
    }
    Err(CatalogValidationError::ValidationFailed {
        name: entry.name.clone(),
        message,
    })
}

/// Validate a slice of [`CatalogEntry`] against the marketplace-v2 JSON Schema.
///
/// Returns `Ok(())` if all entries pass, or
/// [`CatalogValidationError::MultipleFailures`] aggregating each failed entry.
pub fn validate_catalog_entries(entries: &[CatalogEntry]) -> Result<(), CatalogValidationError> {
    let mut failures = Vec::new();
    for entry in entries {
        if let Err(err) = validate_entry(entry) {
            failures.push(err);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        let count = failures.len();
        Err(CatalogValidationError::MultipleFailures { count, failures })
    }
}

/// Compile the entry sub-schema once from `$defs/entry`.
fn entry_schema() -> Result<jsonschema::Validator, CatalogValidationError> {
    let schema_value: serde_json::Value = serde_json::from_str(MARKETPLACE_V2_SCHEMA_JSON)
        .map_err(|e| {
            CatalogValidationError::SchemaError(format!("invalid embedded schema: {e}"))
        })?;
    let entry_schema_value = schema_value
        .pointer("/$defs/entry")
        .cloned()
        .ok_or_else(|| {
            CatalogValidationError::SchemaError("missing $defs/entry in schema".into())
        })?;
    jsonschema::validator_for(&entry_schema_value)
        .map_err(|e| CatalogValidationError::SchemaError(format!("failed to compile schema: {e}")))
}
