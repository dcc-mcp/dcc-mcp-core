//! Shared marketplace domain layer — PIP-626.
//!
//! This crate is the canonical marketplace implementation used by the CLI,
//! the Gateway admin panel, and any future marketplace bridge.
//!
//! It provides:
//! - Domain types ([`MarketplaceSource`], [`MarketplaceInstallResult`], …)
//! - Source resolution ([`normalise_source`], [`builtin_source`])
//! - The [`MarketplaceService`] for catalog fetch, install/uninstall,
//!   installed state persistence, source management, outdated/update,
//!   and integrity verification (zip + SHA-256).
//! - A unified [`MarketplaceError`] covering all known failure modes.

pub mod add_repo;
pub(crate) mod bundle;
pub mod error;
pub(crate) mod handler;
pub mod official_catalog;
pub mod package;
pub mod path;
pub(crate) mod plugin;
pub mod provenance;
pub mod service;
pub mod source;
pub mod types;

pub(crate) fn git_command() -> std::process::Command {
    let mut command = std::process::Command::new("git");
    hide_command_window(&mut command);
    command
}

pub(crate) fn async_git_command() -> tokio::process::Command {
    let mut command = tokio::process::Command::from(git_command());
    command.kill_on_drop(true);
    command.env("GIT_TERMINAL_PROMPT", "0");
    command
}

#[cfg(windows)]
fn hide_command_window(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_command_window(_: &mut std::process::Command) {}

// Re-export the public API for convenience.
pub use add_repo::{
    install_from_repo, install_from_repo_at_commit, list_repo_skills, parse_repo_ref,
};
pub use error::MarketplaceError;
pub use official_catalog::{
    OfficialCatalogError, VerifiedOfficialCatalog, fetch_official_catalog, verify_official_catalog,
};
pub use package::{
    MarketplacePackOptions, MarketplacePackResult, MarketplacePublishOptions,
    MarketplacePublishResult, pack_marketplace_package, publish_marketplace_package,
};
pub use path::{default_config_path, home_dir, marketplace_root, marketplace_root_or_default};
pub use provenance::{
    CandidateIdentity, MarketplaceDetailView, MaturityHint, ProvenanceBasis, PublisherKind,
    PublisherProvenance, ReleaseNotesView, classify_publisher, dedupe_by_trusted_source,
    detail_view, detail_view_for_source, detail_view_unchecked_notes, is_trusted_catalog_source,
    maturity_hint, release_notes_view,
};
pub use service::{MarketplaceService, default_sources_disabled, env_sources, path_component};
pub use source::{builtin_source, dedupe_sources, normalise_source, resolve_catalog_asset_url};
pub use types::{
    HOST_NEUTRAL_DCC, InstalledMarketplacePackage, MarketplaceActivation, MarketplaceHit,
    MarketplaceInspectResult, MarketplaceInstallResult, MarketplaceInstalledList,
    MarketplaceInstalledState, MarketplaceOutdatedList, MarketplaceSearchResult, MarketplaceSource,
    MarketplaceSourceConfig, MarketplaceSourceOrigin, MarketplaceTargetParseError,
    MarketplaceUninstallResult, MarketplaceUpdateResult, OFFICIAL_MARKETPLACE_ATTESTATION,
    OFFICIAL_MARKETPLACE_SOURCE, OutdatedMarketplacePackage, RepoInstallResult, RepoSkillInfo,
    RepoSkillList, StoredMarketplaceSource, entry_targets, entry_targets_dcc, is_host_neutral_dcc,
    is_shared_dcc_request, package_serves_dcc, parse_target,
};
