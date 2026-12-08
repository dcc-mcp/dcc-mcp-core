//! Shared [`MarketplaceService`] — catalog fetch, install/uninstall, source
//! management, installed state persistence, and integrity verification.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dcc_mcp_catalog::{
    self, CatalogEntry, CatalogInstall, CatalogPackageFormat, CatalogTarget, CatalogTargetKind,
};

use crate::bundle::bundle_package_dir;
use crate::error::MarketplaceError;
use crate::handler::{InstallRequest, UninstallRequest, handler_for};
use crate::provenance::{dedupe_by_trusted_source, detail_view_unchecked_notes};
use crate::source::{builtin_source, dedupe_sources, normalise_source};
use crate::types::{
    InstalledMarketplacePackage, MarketplaceActivation, MarketplaceHit, MarketplaceInspectResult,
    MarketplaceInstallResult, MarketplaceInstalledList, MarketplaceInstalledState,
    MarketplaceOutdatedList, MarketplaceSearchResult, MarketplaceSource, MarketplaceSourceOrigin,
    MarketplaceUninstallResult, MarketplaceUpdateResult, OFFICIAL_MARKETPLACE_ATTESTATION,
    OFFICIAL_MARKETPLACE_SOURCE, OutdatedMarketplacePackage, RepoInstallResult, RepoSkillList,
    StoredMarketplaceSource, entry_dcc_ids, entry_targets, entry_targets_dcc, is_host_neutral_dcc,
    is_shared_dcc_request, package_serves_dcc,
};

#[path = "service_async_io.rs"]
mod service_async_io;
#[path = "service_internals.rs"]
pub(crate) mod service_internals;
use service_async_io::{
    DEFAULT_GIT_TIMEOUT, DEFAULT_MAX_ARCHIVE_BYTES, DEFAULT_MAX_CATALOG_BYTES,
    download_and_extract_zip, fetch_bounded_bytes, install_from_git_command_async,
    resolved_git_commit_async, run_blocking,
};
use service_internals::*;
pub(crate) use service_internals::{
    copy_dir_recursive, promote_single_nested_skill_directory, remove_path, write_atomic,
};
pub use service_internals::{default_sources_disabled, env_sources, path_component};

/// Keep only entries that pass per-entry validation. Display paths use this so
/// one bad entry never hides the rest of a catalog.
fn filter_valid_entries(
    source: &MarketplaceSource,
    entries: Vec<CatalogEntry>,
) -> Vec<CatalogEntry> {
    let mut valid = Vec::with_capacity(entries.len());
    for entry in entries {
        match dcc_mcp_catalog::validate_entry(&entry) {
            Ok(()) => valid.push(entry),
            Err(err) => {
                eprintln!(
                    "warning: skipping invalid marketplace entry from '{}': {err}",
                    source.name
                );
            }
        }
    }
    valid
}

#[derive(Debug, Clone)]
pub struct MarketplaceService {
    /// Root directory for marketplace data (installed packages, state).
    root: PathBuf,
    /// Optional path to the sources.json config file.
    config_path: Option<PathBuf>,
    /// HTTP client for fetching catalog entries and archives.
    client: reqwest::Client,
    /// Maximum compressed archive size accepted for zip installs.
    max_archive_bytes: usize,
    /// Timeout applied to git subprocess installs.
    git_timeout: Duration,
}

impl MarketplaceService {
    /// Create a new service rooted at `root`.
    ///
    /// `root` is typically `~/.dcc-mcp/marketplace`.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            config_path: None,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .expect("reqwest::Client should build with sane defaults"),
            max_archive_bytes: DEFAULT_MAX_ARCHIVE_BYTES,
            git_timeout: DEFAULT_GIT_TIMEOUT,
        }
    }

    /// Set the path to the sources config file (`sources.json`).
    #[must_use]
    pub fn with_config_path(mut self, config_path: PathBuf) -> Self {
        self.config_path = Some(config_path);
        self
    }

    /// Use a custom HTTP client.
    #[must_use]
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    /// Set the maximum compressed archive size accepted for zip installs.
    #[must_use]
    pub fn with_max_archive_bytes(mut self, max_bytes: usize) -> Self {
        self.max_archive_bytes = max_bytes;
        self
    }

    /// Set the timeout applied to git subprocess installs.
    #[must_use]
    pub fn with_git_timeout(mut self, timeout: Duration) -> Self {
        self.git_timeout = timeout;
        self
    }

    /// Return a reference to the marketplace root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Return the installed state file path.
    pub fn installed_state_path(&self) -> PathBuf {
        self.root.join("installed.json")
    }

    // ── source management ─────────────────────────────────────────────────────

    /// Add a source to the persistent config (if a config path is set).
    pub fn add_source(&self, raw_source: &str) -> Result<Vec<MarketplaceSource>, MarketplaceError> {
        let source = normalise_source(raw_source, MarketplaceSourceOrigin::Config);
        let Some(ref config_path) = self.config_path else {
            return self.list_sources();
        };
        let mut config = load_config(config_path)?;
        if !config
            .sources
            .iter()
            .any(|stored| stored.url == source.url || stored.name == source.name)
        {
            config.sources.push(StoredMarketplaceSource {
                name: source.name,
                url: source.url,
            });
            save_config(config_path, &config)?;
        }
        self.list_sources()
    }

    /// List all active sources (builtin + config + env).
    pub fn list_sources(&self) -> Result<Vec<MarketplaceSource>, MarketplaceError> {
        let mut sources = Vec::new();
        if !default_sources_disabled() {
            sources.push(builtin_source());
        }
        sources.extend(self.config_sources()?);
        sources.extend(env_sources());
        Ok(dedupe_sources(sources))
    }

    fn config_sources(&self) -> Result<Vec<MarketplaceSource>, MarketplaceError> {
        let Some(ref config_path) = self.config_path else {
            return Ok(Vec::new());
        };
        Ok(load_config(config_path)?
            .sources
            .into_iter()
            .map(|source| MarketplaceSource {
                name: source.name,
                url: source.url,
                origin: MarketplaceSourceOrigin::Config,
            })
            .collect())
    }

    // ── catalog / search / inspect ───────────────────────────────────────────

    /// Fetch the full catalog from all active sources.
    pub async fn catalog(&self) -> Result<Vec<MarketplaceHit>, MarketplaceError> {
        let sources = self.list_sources_async().await?;
        let mut all_hits = Vec::new();

        for source in &sources {
            let entries = self.load_source_entries(source).await?;
            for entry in entries {
                all_hits.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source: source.clone(),
                    entry,
                });
            }
        }

        // Deduplicate by name (first source wins).
        let mut seen = std::collections::HashSet::new();
        all_hits.retain(|hit| seen.insert(hit.entry.name.clone()));

        Ok(all_hits)
    }

    /// Search the catalog with an optional query and DCC filter.
    pub async fn search(
        &self,
        query: Option<String>,
        dcc: Option<String>,
        explicit_sources: Vec<String>,
        limit: Option<usize>,
        skip_validation: bool,
    ) -> Result<MarketplaceSearchResult, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_validated(&source, !skip_validation)
                .await?;
            for entry in entries {
                if let Some(dcc) = dcc.as_deref()
                    && !entry_targets_dcc(&entry, dcc)
                {
                    continue;
                }
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source: source.clone(),
                    entry,
                });
            }
        }
        // Resolve same-name collisions by catalog trust, not traversal order:
        // the official catalog entry wins regardless of source ordering.
        let mut hits = dedupe_by_trusted_source(collected);

        if let Some(query) = query.as_deref().filter(|query| !query.trim().is_empty()) {
            let entries = hits.iter().map(|hit| hit.entry.clone()).collect::<Vec<_>>();
            let ranked = dcc_mcp_catalog::search_hits(&entries, query);
            hits = ranked
                .into_iter()
                .map(|ranked_hit| hits[ranked_hit.index].clone())
                .collect();
        }
        if let Some(limit) = limit {
            hits.truncate(limit);
        }
        Ok(MarketplaceSearchResult {
            query,
            target: dcc.as_ref().map(|id| CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: id.clone(),
            }),
            dcc,
            count: hits.len(),
            hits,
        })
    }

    pub async fn search_for_target(
        &self,
        query: Option<String>,
        target: CatalogTarget,
        explicit_sources: Vec<String>,
        limit: Option<usize>,
        skip_validation: bool,
    ) -> Result<MarketplaceSearchResult, MarketplaceError> {
        let mut result = self
            .search(query, None, explicit_sources, None, skip_validation)
            .await?;
        result.hits.retain(|hit| {
            entry_targets(&hit.entry)
                .iter()
                .any(|candidate| candidate == &target)
        });
        if let Some(limit) = limit {
            result.hits.truncate(limit);
        }
        result.count = result.hits.len();
        result.target = Some(target);
        Ok(result)
    }

    /// Inspect a specific entry by name.
    pub async fn inspect(
        &self,
        name: String,
        explicit_sources: Vec<String>,
        skip_validation: bool,
    ) -> Result<MarketplaceInspectResult, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_validated(&source, !skip_validation)
                .await?;
            if let Some(entry) = dcc_mcp_catalog::describe(&entries, &name) {
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source: source.clone(),
                    entry,
                });
            }
        }
        let matches = dedupe_by_trusted_source(collected);
        if matches.is_empty() {
            return Err(MarketplaceError::NotFound(name));
        }
        Ok(MarketplaceInspectResult {
            name,
            count: matches.len(),
            matches,
        })
    }

    // ── install / uninstall ──────────────────────────────────────────────────

    pub async fn install(
        &self,
        name: String,
        dcc: Option<String>,
        explicit_sources: Vec<String>,
        force: bool,
        skip_validation: bool,
    ) -> Result<MarketplaceInstallResult, MarketplaceError> {
        let hit = self
            .resolve_install_hit(&name, dcc.as_deref(), explicit_sources, skip_validation)
            .await?;
        ensure_entry_installable(&hit.entry)?;
        let dcc = resolve_install_dcc(&hit.entry, dcc.as_deref())?;
        let install = hit
            .entry
            .install
            .clone()
            .ok_or_else(|| MarketplaceError::MissingInstall(hit.entry.name.clone()))?;
        validate_install_integrity(&install)?;
        let package_name = path_component("package name", &hit.entry.name)?;
        let dcc_root = self.dcc_dir(&dcc);
        let dest = dcc_root.join(&package_name);
        let staging = dcc_root.join(format!(
            ".{package_name}.installing-{}",
            unique_temp_nonce()
        ));

        {
            let dest_c = dest.clone();
            let dcc_root_c = dcc_root.clone();
            let staging_c = staging.clone();
            let package_name_c = package_name.clone();
            let dcc_c = dcc.clone();
            run_blocking(move || {
                if dest_c.exists() && !force {
                    return Err(MarketplaceError::AlreadyInstalled {
                        name: package_name_c,
                        dcc: dcc_c,
                        path: dest_c.display().to_string(),
                    });
                }
                let bundle_dest = bundle_package_dir(&dcc_root_c, &package_name_c);
                if bundle_dest.exists() && !force {
                    return Err(MarketplaceError::AlreadyInstalled {
                        name: package_name_c,
                        dcc: dcc_c,
                        path: bundle_dest.display().to_string(),
                    });
                }
                fs::create_dir_all(&dcc_root_c).map_err(|err| {
                    MarketplaceError::ConfigIo(dcc_root_c.display().to_string(), err)
                })?;
                if staging_c.exists() {
                    remove_path(&staging_c)?;
                }
                Ok(())
            })
            .await?;
        }

        let install_result = match install.install_type.as_str() {
            "git" => self.install_from_git(&install, &staging).await,
            "path" => {
                let install_c = install.clone();
                let staging_c = staging.clone();
                run_blocking(move || install_from_path(&install_c, &staging_c)).await
            }
            "zip" => self.install_from_zip(&install, &staging).await,
            other => return Err(MarketplaceError::UnsupportedInstallType(other.into())),
        };
        if let Err(err) = install_result {
            let staging_c = staging.clone();
            let _ = run_blocking(move || remove_path(&staging_c)).await;
            return Err(err);
        }

        let package_format = hit
            .entry
            .package
            .as_ref()
            .map(|package| package.format)
            .unwrap_or(CatalogPackageFormat::Skill);
        let components = hit
            .entry
            .package
            .as_ref()
            .map(|package| package.components.clone())
            .unwrap_or_default();
        // Resolve the commit before the atomic promote + ledger section: a
        // competing install must never see a promoted destination without the
        // matching ledger entry, and no `await` belongs inside that section.
        let resolved_commit = resolved_git_commit_async(&install, &staging, self.git_timeout).await;

        let mut package = InstalledMarketplacePackage {
            name: package_name.clone(),
            dcc: dcc.clone(),
            target: CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: dcc.clone(),
            },
            components: components.clone(),
            // The handler decides what it promotes (bundle, single skill, or
            // no directory); `path` is replaced with its return value below.
            package_format: Some(package_format),
            version: hit.entry.version.clone(),
            path: dest.display().to_string(),
            source_name: hit.source.name.clone(),
            source_url: hit.source.url.clone(),
            install_type: install.install_type.clone(),
            install_url: install.url.clone(),
            install_ref: install.ref_.clone(),
            resolved_commit: resolved_commit.clone(),
            installed_at_ms: now_ms(),
        };
        let svc = self.clone();
        let staging_c = staging.clone();
        let dcc_root_c = dcc_root.clone();
        let skill_roots = install.skill_roots.clone();
        let pkg_name_c = package_name.clone();
        let dcc_c = dcc.clone();
        // One blocking section owns both locks in a fixed order and performs
        // the promote and the ledger write without yielding in between.
        let (final_path, superseded) = run_blocking(move || {
            let _dest_guard = INSTALL_DEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let _state_guard = INSTALLED_STATE_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let promote = handler_for(package_format)?.install(InstallRequest {
                staging: &staging_c,
                destination: &dest,
                target_root: &dcc_root_c,
                package_name: &pkg_name_c,
                target_id: &dcc_c,
                skill_roots: skill_roots.as_deref(),
                components: &components,
                force,
            });
            if promote.is_err() {
                let _ = remove_path(&staging_c);
            }
            let final_path = promote?;
            package.path = final_path.display().to_string();
            let superseded = svc.superseded_host_installs(&pkg_name_c, &dcc_c);
            svc.upsert_installed_unlocked(package)?;
            Ok((final_path, superseded))
        })
        .await?;

        Ok(MarketplaceInstallResult {
            installed: true,
            name: package_name,
            target: CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: dcc.clone(),
            },
            dcc,
            version: hit.entry.version.clone(),
            path: final_path.display().to_string(),
            skill_search_path: dcc_root.display().to_string(),
            source: hit.source,
            entry: hit.entry,
            install_type: install.install_type.clone(),
            resolved_commit,
            superseded,
            reload_required: true,
            activation: MarketplaceActivation::SkillReload,
        })
    }

    /// Per-host installs that a shared install replaces.
    ///
    /// Entries that used to require `--dcc <host>` leave one copy per host
    /// behind. The shared directory now has higher discovery priority, so the
    /// leftovers no longer win resolution but still cost disk until they are
    /// removed. They are reported, never deleted: removing a working
    /// host-specific copy is the operator's call.
    fn superseded_host_installs(&self, package_name: &str, dcc: &str) -> Vec<String> {
        if !is_host_neutral_dcc(dcc) {
            return Vec::new();
        }
        let Ok(state) = self.load_installed_state() else {
            return Vec::new();
        };
        state
            .packages
            .into_iter()
            .filter(|package| {
                package.name == package_name
                    && !is_host_neutral_dcc(&package.dcc)
                    && Path::new(&package.path).exists()
            })
            .map(|package| package.path)
            .collect()
    }

    /// Install a package for a generic target (`dcc:maya`, `application:excel`,
    /// `game:the-bazaar`, or `web:figma`). CUA profiles are delegated to the
    /// independent `dcc-cua` CLI; Core never parses their profile schema.
    pub async fn install_for_target(
        &self,
        name: String,
        target: CatalogTarget,
        explicit_sources: Vec<String>,
        force: bool,
        skip_validation: bool,
    ) -> Result<MarketplaceInstallResult, MarketplaceError> {
        if target.kind == CatalogTargetKind::Dcc {
            return self
                .install(
                    name,
                    Some(target.id),
                    explicit_sources,
                    force,
                    skip_validation,
                )
                .await;
        }
        let hit = self
            .resolve_install_hit_for_target(&name, &target, explicit_sources, skip_validation)
            .await?;
        ensure_entry_installable(&hit.entry)?;
        let install = hit
            .entry
            .install
            .clone()
            .ok_or_else(|| MarketplaceError::MissingInstall(hit.entry.name.clone()))?;
        validate_install_integrity(&install)?;
        let package = hit.entry.package.as_ref().ok_or_else(|| {
            MarketplaceError::CommandFailed(
                "generic target package requires package metadata".into(),
            )
        })?;
        if package.format != CatalogPackageFormat::CuaProfile {
            return Err(MarketplaceError::CommandFailed(format!(
                "package '{}' uses {:?}; non-DCC targets require cua-profile",
                hit.entry.name, package.format
            )));
        }
        let package_name = path_component("package name", &hit.entry.name)?;
        let target_id = path_component("target id", &target.id)?;
        let target_root = self
            .root
            .join(".targets")
            .join(target.kind.to_string())
            .join(&target_id);
        let staging = target_root.join(format!(
            ".{package_name}.installing-{}",
            unique_temp_nonce()
        ));

        {
            let svc = self.clone();
            let package_name_c = package_name.clone();
            let target_c = target.clone();
            let target_root_c = target_root.clone();
            let staging_c = staging.clone();
            run_blocking(move || {
                if !force
                    && svc
                        .load_installed_state()?
                        .packages
                        .iter()
                        .any(|installed| {
                            installed.name == package_name_c && installed.target == target_c
                        })
                {
                    return Err(MarketplaceError::CommandFailed(format!(
                        "marketplace package '{package_name_c}' is already installed for target '{target_c}'"
                    )));
                }
                fs::create_dir_all(&target_root_c).map_err(|error| {
                    MarketplaceError::ConfigIo(target_root_c.display().to_string(), error)
                })?;
                if staging_c.exists() {
                    remove_path(&staging_c)?;
                }
                Ok(())
            })
            .await?;
        }

        let fetched = match install.install_type.as_str() {
            "git" => self.install_from_git(&install, &staging).await,
            "path" => {
                let install_c = install.clone();
                let staging_c = staging.clone();
                run_blocking(move || install_from_path_component(&install_c, &staging_c)).await
            }
            "zip" => self.install_from_zip(&install, &staging).await,
            other => return Err(MarketplaceError::UnsupportedInstallType(other.into())),
        };
        if let Err(error) = fetched {
            let staging_c = staging.clone();
            let _ = run_blocking(move || remove_path(&staging_c)).await;
            return Err(error);
        }

        let package_format = package.format;
        let components = package.components.clone();
        let installed = InstalledMarketplacePackage {
            name: package_name.clone(),
            dcc: String::new(),
            target: target.clone(),
            components: components.clone(),
            package_format: Some(package_format),
            version: hit.entry.version.clone(),
            path: target_root.join(&package_name).display().to_string(),
            source_name: hit.source.name.clone(),
            source_url: hit.source.url.clone(),
            install_type: install.install_type.clone(),
            install_url: install.url.clone(),
            install_ref: install.ref_.clone(),
            resolved_commit: None,
            installed_at_ms: now_ms(),
        };
        let svc = self.clone();
        let staging_c = staging.clone();
        let destination_c = target_root.join(&package_name);
        let target_root_c = target_root.clone();
        let package_name_c = package_name.clone();
        let target_id_c = target.id.clone();
        let skill_roots = install.skill_roots.clone();
        let (final_path, _) = run_blocking(move || {
            let _dest_guard = INSTALL_DEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let _state_guard = INSTALLED_STATE_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let promote = handler_for(package_format)?.install(InstallRequest {
                staging: &staging_c,
                destination: &destination_c,
                target_root: &target_root_c,
                package_name: &package_name_c,
                target_id: &target_id_c,
                skill_roots: skill_roots.as_deref(),
                components: &components,
                force,
            });
            let _ = remove_path(&staging_c);
            let final_path = promote?;
            svc.upsert_installed_unlocked(installed)?;
            Ok((final_path, ()))
        })
        .await?;
        Ok(MarketplaceInstallResult {
            installed: true,
            name: package_name,
            dcc: String::new(),
            target,
            version: hit.entry.version.clone(),
            path: final_path.display().to_string(),
            skill_search_path: String::new(),
            source: hit.source,
            entry: hit.entry,
            install_type: install.install_type,
            resolved_commit: None,
            superseded: Vec::new(),
            reload_required: false,
            activation: MarketplaceActivation::None,
        })
    }

    pub fn uninstall_for_target(
        &self,
        name: &str,
        target: &CatalogTarget,
    ) -> Result<MarketplaceUninstallResult, MarketplaceError> {
        if target.kind == CatalogTargetKind::Dcc {
            return self.uninstall(name, &target.id);
        }
        let name = path_component("package name", name)?;
        let installed = self
            .load_installed_state()?
            .packages
            .into_iter()
            .find(|package| package.name == name && package.target == *target)
            .ok_or_else(|| MarketplaceError::InstalledPackageNotFound(name.clone()))?;
        let format = installed.package_format.ok_or_else(|| {
            MarketplaceError::CommandFailed("installed package is missing package format".into())
        })?;
        handler_for(format)?.uninstall(UninstallRequest {
            installed_path: Path::new(&installed.path),
            target_root: &self.root,
            components: &installed.components,
        })?;
        let removed_state = self.remove_installed_target(&name, target)?;
        Ok(MarketplaceUninstallResult {
            uninstalled: true,
            name,
            dcc: String::new(),
            target: target.clone(),
            path: installed.path,
            removed_state,
            removed_files: false,
            reload_required: false,
            activation: MarketplaceActivation::None,
        })
    }

    pub fn uninstall(
        &self,
        name: &str,
        dcc: &str,
    ) -> Result<MarketplaceUninstallResult, MarketplaceError> {
        let name = path_component("package name", name)?;
        let packages = self.load_installed_state()?.packages;
        // A host-specific copy is the one the requested host actually loads, so
        // it is removed in preference to a shared copy of the same package.
        let installed = packages
            .iter()
            .find(|package| package.name == name && package.dcc.eq_ignore_ascii_case(dcc))
            .or_else(|| {
                packages
                    .iter()
                    .find(|package| package.name == name && package_serves_dcc(package, dcc))
            })
            .cloned();
        // Removal must run against the directory the package really lives in: a
        // shared install sits under `any`, not under the requested host.
        let installed_dcc = installed
            .as_ref()
            .map_or_else(|| dcc.to_string(), |package| package.dcc.clone());
        let dcc_root = self.dcc_dir(&installed_dcc);
        let dest = installed
            .as_ref()
            .map(|package| PathBuf::from(&package.path))
            .unwrap_or_else(|| dcc_root.join(&name));
        let removed_files = if dest.exists() {
            let format = installed
                .as_ref()
                .and_then(|package| package.package_format)
                .unwrap_or(CatalogPackageFormat::Skill);
            let components = installed
                .as_ref()
                .map(|package| package.components.as_slice())
                .unwrap_or_default();
            handler_for(format)?.uninstall(UninstallRequest {
                installed_path: &dest,
                target_root: &dcc_root,
                components,
            })?;
            true
        } else {
            false
        };
        let removed_state = self.remove_installed(&name, &installed_dcc)?;
        Ok(MarketplaceUninstallResult {
            uninstalled: removed_files || removed_state,
            name,
            dcc: installed_dcc.clone(),
            target: CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: installed_dcc,
            },
            path: dest.display().to_string(),
            removed_state,
            removed_files,
            reload_required: removed_files || removed_state,
            activation: MarketplaceActivation::SkillReload,
        })
    }

    /// Resolve an installed package's DCC so callers do not need to repeat it.
    pub fn resolve_installed_dcc(
        &self,
        name: &str,
        requested_dcc: Option<&str>,
    ) -> Result<String, MarketplaceError> {
        let name = path_component("package name", name)?;
        if let Some(dcc) = requested_dcc {
            return Ok(path_component("DCC name", dcc)?.to_lowercase());
        }

        let mut dccs = self
            .load_installed_state()?
            .packages
            .into_iter()
            .filter(|package| package.name == name)
            .map(|package| package.dcc.to_lowercase())
            .collect::<Vec<_>>();
        dccs.sort();
        dccs.dedup();
        match dccs.as_slice() {
            [dcc] => Ok(dcc.clone()),
            [] => Err(MarketplaceError::InstalledPackageNotFound(name)),
            _ => Err(MarketplaceError::AmbiguousInstalledDcc {
                name,
                supported: dccs.to_vec(),
            }),
        }
    }

    pub fn resolve_installed_target(
        &self,
        name: &str,
        requested_target: Option<&CatalogTarget>,
    ) -> Result<CatalogTarget, MarketplaceError> {
        let name = path_component("package name", name)?;
        if let Some(target) = requested_target {
            return Ok(target.clone());
        }
        let mut targets = self
            .load_installed_state()?
            .packages
            .into_iter()
            .filter(|package| package.name == name)
            .map(|package| package.target)
            .collect::<Vec<_>>();
        targets.sort_by_key(ToString::to_string);
        targets.dedup();
        match targets.as_slice() {
            [target] => Ok(target.clone()),
            [] => Err(MarketplaceError::InstalledPackageNotFound(name)),
            _ => Err(MarketplaceError::CommandFailed(format!(
                "installed package '{name}' targets multiple applications; pass --target"
            ))),
        }
    }

    // ── installed state ──────────────────────────────────────────────────────

    pub fn list_installed(
        &self,
        dcc: Option<&str>,
    ) -> Result<MarketplaceInstalledList, MarketplaceError> {
        let mut packages = self.load_installed_state()?.packages;
        // Shared installs are visible to every host, so a host filter keeps
        // them instead of hiding the package the host actually loads.
        if let Some(dcc) = dcc {
            packages.retain(|package| package_serves_dcc(package, dcc));
        }
        Ok(MarketplaceInstalledList {
            dcc: dcc.map(String::from),
            target: dcc.map(|id| CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: id.to_string(),
            }),
            count: packages.len(),
            packages,
        })
    }

    pub fn list_installed_for_target(
        &self,
        target: Option<&CatalogTarget>,
    ) -> Result<MarketplaceInstalledList, MarketplaceError> {
        let mut packages = self.load_installed_state()?.packages;
        if let Some(target) = target {
            packages.retain(|package| match target.kind {
                CatalogTargetKind::Dcc => package_serves_dcc(package, &target.id),
                _ => package.target == *target,
            });
        }
        Ok(MarketplaceInstalledList {
            dcc: None,
            target: target.cloned(),
            count: packages.len(),
            packages,
        })
    }

    // ── outdated / update ────────────────────────────────────────────────────

    pub async fn outdated(
        &self,
        dcc: Option<&str>,
        names: Vec<String>,
    ) -> Result<MarketplaceOutdatedList, MarketplaceError> {
        let svc = self.clone();
        let dcc_owned = dcc.map(str::to_string);
        let (packages, sources) = run_blocking(move || {
            let packages = svc.list_installed(dcc_owned.as_deref())?.packages;
            let sources = svc.list_sources()?;
            Ok((packages, sources))
        })
        .await?;
        let filtered: Vec<InstalledMarketplacePackage> = if names.is_empty() {
            packages
        } else {
            packages
                .into_iter()
                .filter(|p| names.iter().any(|n| n == &p.name))
                .collect()
        };
        let mut catalogs_by_url = HashMap::new();
        for pkg in &filtered {
            if catalogs_by_url.contains_key(&pkg.source_url) {
                continue;
            }
            let source = sources
                .iter()
                .find(|source| source.url == pkg.source_url)
                .cloned()
                .unwrap_or_else(|| MarketplaceSource {
                    name: pkg.source_name.clone(),
                    url: pkg.source_url.clone(),
                    origin: MarketplaceSourceOrigin::Explicit,
                });
            // Update/outdated selection must not depend on optional display
            // metadata: an unrelated malformed notes entry in the same catalog
            // must not block updating a previously accepted package. Keep the
            // existing unvalidated loader for selection decisions.
            let entries = self.load_source_entries(&source).await?;
            catalogs_by_url.insert(pkg.source_url.clone(), entries);
        }
        let mut outdated = Vec::new();
        for pkg in filtered {
            let entry = catalogs_by_url
                .get(&pkg.source_url)
                .and_then(|entries| dcc_mcp_catalog::describe(entries, &pkg.name));
            let (is_outdated, latest_commit) = is_entry_outdated(entry.as_ref(), &pkg);
            if is_outdated && let Some(entry) = entry {
                let latest_install = entry.install.as_ref();
                // Build the detail view before moving fields out of entry/pkg.
                let detail = detail_view_unchecked_notes(&entry, &pkg.source_name, &pkg.source_url);
                outdated.push(OutdatedMarketplacePackage {
                    name: pkg.name,
                    dcc: pkg.dcc,
                    installed_version: pkg.version,
                    latest_version: entry.version,
                    source_name: pkg.source_name,
                    source_url: pkg.source_url,
                    install_type: latest_install
                        .map(|i| i.install_type.clone())
                        .unwrap_or(pkg.install_type),
                    install_url: latest_install
                        .and_then(|i| i.url.clone())
                        .or(pkg.install_url),
                    install_ref: latest_install
                        .and_then(|i| i.ref_.clone())
                        .or(pkg.install_ref),
                    detail: Some(detail),
                    installed_commit: pkg.resolved_commit,
                    latest_commit,
                    path: pkg.path,
                });
            }
        }
        Ok(MarketplaceOutdatedList {
            dcc: dcc.map(String::from),
            count: outdated.len(),
            packages: outdated,
        })
    }

    pub async fn update(
        &self,
        name: Option<String>,
        all: bool,
        dcc: Option<String>,
    ) -> Result<Vec<MarketplaceUpdateResult>, MarketplaceError> {
        let outdated = self
            .outdated(dcc.as_deref(), name.into_iter().collect())
            .await?;
        if outdated.packages.is_empty() {
            return Ok(Vec::new());
        }
        if !all && outdated.packages.len() > 1 {
            return Err(MarketplaceError::CommandFailed(format!(
                "{} packages are outdated; use --all to update all, or specify a name.",
                outdated.packages.len()
            )));
        }

        let mut results = Vec::new();
        for pkg in outdated.packages {
            let dest = PathBuf::from(&pkg.path);
            let previous_version = pkg.installed_version.clone();
            let previous_commit = pkg.installed_commit.clone();

            let update_result = match pkg.install_type.as_str() {
                "git" => self.update_git_package(&pkg, &dest).await,
                _ => self
                    .install(
                        pkg.name.clone(),
                        Some(pkg.dcc.clone()),
                        vec![pkg.source_url.clone()],
                        true,
                        false,
                    )
                    .await
                    .map(|result| MarketplaceUpdateResult {
                        updated: true,
                        name: pkg.name.clone(),
                        dcc: pkg.dcc.clone(),
                        previous_version,
                        new_version: result.version,
                        previous_commit,
                        new_commit: result.resolved_commit,
                        path: result.path,
                        install_type: result.install_type,
                        source_name: pkg.source_name.clone(),
                        source_url: pkg.source_url.clone(),
                        reload_required: true,
                    }),
            }?;

            if let Some(ref vs) = update_result.new_version {
                let svc = self.clone();
                let updated_pkg = InstalledMarketplacePackage {
                    name: update_result.name.clone(),
                    dcc: update_result.dcc.clone(),
                    target: CatalogTarget {
                        kind: CatalogTargetKind::Dcc,
                        id: update_result.dcc.clone(),
                    },
                    components: Vec::new(),
                    package_format: None,
                    version: Some(vs.clone()),
                    path: update_result.path.clone(),
                    source_name: update_result.source_name.clone(),
                    source_url: update_result.source_url.clone(),
                    install_type: update_result.install_type.clone(),
                    install_url: pkg.install_url.clone(),
                    install_ref: pkg.install_ref.clone(),
                    resolved_commit: update_result.new_commit.clone(),
                    installed_at_ms: now_ms(),
                };
                run_blocking(move || svc.upsert_installed(updated_pkg)).await?;
            }
            results.push(update_result);
        }
        Ok(results)
    }

    // ── add-repo (direct GitHub install) ──────────────────────────────────────

    /// List SKILL.md entries from a GitHub repo without installing.
    pub fn list_repo_skills(&self, repo_ref: &str) -> Result<RepoSkillList, MarketplaceError> {
        crate::add_repo::list_repo_skills(repo_ref)
    }

    /// Legacy direct-install entry point retained to fail closed without a commit.
    pub fn add_repo(
        &self,
        repo_ref: &str,
        dcc: Option<&str>,
        force: bool,
    ) -> Result<RepoInstallResult, MarketplaceError> {
        crate::add_repo::install_from_repo(repo_ref, dcc, force, &self.root)
    }

    /// Install a Skill or Agent Plugin from an immutable repository commit.
    pub fn add_repo_at_commit(
        &self,
        repo_ref: &str,
        commit: &str,
        dcc: Option<&str>,
        force: bool,
    ) -> Result<RepoInstallResult, MarketplaceError> {
        crate::add_repo::install_from_repo_at_commit(repo_ref, commit, dcc, force, &self.root)
    }

    // ── internal helpers ─────────────────────────────────────────────────────

    fn dcc_dir(&self, dcc: &str) -> PathBuf {
        self.root.join(dcc.to_lowercase())
    }

    async fn load_source_entries(
        &self,
        source: &MarketplaceSource,
    ) -> Result<Vec<CatalogEntry>, MarketplaceError> {
        let text = if source.url.starts_with("http://") || source.url.starts_with("https://") {
            let bytes =
                fetch_bounded_bytes(&self.client, &source.url, DEFAULT_MAX_CATALOG_BYTES).await?;
            if source.url == OFFICIAL_MARKETPLACE_SOURCE {
                let bundle_bytes = fetch_bounded_bytes(
                    &self.client,
                    OFFICIAL_MARKETPLACE_ATTESTATION,
                    DEFAULT_MAX_CATALOG_BYTES,
                )
                .await?;
                let bundle = String::from_utf8(bundle_bytes).map_err(|error| {
                    dcc_mcp_catalog::CatalogError::Parse(format!(
                        "attestation bundle is not valid UTF-8: {error}"
                    ))
                })?;
                dcc_mcp_attestation::verify_attested_bytes(
                    &bytes,
                    &bundle,
                    &dcc_mcp_attestation::GitHubAttestationPolicy::official_marketplace(),
                )?;
            }
            String::from_utf8(bytes).map_err(|error| {
                dcc_mcp_catalog::CatalogError::Parse(format!("catalog is not valid UTF-8: {error}"))
            })?
        } else {
            let path = source
                .url
                .strip_prefix("file://")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(&source.url));
            tokio::fs::read_to_string(&path)
                .await
                .map_err(|err| MarketplaceError::Read(path.display().to_string(), err))?
        };
        dcc_mcp_catalog::load_from_str(&text).map_err(Into::into)
    }

    /// Same as [`load_source_entries`] but validates entries against the
    /// marketplace-v1 JSON Schema. When `validate` is true, invalid entries
    /// cause a hard error. When false, invalid entries are silently filtered out.
    ///
    /// This is for catalog/display paths. Install and update use
    /// [`Self::load_source_entries_for_operation`] so an unrelated entry with
    /// invalid optional display metadata cannot block an otherwise valid
    /// operation.
    async fn load_source_entries_validated(
        &self,
        source: &MarketplaceSource,
        validate: bool,
    ) -> Result<Vec<CatalogEntry>, MarketplaceError> {
        let entries = self.load_source_entries(source).await?;
        if validate {
            dcc_mcp_catalog::validate_catalog_entries(&entries)?;
            Ok(entries)
        } else {
            Ok(filter_valid_entries(source, entries))
        }
    }

    /// Load entries for an install or update candidate.
    ///
    /// Only the named entry is kept; host/target filtering stays in the
    /// resolver so its existing `DccMismatch` diagnostics are preserved.
    /// Unrelated entries (including ones with invalid optional `releaseNotes`)
    /// never affect operation eligibility. The selected entry is validated
    /// with [`Self::validate_operation_entry`] before any files change.
    async fn load_source_entries_for_operation(
        &self,
        source: &MarketplaceSource,
        name: &str,
    ) -> Result<Vec<CatalogEntry>, MarketplaceError> {
        let entries = self.load_source_entries(source).await?;
        Ok(entries
            .into_iter()
            .filter(|entry| entry.name == name)
            .collect())
    }

    /// Validate only the candidate an operation will actually install.
    fn validate_operation_entry(entry: &CatalogEntry) -> Result<(), MarketplaceError> {
        dcc_mcp_catalog::validate_entry(entry).map_err(Into::into)
    }

    async fn resolve_install_hit(
        &self,
        name: &str,
        dcc: Option<&str>,
        explicit_sources: Vec<String>,
        skip_validation: bool,
    ) -> Result<MarketplaceHit, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        // A name that matched but failed the host filter is a better answer than
        // "not found": keep searching later sources, but surface the host
        // mismatch (never `NotFound`) when no source has a matching host.
        let mut dcc_mismatch: Option<MarketplaceError> = None;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_for_operation(&source, name)
                .await?;
            if let Some(entry) = dcc_mcp_catalog::describe(&entries, name) {
                // `any`/`all` request the shared landing spot, which is
                // host-agnostic by definition, so they never fail a host
                // filter. Updates rely on this: the ledger stores the shared
                // install under `any`, not under the host the user runs.
                if let Some(dcc) = dcc
                    && !is_shared_dcc_request(dcc)
                    && !entry_targets_dcc(&entry, dcc)
                {
                    if dcc_mismatch.is_none() {
                        dcc_mismatch = Some(MarketplaceError::DccMismatch {
                            name: entry.name.clone(),
                            dcc: dcc.to_string(),
                            supported: entry_dcc_ids(&entry),
                        });
                    }
                    continue;
                }
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source,
                    entry,
                });
            }
        }
        // Apply the same source-trust preference as search/inspect so the
        // entry the user sees in a search result is the one that gets installed.
        // An explicit single-source query still selects exactly that source.
        let mut matches = dedupe_by_trusted_source(collected);
        let Some(hit) = matches.drain(..).next() else {
            return Err(
                dcc_mismatch.unwrap_or_else(|| MarketplaceError::NotFound(name.to_string()))
            );
        };
        if !skip_validation {
            Self::validate_operation_entry(&hit.entry)?;
        }
        Ok(hit)
    }

    async fn resolve_install_hit_for_target(
        &self,
        name: &str,
        target: &CatalogTarget,
        explicit_sources: Vec<String>,
        skip_validation: bool,
    ) -> Result<MarketplaceHit, MarketplaceError> {
        let sources = self.sources_for_query(explicit_sources).await?;
        let mut collected: Vec<MarketplaceHit> = Vec::new();
        for source in sources {
            let entries = self
                .load_source_entries_for_operation(&source, name)
                .await?;
            if let Some(entry) = dcc_mcp_catalog::describe(&entries, name)
                && entry_targets(&entry)
                    .iter()
                    .any(|candidate| candidate == target)
            {
                collected.push(MarketplaceHit {
                    detail: Some(detail_view_unchecked_notes(
                        &entry,
                        &source.name,
                        &source.url,
                    )),
                    source,
                    entry,
                });
            }
        }
        let mut matches = dedupe_by_trusted_source(collected);
        if let Some(hit) = matches.drain(..).next() {
            if !skip_validation {
                Self::validate_operation_entry(&hit.entry)?;
            }
            return Ok(hit);
        }
        Err(MarketplaceError::NotFound(name.to_string()))
    }

    async fn list_sources_async(&self) -> Result<Vec<MarketplaceSource>, MarketplaceError> {
        let svc = self.clone();
        run_blocking(move || svc.list_sources()).await
    }

    async fn sources_for_query(
        &self,
        explicit_sources: Vec<String>,
    ) -> Result<Vec<MarketplaceSource>, MarketplaceError> {
        if explicit_sources.is_empty() {
            return self.list_sources_async().await;
        }
        Ok(dedupe_sources(
            explicit_sources
                .iter()
                .map(|s| normalise_source(s, MarketplaceSourceOrigin::Explicit))
                .collect(),
        ))
    }

    async fn install_from_zip(
        &self,
        install: &CatalogInstall,
        dest: &Path,
    ) -> Result<(), MarketplaceError> {
        download_and_extract_zip(&self.client, install, dest, self.max_archive_bytes).await
    }

    async fn install_from_git(
        &self,
        install: &CatalogInstall,
        dest: &Path,
    ) -> Result<(), MarketplaceError> {
        install_from_git_command_async(install, dest, self.git_timeout).await
    }

    async fn find_latest_entry_for_package(
        &self,
        sources: &[MarketplaceSource],
        pkg: &InstalledMarketplacePackage,
    ) -> Result<Option<CatalogEntry>, MarketplaceError> {
        for source in sources {
            if source.url == pkg.source_url {
                let entries = self.load_source_entries(source).await?;
                if let Some(entry) = dcc_mcp_catalog::describe(&entries, &pkg.name) {
                    return Ok(Some(entry));
                }
            }
        }
        let temp_source = MarketplaceSource {
            name: pkg.source_name.clone(),
            url: pkg.source_url.clone(),
            origin: MarketplaceSourceOrigin::Explicit,
        };
        let entries = self.load_source_entries(&temp_source).await?;
        Ok(dcc_mcp_catalog::describe(&entries, &pkg.name))
    }

    async fn update_git_package(
        &self,
        pkg: &OutdatedMarketplacePackage,
        _dest: &Path,
    ) -> Result<MarketplaceUpdateResult, MarketplaceError> {
        let sources = self.list_sources_async().await?;
        let latest_entry = self
            .find_latest_entry_for_package(
                &sources,
                &InstalledMarketplacePackage {
                    name: pkg.name.clone(),
                    dcc: pkg.dcc.clone(),
                    target: CatalogTarget {
                        kind: CatalogTargetKind::Dcc,
                        id: pkg.dcc.clone(),
                    },
                    components: Vec::new(),
                    package_format: None,
                    version: pkg.installed_version.clone(),
                    path: pkg.path.clone(),
                    source_name: pkg.source_name.clone(),
                    source_url: pkg.source_url.clone(),
                    install_type: pkg.install_type.clone(),
                    install_url: pkg.install_url.clone(),
                    install_ref: pkg.install_ref.clone(),
                    resolved_commit: pkg.installed_commit.clone(),
                    installed_at_ms: 0,
                },
            )
            .await?;
        if let Some(entry) = latest_entry.as_ref() {
            ensure_entry_installable(entry)?;
        }

        let result = self
            .install(
                pkg.name.clone(),
                Some(pkg.dcc.clone()),
                vec![pkg.source_url.clone()],
                true,
                false,
            )
            .await?;
        Ok(MarketplaceUpdateResult {
            updated: true,
            name: pkg.name.clone(),
            dcc: pkg.dcc.clone(),
            previous_version: pkg.installed_version.clone(),
            new_version: result.version,
            previous_commit: pkg.installed_commit.clone(),
            new_commit: result.resolved_commit,
            path: result.path,
            install_type: result.install_type,
            source_name: pkg.source_name.clone(),
            source_url: pkg.source_url.clone(),
            reload_required: true,
        })
    }

    // ── installed state persistence ──────────────────────────────────────────

    fn load_installed_state(&self) -> Result<MarketplaceInstalledState, MarketplaceError> {
        let path = self.installed_state_path();
        if !path.exists() {
            return Ok(MarketplaceInstalledState::default());
        }
        let text = fs::read_to_string(&path)
            .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))?;
        serde_json::from_str(&text)
            .map_err(|err| MarketplaceError::ConfigParse(path.display().to_string(), err))
    }

    fn save_installed_state(
        &self,
        state: &MarketplaceInstalledState,
    ) -> Result<(), MarketplaceError> {
        let path = self.installed_state_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
        }
        let text = serde_json::to_string_pretty(state)
            .expect("MarketplaceInstalledState serialization should not fail");
        write_atomic(&path, &text)
    }

    fn upsert_installed(
        &self,
        package: InstalledMarketplacePackage,
    ) -> Result<(), MarketplaceError> {
        let _guard = INSTALLED_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.upsert_installed_unlocked(package)
    }

    /// Ledger write for callers that already hold `INSTALLED_STATE_LOCK`.
    ///
    /// Install paths take this lock together with `INSTALL_DEST_LOCK` for the
    /// whole promote-then-record sequence so a competing install can never
    /// observe a promoted destination without its ledger entry (or vice versa).
    fn upsert_installed_unlocked(
        &self,
        package: InstalledMarketplacePackage,
    ) -> Result<(), MarketplaceError> {
        let mut state = self.load_installed_state()?;
        state.packages.retain(|existing| {
            !(existing.name == package.name && existing.target == package.target)
        });
        state.packages.push(package);
        state.packages.sort_by(|a, b| {
            a.target
                .to_string()
                .cmp(&b.target.to_string())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.path.cmp(&b.path))
        });
        self.save_installed_state(&state)
    }

    fn remove_installed(&self, name: &str, dcc: &str) -> Result<bool, MarketplaceError> {
        let _guard = INSTALLED_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut state = self.load_installed_state()?;
        let before = state.packages.len();
        state
            .packages
            .retain(|package| !(package.name == name && package.dcc.eq_ignore_ascii_case(dcc)));
        let changed = state.packages.len() != before;
        if changed {
            self.save_installed_state(&state)?;
        }
        Ok(changed)
    }

    fn remove_installed_target(
        &self,
        name: &str,
        target: &CatalogTarget,
    ) -> Result<bool, MarketplaceError> {
        let _guard = INSTALLED_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut state = self.load_installed_state()?;
        let before = state.packages.len();
        state
            .packages
            .retain(|package| !(package.name == name && package.target == *target));
        let changed = state.packages.len() != before;
        if changed {
            self.save_installed_state(&state)?;
        }
        Ok(changed)
    }
}

fn install_from_path_component(
    install: &CatalogInstall,
    destination: &Path,
) -> Result<(), MarketplaceError> {
    let source = install
        .url
        .as_deref()
        .ok_or_else(|| MarketplaceError::MissingInstall("path.url".into()))?;
    let source = source
        .strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(source));
    if !source.is_dir() {
        return Err(MarketplaceError::Read(
            source.display().to_string(),
            std::io::Error::new(std::io::ErrorKind::NotFound, "package directory not found"),
        ));
    }
    copy_dir_recursive(&source, destination)
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "service_tests.rs"]
mod service_tests;

#[cfg(test)]
#[path = "service_inline_tests.rs"]
mod inline_tests;

#[cfg(test)]
#[path = "service_regression_tests.rs"]
mod regression_tests;
