use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use dcc_mcp_catalog::{
    CatalogComponent, CatalogEntry, CatalogInstall, CatalogPackage, CatalogPackageFormat,
    CatalogPolicy, CatalogRequirements, CatalogTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

use crate::error::MarketplaceError;
use crate::path_component;
use crate::plugin::load_agent_plugin;
use crate::provenance::{is_full_git_pin, is_sha256_pin};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplacePackOptions {
    pub source_dir: PathBuf,
    pub out: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplacePackResult {
    pub package_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplacePublishOptions {
    pub package_dir: PathBuf,
    pub catalog_path: PathBuf,
    pub install_url: String,
    pub install_type: String,
    pub install_ref: Option<String>,
    pub skill_roots: Vec<String>,
    pub sha256: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub dcc: Vec<String>,
    pub targets: Vec<CatalogTarget>,
    pub package_format: Option<CatalogPackageFormat>,
    pub components: Vec<CatalogComponent>,
    pub version: Option<String>,
    pub maintainer: Option<String>,
    pub tags: Vec<String>,
    pub min_core_version: Option<String>,
    pub homepage_url: Option<String>,
    pub icon: Option<String>,
    pub showcase: Option<String>,
    pub requires_env: Vec<String>,
    pub requires_bin: Vec<String>,
    pub requires_python: Vec<String>,
    pub requires_skill: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketplacePublishResult {
    pub catalog_path: String,
    pub entry: CatalogEntry,
    pub action: String,
    pub count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct CatalogDoc {
    #[serde(default = "default_catalog_version")]
    version: String,
    #[serde(default)]
    entries: Vec<CatalogEntry>,
}

pub fn pack_marketplace_package(
    options: MarketplacePackOptions,
) -> Result<MarketplacePackResult, MarketplaceError> {
    let source_dir = options.source_dir;
    if !source_dir.is_dir() {
        return Err(MarketplaceError::Read(
            source_dir.display().to_string(),
            std::io::Error::new(std::io::ErrorKind::NotFound, "source directory not found"),
        ));
    }
    let _ = load_agent_plugin(&source_dir)?;

    let package_name = path_component(
        "package name",
        source_dir
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("marketplace-package"),
    )?;
    let out_path = resolve_pack_out_path(options.out, &source_dir, &package_name);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
    }

    let bytes = build_zip_bytes(&source_dir, &out_path)?;
    fs::write(&out_path, &bytes)
        .map_err(|err| MarketplaceError::ConfigIo(out_path.display().to_string(), err))?;
    Ok(MarketplacePackResult {
        package_path: out_path.display().to_string(),
        sha256: sha256_hex(&bytes),
        bytes: bytes.len() as u64,
    })
}

pub fn publish_marketplace_package(
    options: MarketplacePublishOptions,
) -> Result<MarketplacePublishResult, MarketplaceError> {
    let plugin = load_agent_plugin(&options.package_dir)?;
    let skill_meta = read_skill_frontmatter(&options.package_dir)?;
    let requirements = requirements_from_options(&options);
    let name = required_value(
        "name",
        options
            .name
            .or_else(|| plugin.as_ref().map(|plugin| plugin.manifest.name.clone()))
            .or_else(|| string_at(&skill_meta, &["name"]))
            .filter(|value| !value.trim().is_empty()),
    )?;
    let description = required_value(
        "description",
        options
            .description
            .or_else(|| {
                plugin
                    .as_ref()
                    .and_then(|plugin| plugin.manifest.description.clone())
            })
            .or_else(|| string_at(&skill_meta, &["description"]))
            .filter(|value| !value.trim().is_empty()),
    )?;
    let mut dcc = options.dcc;
    if dcc.is_empty() {
        dcc = list_or_csv_at(&skill_meta, &["metadata", "dcc-mcp", "dcc"]);
    }
    let tags = merge_unique(
        plugin
            .as_ref()
            .and_then(|plugin| plugin.manifest.keywords.clone())
            .unwrap_or_else(|| list_or_csv_at(&skill_meta, &["metadata", "dcc-mcp", "tags"])),
        options.tags,
    );
    let package = if let Some(format) = options.package_format {
        Some(CatalogPackage {
            format,
            skills: Vec::new(),
            components: options.components.clone(),
        })
    } else {
        package_metadata(plugin.as_ref(), &options.skill_roots)
    };

    let entry = CatalogEntry {
        name: path_component("package name", &name)?,
        description,
        dcc,
        targets: options.targets,
        url: options.homepage_url.or_else(|| {
            plugin
                .as_ref()
                .and_then(|plugin| plugin.manifest.homepage.clone())
        }),
        issues_url: string_at(&skill_meta, &["metadata", "dcc-mcp", "links", "issues"]),
        tags,
        version: options
            .version
            .or_else(|| {
                plugin
                    .as_ref()
                    .and_then(|plugin| plugin.manifest.version.clone())
            })
            .or_else(|| string_at(&skill_meta, &["metadata", "dcc-mcp", "version"])),
        min_core_version: options.min_core_version,
        // A floor is not a range: the package's real upper bound is unknown
        // here, and the catalog must not invent one.
        core_requirement: None,
        install: Some(CatalogInstall {
            install_type: options.install_type,
            url: Some(options.install_url),
            ref_: options.install_ref,
            sha256: options.sha256,
            skill_roots: (!options.skill_roots.is_empty()).then_some(options.skill_roots),
            pip_package: None,
            pip_extras: None,
            python_path: None,
            entry_point: None,
            probe_tool: None,
            instructions_url: None,
            adobe: None,
            sop_version: None,
            sop_schema_digest: None,
        }),
        package,
        maintainer: options.maintainer.or_else(|| {
            plugin
                .as_ref()
                .and_then(|plugin| plugin.manifest.author.as_ref()?.name.clone())
                .or_else(|| string_at(&skill_meta, &["metadata", "dcc-mcp", "maintainer"]))
                .or_else(|| string_at(&skill_meta, &["maintainer"]))
        }),
        category: Some("Skills".into()),
        release_notes: None,
        policy: Some(CatalogPolicy {
            installation: "available".into(),
            reason: None,
        }),
        requires: requirements,
        icon: options.icon,
        showcase: options
            .showcase
            .or_else(|| string_at(&skill_meta, &["metadata", "dcc-mcp", "showcase"])),
    };
    dcc_mcp_catalog::validate_entry(&entry)?;

    let (action, count) = upsert_catalog_entry(&options.catalog_path, entry.clone())?;
    Ok(MarketplacePublishResult {
        catalog_path: options.catalog_path.display().to_string(),
        entry,
        action,
        count,
    })
}

fn package_metadata(
    plugin: Option<&crate::plugin::AgentPluginPackage>,
    skill_roots: &[String],
) -> Option<CatalogPackage> {
    if let Some(plugin) = plugin {
        let skills = plugin
            .skill_dirs
            .iter()
            .filter_map(|dir| crate::add_repo::extract_skill_frontmatter(dir))
            .map(|skill| skill.name)
            .collect();
        return Some(CatalogPackage {
            format: CatalogPackageFormat::AgentPlugin,
            skills,
            components: Vec::new(),
        });
    }
    (skill_roots.len() > 1).then(|| CatalogPackage {
        format: CatalogPackageFormat::SkillBundle,
        skills: skill_roots
            .iter()
            .filter_map(|root| Path::new(root).file_name()?.to_str().map(String::from))
            .collect(),
        components: Vec::new(),
    })
}

fn resolve_pack_out_path(out: Option<PathBuf>, source_dir: &Path, package_name: &str) -> PathBuf {
    match out {
        Some(path) if path.extension().is_some() => path,
        Some(dir) => dir.join(format!("{package_name}.zip")),
        None => source_dir
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("{package_name}.zip")),
    }
}

fn build_zip_bytes(source_dir: &Path, out_path: &Path) -> Result<Vec<u8>, MarketplaceError> {
    let mut files = Vec::new();
    collect_pack_files(source_dir, source_dir, out_path, &mut files)?;
    if files.is_empty() {
        return Err(MarketplaceError::CommandFailed(format!(
            "no package files found under '{}'",
            source_dir.display()
        )));
    }
    files.sort();

    let cursor = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for rel in files {
        let full_path = source_dir.join(&rel);
        let rel_name = rel.to_string_lossy().replace('\\', "/");
        zip.start_file(rel_name, options)
            .map_err(|err| MarketplaceError::Archive("zip".into(), err.to_string()))?;
        let bytes = fs::read(&full_path)
            .map_err(|err| MarketplaceError::ConfigIo(full_path.display().to_string(), err))?;
        zip.write_all(&bytes)
            .map_err(|err| MarketplaceError::Archive("zip".into(), err.to_string()))?;
    }
    zip.finish()
        .map(|cursor| cursor.into_inner())
        .map_err(|err| MarketplaceError::Archive("zip".into(), err.to_string()))
}

fn collect_pack_files(
    root: &Path,
    dir: &Path,
    out_path: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(), MarketplaceError> {
    for entry in fs::read_dir(dir)
        .map_err(|err| MarketplaceError::ConfigIo(dir.display().to_string(), err))?
    {
        let entry =
            entry.map_err(|err| MarketplaceError::ConfigIo(dir.display().to_string(), err))?;
        let path = entry.path();
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if should_skip_path(&path, &file_name, out_path) {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))?;
        if file_type.is_dir() {
            collect_pack_files(root, &path, out_path, files)?;
        } else if file_type.is_file() {
            files.push(path.strip_prefix(root).unwrap_or(&path).to_path_buf());
        }
    }
    Ok(())
}

fn should_skip_path(path: &Path, name: &str, out_path: &Path) -> bool {
    path == out_path
        || matches!(
            name,
            ".git"
                | ".hg"
                | ".svn"
                | "target"
                | "node_modules"
                | "__pycache__"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
                | ".venv"
                | "venv"
        )
}

fn upsert_catalog_entry(
    path: &Path,
    entry: CatalogEntry,
) -> Result<(String, usize), MarketplaceError> {
    let mut raw = load_catalog_value(path)?;
    if raw.get("skills").is_some() || !path.exists() {
        let skills = raw
            .get_mut("skills")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                MarketplaceError::ConfigParse(
                    path.display().to_string(),
                    serde_json::Error::io(std::io::Error::other(
                        "marketplace v1 catalog must contain a skills array",
                    )),
                )
            })?;
        let entry_value = marketplace_v1_entry_value(&entry)?;
        let action = upsert_entry_value(skills, entry_value, &entry.name)?;
        let count = skills.len();
        save_catalog_value(path, &raw)?;
        return Ok((action, count));
    }

    let mut catalog: CatalogDoc = serde_json::from_value(raw)
        .map_err(|err| MarketplaceError::ConfigParse(path.display().to_string(), err))?;
    let action = upsert_entry(&mut catalog.entries, entry);
    let count = catalog.entries.len();
    save_catalog_doc(path, &catalog)?;
    Ok((action, count))
}

fn load_catalog_value(path: &Path) -> Result<Value, MarketplaceError> {
    if !path.exists() {
        return Ok(json!({
            "name": "dcc-mcp-local",
            "schemaVersion": "2",
            "version": "1.0.0",
            "skills": []
        }));
    }
    let text = fs::read_to_string(path)
        .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))?;
    serde_json::from_str(&text)
        .map_err(|err| MarketplaceError::ConfigParse(path.display().to_string(), err))
}

fn save_catalog_value(path: &Path, catalog: &Value) -> Result<(), MarketplaceError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
    }
    let text = serde_json::to_string_pretty(catalog)
        .expect("marketplace catalog serialization should not fail");
    fs::write(path, format!("{text}\n"))
        .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))
}

fn marketplace_v1_entry_value(entry: &CatalogEntry) -> Result<Value, MarketplaceError> {
    let version = required_entry_value(entry, "version", entry.version.as_deref())?;
    if entry.dcc.is_empty() && entry.targets.is_empty() {
        return Err(MarketplaceError::CommandFailed(format!(
            "marketplace entry '{}' requires at least one target",
            entry.name
        )));
    }
    if entry.tags.is_empty() {
        return Err(MarketplaceError::CommandFailed(format!(
            "marketplace v1 entry '{}' requires at least one tag",
            entry.name
        )));
    }
    let install = entry
        .install
        .as_ref()
        .ok_or_else(|| MarketplaceError::MissingInstall(entry.name.clone()))?;
    if install.url.as_deref().is_none_or(str::is_empty) {
        return Err(MarketplaceError::MissingInstall("source.url".into()));
    }
    if install.install_type == "git" && install.ref_.as_deref().is_none_or(str::is_empty) {
        return Err(MarketplaceError::MissingInstall("source.ref".into()));
    }
    if install.install_type == "zip" && install.sha256.as_deref().is_none_or(str::is_empty) {
        return Err(MarketplaceError::MissingInstall("source.sha256".into()));
    }

    let mut value = json!({
        "name": entry.name,
        "description": entry.description,
        "version": version,
        "dcc": entry.dcc,
        "targets": entry.targets,
        "tags": entry.tags,
        "category": entry.category.as_deref().unwrap_or("Skills"),
        "source": install,
        "policy": entry.policy.as_ref().unwrap_or(&CatalogPolicy {
            installation: "available".into(),
            reason: None,
        })
    });
    let object = value
        .as_object_mut()
        .expect("json object literal should remain an object");
    if let Some(requires) = entry.requires.as_ref() {
        object.insert("requires".into(), serde_json::to_value(requires).unwrap());
    }
    if let Some(min_core_version) = entry.min_core_version.as_ref() {
        object.insert(
            "minCoreVersion".into(),
            Value::String(min_core_version.clone()),
        );
    }
    if let Some(maintainer) = entry.maintainer.as_ref() {
        object.insert("maintainer".into(), Value::String(maintainer.clone()));
    }
    if let Some(docs) = entry.url.as_ref() {
        object.insert("docs".into(), Value::String(docs.clone()));
    }
    if let Some(icon) = entry.icon.as_ref() {
        object.insert("icon".into(), Value::String(icon.clone()));
    }
    if let Some(showcase) = entry.showcase.as_ref() {
        object.insert("showcase".into(), Value::String(showcase.clone()));
    }
    if let Some(package) = entry.package.as_ref() {
        object.insert("package".into(), serde_json::to_value(package).unwrap());
    }
    if let Some(notes) = entry.release_notes.as_ref() {
        object.insert("releaseNotes".into(), serde_json::to_value(notes).unwrap());
    }
    Ok(value)
}

fn required_entry_value<'a>(
    entry: &CatalogEntry,
    field: &str,
    value: Option<&'a str>,
) -> Result<&'a str, MarketplaceError> {
    value
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            MarketplaceError::CommandFailed(format!(
                "marketplace v1 entry '{}' requires {field}",
                entry.name
            ))
        })
}

fn upsert_entry_value(
    entries: &mut Vec<Value>,
    mut entry: Value,
    name: &str,
) -> Result<String, MarketplaceError> {
    for existing in entries.iter_mut() {
        if existing.get("name").and_then(Value::as_str) == Some(name) {
            preserve_marketplace_v1_metadata(&mut entry, existing);
            validate_marketplace_v1_entry(&entry)?;
            *existing = entry;
            return Ok("updated".to_string());
        }
    }
    validate_marketplace_v1_entry(&entry)?;
    entries.push(entry);
    Ok("created".to_string())
}

/// Candidate identity used to decide whether old release notes still apply.
/// Notes describe a specific version and immutable source pin; carrying them
/// over to a new version, source, or pin would show stale information.
#[derive(Debug, PartialEq, Eq)]
struct CandidateIdentity {
    version: Option<String>,
    install_type: Option<String>,
    source_url: Option<String>,
    pin: Option<String>,
}

fn candidate_identity(entry: &CatalogEntry) -> CandidateIdentity {
    let install = entry.install.as_ref();
    CandidateIdentity {
        version: entry.version.clone(),
        install_type: install.map(|install| install.install_type.clone()),
        source_url: install.and_then(|install| install.url.clone()),
        pin: install.and_then(|install| match install.install_type.as_str() {
            "git" => install.ref_.clone(),
            "zip" | "pip" => install.sha256.clone(),
            _ => None,
        }),
    }
}

fn candidate_identity_value(entry: &Value) -> CandidateIdentity {
    let source = entry.get("source");
    let install_type = source
        .and_then(|source| source.get("type"))
        .and_then(Value::as_str);
    CandidateIdentity {
        version: entry
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        install_type: install_type.map(str::to_owned),
        source_url: source
            .and_then(|source| source.get("url"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        pin: match install_type {
            Some("git") => source
                .and_then(|source| source.get("ref"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            Some("zip" | "pip") => source
                .and_then(|source| source.get("sha256"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        },
    }
}

fn keep_existing_notes(
    incoming_has_notes: bool,
    incoming: &CandidateIdentity,
    existing: &CandidateIdentity,
) -> bool {
    // An immutable pin is required: a mutable or missing pin cannot bind the
    // old notes to a specific candidate.
    let install_type = existing.install_type.as_deref().unwrap_or_default();
    let pinned = existing
        .pin
        .as_deref()
        .is_some_and(|pin| match install_type {
            "git" => is_full_git_pin(pin),
            "zip" | "pip" => is_sha256_pin(pin),
            _ => false,
        });
    pinned && !incoming_has_notes && incoming == existing
}

/// Preserve only notes that still satisfy the shared boundary check.
fn valid_inherited_notes(notes: &Value) -> Option<Value> {
    let candidate: dcc_mcp_catalog::CatalogReleaseNotes =
        serde_json::from_value(notes.clone()).ok()?;
    dcc_mcp_catalog::validate_release_notes_length(&candidate.summary, &candidate.url).ok()?;
    Some(notes.clone())
}

fn preserve_marketplace_v1_metadata(entry: &mut Value, existing: &Value) {
    let preserve_notes = keep_existing_notes(
        entry.get("releaseNotes").is_some(),
        &candidate_identity_value(entry),
        &candidate_identity_value(existing),
    )
    .then(|| existing.get("releaseNotes").and_then(valid_inherited_notes))
    .flatten();
    let Some(entry_object) = entry.as_object_mut() else {
        return;
    };
    let Some(existing_object) = existing.as_object() else {
        return;
    };
    preserve_requirement_fields(entry_object, existing_object);
    if let Some(notes) = preserve_notes {
        entry_object.insert("releaseNotes".to_string(), notes);
    }
    for key in [
        "minCoreVersion",
        "maintainer",
        "category",
        "policy",
        "requires",
        "docs",
        "icon",
        "showcase",
        "package",
        "license",
        "lifecycle",
        "replacedBy",
    ] {
        if !entry_object.contains_key(key)
            && let Some(value) = existing_object.get(key)
        {
            entry_object.insert(key.to_string(), value.clone());
        }
    }
}

fn validate_marketplace_v1_entry(entry: &Value) -> Result<(), MarketplaceError> {
    for key in [
        "name",
        "description",
        "version",
        "maintainer",
        "minCoreVersion",
        "source",
        "policy",
    ] {
        if entry.get(key).is_none() {
            return Err(MarketplaceError::CommandFailed(format!(
                "marketplace v1 entry is missing required field '{key}'"
            )));
        }
    }
    let has_dcc = entry
        .get("dcc")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty());
    let has_target = entry
        .get("targets")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty());
    if !has_dcc && !has_target {
        return Err(MarketplaceError::CommandFailed(
            "marketplace entry requires at least one target".into(),
        ));
    }
    if entry
        .get("tags")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return Err(MarketplaceError::CommandFailed(
            "marketplace v1 entry requires at least one tag".into(),
        ));
    }
    Ok(())
}

fn save_catalog_doc(path: &Path, catalog: &CatalogDoc) -> Result<(), MarketplaceError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
    }
    let text =
        serde_json::to_string_pretty(catalog).expect("CatalogDoc serialization should not fail");
    fs::write(path, format!("{text}\n"))
        .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))
}

fn upsert_entry(entries: &mut Vec<CatalogEntry>, entry: CatalogEntry) -> String {
    let mut entry = entry;
    for existing in entries.iter_mut() {
        if existing.name == entry.name {
            preserve_requirements(&mut entry.requires, existing.requires.as_ref());
            if entry.showcase.is_none() {
                entry.showcase.clone_from(&existing.showcase);
            }
            // Keep notes only for an unchanged candidate with no new notes.
            if entry.release_notes.is_none()
                && keep_existing_notes(
                    false,
                    &candidate_identity(&entry),
                    &candidate_identity(existing),
                )
            {
                entry.release_notes.clone_from(&existing.release_notes);
                if let Some(notes) = entry.release_notes.as_ref()
                    && dcc_mcp_catalog::validate_release_notes_length(&notes.summary, &notes.url)
                        .is_err()
                {
                    entry.release_notes = None;
                }
            }
            *existing = entry;
            return "updated".to_string();
        }
    }
    entries.push(entry);
    "created".to_string()
}

fn read_skill_frontmatter(dir: &Path) -> Result<Value, MarketplaceError> {
    let path = dir.join("SKILL.md");
    if !path.is_file() {
        return Ok(Value::Object(Default::default()));
    }
    let text = fs::read_to_string(&path)
        .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))?;
    let Some(rest) = text.strip_prefix("---") else {
        return Ok(Value::Object(Default::default()));
    };
    let Some(end) = rest.find("\n---") else {
        return Err(MarketplaceError::CommandFailed(format!(
            "SKILL.md frontmatter is not closed in '{}'",
            path.display()
        )));
    };
    serde_yaml_ng::from_str(rest[..end].trim()).map_err(|err| {
        MarketplaceError::CommandFailed(format!(
            "failed to parse SKILL.md frontmatter in '{}': {err}",
            path.display()
        ))
    })
}

fn string_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_string)
}

fn list_or_csv_at(value: &Value, path: &[&str]) -> Vec<String> {
    let mut current = value;
    for key in path {
        let Some(next) = current.get(*key) else {
            return Vec::new();
        };
        current = next;
    }
    if let Some(items) = current.as_array() {
        return items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect();
    }
    current
        .as_str()
        .map(|value| split_csv(value).collect())
        .unwrap_or_default()
}

fn split_csv(value: &str) -> impl Iterator<Item = String> + '_ {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn merge_unique(first: Vec<String>, second: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in first.into_iter().chain(second) {
        if !out.iter().any(|existing| existing == &value) {
            out.push(value);
        }
    }
    out
}

fn requirements_from_options(options: &MarketplacePublishOptions) -> Option<CatalogRequirements> {
    let requirements = CatalogRequirements {
        env: merge_unique(Vec::new(), options.requires_env.clone()),
        bins: merge_unique(Vec::new(), options.requires_bin.clone()),
        python: merge_unique(Vec::new(), options.requires_python.clone()),
        skills: merge_unique(Vec::new(), options.requires_skill.clone()),
    };
    (!requirements.env.is_empty()
        || !requirements.bins.is_empty()
        || !requirements.python.is_empty()
        || !requirements.skills.is_empty())
    .then_some(requirements)
}

fn preserve_requirements(
    incoming: &mut Option<CatalogRequirements>,
    existing: Option<&CatalogRequirements>,
) {
    let Some(existing) = existing else {
        return;
    };
    let Some(incoming) = incoming.as_mut() else {
        *incoming = Some(existing.clone());
        return;
    };
    if incoming.env.is_empty() {
        incoming.env.clone_from(&existing.env);
    }
    if incoming.bins.is_empty() {
        incoming.bins.clone_from(&existing.bins);
    }
    if incoming.python.is_empty() {
        incoming.python.clone_from(&existing.python);
    }
    if incoming.skills.is_empty() {
        incoming.skills.clone_from(&existing.skills);
    }
}

fn preserve_requirement_fields(
    incoming: &mut serde_json::Map<String, Value>,
    existing: &serde_json::Map<String, Value>,
) {
    let Some(existing_requires) = existing.get("requires") else {
        return;
    };
    let Some(incoming_requires) = incoming.get_mut("requires") else {
        incoming.insert("requires".into(), existing_requires.clone());
        return;
    };
    let (Some(incoming_requires), Some(existing_requires)) = (
        incoming_requires.as_object_mut(),
        existing_requires.as_object(),
    ) else {
        return;
    };
    for key in ["env", "bins", "python", "skills"] {
        if !incoming_requires.contains_key(key)
            && let Some(value) = existing_requires.get(key)
        {
            incoming_requires.insert(key.into(), value.clone());
        }
    }
}

fn required_value(kind: &str, value: Option<String>) -> Result<String, MarketplaceError> {
    value.ok_or_else(|| {
        MarketplaceError::CommandFailed(format!(
            "marketplace publish requires {kind}; pass --{kind} or add it to SKILL.md"
        ))
    })
}

fn default_catalog_version() -> String {
    "2".to_string()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes_entry(version: &str, ref_: &str) -> CatalogEntry {
        CatalogEntry {
            name: "with-notes".into(),
            description: "fixture".into(),
            dcc: vec!["maya".into()],
            targets: vec![],
            url: None,
            issues_url: None,
            tags: vec!["test".into()],
            version: Some(version.into()),
            min_core_version: None,
            core_requirement: None,
            install: Some(CatalogInstall {
                install_type: "git".into(),
                url: Some("https://example.com/repo.git".into()),
                ref_: Some(ref_.into()),
                sha256: None,
                skill_roots: None,
                pip_package: None,
                pip_extras: None,
                python_path: None,
                entry_point: None,
                probe_tool: None,
                instructions_url: None,
                adobe: None,
                sop_version: None,
                sop_schema_digest: None,
            }),
            package: None,
            maintainer: None,
            category: None,
            release_notes: Some(dcc_mcp_catalog::CatalogReleaseNotes {
                summary: "Preserved notes".into(),
                url: "https://example.com/notes".into(),
            }),
            policy: Some(CatalogPolicy {
                installation: "available".into(),
                reason: None,
            }),
            requires: None,
            icon: None,
            showcase: None,
        }
    }

    #[test]
    fn typed_upsert_preserves_notes_for_unchanged_candidate() {
        let existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let mut incoming = existing.clone();
        incoming.release_notes = None;
        let mut entries = vec![existing];
        assert_eq!(upsert_entry(&mut entries, incoming), "updated");
        assert_eq!(
            entries[0]
                .release_notes
                .as_ref()
                .map(|notes| notes.summary.as_str()),
            Some("Preserved notes")
        );
    }

    #[test]
    fn typed_upsert_drops_notes_when_candidate_pin_changes() {
        let existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let mut incoming = existing.clone();
        incoming.release_notes = None;
        incoming.install.as_mut().unwrap().ref_ =
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
        let mut entries = vec![existing];
        assert_eq!(upsert_entry(&mut entries, incoming), "updated");
        assert!(entries[0].release_notes.is_none());
    }

    #[test]
    fn typed_upsert_drops_notes_when_install_source_changes() {
        let existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let mut incoming = existing.clone();
        incoming.release_notes = None;
        incoming.install.as_mut().unwrap().url = Some("https://example.com/other-repo.git".into());
        let mut entries = vec![existing];
        assert_eq!(upsert_entry(&mut entries, incoming), "updated");
        assert!(entries[0].release_notes.is_none());
    }

    #[test]
    fn v1_preserve_drops_notes_when_install_source_changes() {
        let existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let existing_value = marketplace_v1_entry_value(&existing).unwrap();
        let mut changed = existing_value.clone();
        changed["source"]["url"] = Value::String("https://example.com/other-repo.git".into());
        changed.as_object_mut().unwrap().remove("releaseNotes");
        preserve_marketplace_v1_metadata(&mut changed, &existing_value);
        assert!(changed.get("releaseNotes").is_none());
    }

    #[test]
    fn v1_preserve_keeps_notes_only_for_unchanged_candidate() {
        let existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let existing_value = marketplace_v1_entry_value(&existing).unwrap();
        let incoming_value = marketplace_v1_entry_value(&existing).unwrap();
        let incoming_no_notes = {
            let mut value = incoming_value.clone();
            value.as_object_mut().unwrap().remove("releaseNotes");
            value
        };
        let mut preserved = incoming_no_notes.clone();
        preserve_marketplace_v1_metadata(&mut preserved, &existing_value);
        assert_eq!(
            preserved
                .get("releaseNotes")
                .and_then(|notes| notes.get("summary"))
                .and_then(Value::as_str),
            Some("Preserved notes")
        );

        let mut changed = existing_value.clone();
        changed["version"] = Value::String("2.0.0".into());
        changed.as_object_mut().unwrap().remove("releaseNotes");
        let mut changed = changed;
        preserve_marketplace_v1_metadata(&mut changed, &existing_value);
        assert!(changed.get("releaseNotes").is_none());
    }

    #[test]
    fn inherited_invalid_notes_are_dropped() {
        let mut existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        existing.release_notes.as_mut().unwrap().summary = "x".repeat(501);
        let existing_value = marketplace_v1_entry_value(&existing).unwrap();
        let mut incoming = existing_value.clone();
        incoming.as_object_mut().unwrap().remove("releaseNotes");
        preserve_marketplace_v1_metadata(&mut incoming, &existing_value);
        assert!(incoming.get("releaseNotes").is_none());

        let mut typed = existing.clone();
        typed.release_notes = None;
        let mut entries = vec![existing];
        assert_eq!(upsert_entry(&mut entries, typed), "updated");
        assert!(entries[0].release_notes.is_none());
    }

    #[test]
    fn notes_are_not_inherited_without_an_immutable_pin() {
        let mut existing = notes_entry("1.0.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        existing.install.as_mut().unwrap().ref_ = None;
        // Build the v1 shape directly: the serializer requires a git ref, but
        // an older catalog may still carry notes without one.
        let existing_value = serde_json::json!({
            "name": existing.name,
            "version": existing.version,
            "dcc": existing.dcc,
            "source": {
                "type": "git",
                "url": existing.install.as_ref().unwrap().url,
            },
            "releaseNotes": existing.release_notes,
        });
        let mut incoming = existing_value.clone();
        incoming.as_object_mut().unwrap().remove("releaseNotes");
        preserve_marketplace_v1_metadata(&mut incoming, &existing_value);
        assert!(incoming.get("releaseNotes").is_none());
    }

    #[test]
    fn mutable_git_ref_does_not_inherit_notes() {
        let existing = notes_entry("1.0.0", "main");
        let existing_value = marketplace_v1_entry_value(&existing).unwrap();
        let mut incoming = existing_value.clone();
        incoming.as_object_mut().unwrap().remove("releaseNotes");
        preserve_marketplace_v1_metadata(&mut incoming, &existing_value);
        assert!(incoming.get("releaseNotes").is_none());

        let mut typed = existing.clone();
        typed.release_notes = None;
        let mut entries = vec![existing];
        assert_eq!(upsert_entry(&mut entries, typed), "updated");
        assert!(entries[0].release_notes.is_none());
    }

    #[test]
    fn pack_skips_vcs_and_writes_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("my-skill");
        fs::create_dir_all(src.join(".git")).unwrap();
        fs::write(
            src.join("SKILL.md"),
            "---\nname: my-skill\ndescription: Test\n---\n",
        )
        .unwrap();
        fs::write(src.join(".git/config"), "secret").unwrap();

        let result = pack_marketplace_package(MarketplacePackOptions {
            source_dir: src.clone(),
            out: Some(tmp.path().join("dist")),
        })
        .unwrap();

        assert!(Path::new(&result.package_path).is_file());
        assert_eq!(result.sha256.len(), 64);
        let bytes = fs::read(&result.package_path).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert!(archive.by_name("SKILL.md").is_ok());
        assert!(archive.by_name(".git/config").is_err());
    }

    #[test]
    fn publish_upserts_catalog_entry_from_skill_md() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("my-skill");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("SKILL.md"),
            "---\nname: my-skill\ndescription: Test skill\nmetadata:\n  dcc-mcp:\n    dcc: maya, blender\n    version: 0.1.0\n    tags: modeling, test\n    showcase: docs/images/showcase.webp\n    links:\n      repo: https://github.com/dcc-mcp/my-skill\n      issues: https://github.com/dcc-mcp/my-skill/issues\n---\n",
        )
        .unwrap();
        let catalog_path = tmp.path().join("marketplace.json");

        let result = publish_marketplace_package(MarketplacePublishOptions {
            package_dir: src,
            catalog_path: catalog_path.clone(),
            install_url: "https://example.com/my-skill.zip".into(),
            install_type: "zip".into(),
            install_ref: None,
            skill_roots: vec!["skill/my-skill".into()],
            sha256: Some(format!("sha256:{}", "a".repeat(64))),
            name: None,
            description: None,
            dcc: Vec::new(),
            targets: Vec::new(),
            package_format: None,
            components: Vec::new(),
            version: None,
            maintainer: Some("dcc-mcp".into()),
            tags: vec!["extra".into()],
            min_core_version: Some("0.19.0".into()),
            homepage_url: None,
            icon: None,
            showcase: None,
            requires_env: vec!["MY_SKILL_TOKEN".into(), "MY_SKILL_TOKEN".into()],
            requires_bin: vec!["my-skill-cli".into()],
            requires_python: vec!["my_skill".into()],
            requires_skill: vec!["dcc-base".into()],
        })
        .unwrap();

        assert_eq!(result.action, "created");
        assert_eq!(result.entry.name, "my-skill");
        assert_eq!(result.entry.dcc, vec!["maya", "blender"]);
        assert_eq!(result.entry.version.as_deref(), Some("0.1.0"));
        assert_eq!(
            result.entry.issues_url.as_deref(),
            Some("https://github.com/dcc-mcp/my-skill/issues")
        );
        assert_eq!(
            result.entry.showcase.as_deref(),
            Some("docs/images/showcase.webp")
        );
        let requires = result.entry.requires.as_ref().unwrap();
        assert_eq!(requires.env, vec!["MY_SKILL_TOKEN"]);
        assert_eq!(requires.bins, vec!["my-skill-cli"]);
        assert_eq!(requires.python, vec!["my_skill"]);
        assert_eq!(requires.skills, vec!["dcc-base"]);
        let text = fs::read_to_string(catalog_path).unwrap();
        assert!(text.contains("\"schemaVersion\": \"2\""));
        assert!(text.contains("\"skills\": ["));
        assert!(text.contains("\"minCoreVersion\": \"0.19.0\""));
        assert!(text.contains("\"source\": {"));
        assert!(text.contains("\"skillRoots\": ["));
        assert!(text.contains("\"showcase\": \"docs/images/showcase.webp\""));
        assert!(text.contains("\"MY_SKILL_TOKEN\""));
    }

    #[test]
    fn publish_reads_agent_plugin_manifest_and_components() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("rig-plugin");
        fs::create_dir_all(src.join("skills/inspect")).unwrap();
        fs::create_dir_all(src.join("skills/act")).unwrap();
        fs::write(
            src.join("plugin.json"),
            format!(
                r#"{{"$schema":"{}","name":"rig-plugin","version":"1.2.0","description":"Rig workflows","author":{{"name":"dcc-mcp"}},"keywords":["rigging"]}}"#,
                crate::plugin::AGENT_PLUGIN_SCHEMA_V1
            ),
        )
        .unwrap();
        for name in ["inspect", "act"] {
            fs::write(
                src.join(format!("skills/{name}/SKILL.md")),
                format!("---\nname: {name}\ndescription: {name} rig data\n---\n"),
            )
            .unwrap();
        }

        let result = publish_marketplace_package(MarketplacePublishOptions {
            package_dir: src,
            catalog_path: tmp.path().join("marketplace.json"),
            install_url: "https://example.com/rig-plugin.zip".into(),
            install_type: "zip".into(),
            install_ref: None,
            skill_roots: vec!["skills/inspect".into(), "skills/act".into()],
            sha256: Some(format!("sha256:{}", "a".repeat(64))),
            name: None,
            description: None,
            dcc: vec!["maya".into()],
            targets: Vec::new(),
            package_format: None,
            components: Vec::new(),
            version: None,
            maintainer: None,
            tags: Vec::new(),
            min_core_version: Some("0.19.0".into()),
            homepage_url: None,
            icon: None,
            showcase: None,
            requires_env: Vec::new(),
            requires_bin: Vec::new(),
            requires_python: Vec::new(),
            requires_skill: Vec::new(),
        })
        .unwrap();

        assert_eq!(result.entry.name, "rig-plugin");
        assert_eq!(result.entry.version.as_deref(), Some("1.2.0"));
        assert_eq!(result.entry.maintainer.as_deref(), Some("dcc-mcp"));
        assert_eq!(result.entry.tags, vec!["rigging"]);
        let package = result.entry.package.unwrap();
        assert_eq!(package.format, CatalogPackageFormat::AgentPlugin);
        assert_eq!(package.skills, vec!["act", "inspect"]);
    }

    #[test]
    fn typed_catalog_update_preserves_unset_requirements_and_showcase() {
        let existing = serde_json::from_value(json!({
            "name": "my-skill",
            "description": "Existing",
            "requires": {
                "env": ["OLD_TOKEN"],
                "bins": ["existing-cli"],
                "python": ["existing_module"],
                "skills": ["dcc-base"]
            },
            "showcase": "docs/images/existing.webp"
        }))
        .unwrap();
        let incoming = serde_json::from_value(json!({
            "name": "my-skill",
            "description": "Updated",
            "requires": { "env": ["NEW_TOKEN"] }
        }))
        .unwrap();
        let mut entries = vec![existing];

        assert_eq!(upsert_entry(&mut entries, incoming), "updated");
        let entry = &entries[0];
        let requires = entry.requires.as_ref().unwrap();
        assert_eq!(requires.env, vec!["NEW_TOKEN"]);
        assert_eq!(requires.bins, vec!["existing-cli"]);
        assert_eq!(requires.python, vec!["existing_module"]);
        assert_eq!(requires.skills, vec!["dcc-base"]);
        assert_eq!(entry.showcase.as_deref(), Some("docs/images/existing.webp"));
    }
}
