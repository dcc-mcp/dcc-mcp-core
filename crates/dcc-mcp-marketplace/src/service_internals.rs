//! Internal helpers for [`super::MarketplaceService`] — atomic writes, source
//! resolution, git/zip install backends, filesystem utilities, and integrity
//! verification.  These are free functions shared across the service impl,
//! `bundle`, and `add_repo`.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_mcp_catalog::{self, CatalogEntry, CatalogInstall, CatalogTargetKind};
use semver::Version;
use sha2::{Digest, Sha256};

use crate::add_repo::collect_skill_dirs;
use crate::error::MarketplaceError;
use crate::git_command;
use crate::source::normalise_source;
use crate::types::{
    HOST_NEUTRAL_DCC, InstalledMarketplacePackage, MarketplaceSource, MarketplaceSourceConfig,
    MarketplaceSourceOrigin, entry_dcc_ids, entry_targets, entry_targets_dcc, is_host_neutral_dcc,
    is_shared_dcc_request,
};

/// Keep only entries that pass per-entry validation. Display paths use this so
/// one bad entry never hides the rest of a catalog.
pub(crate) fn filter_valid_entries(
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

pub const ENV_MARKETPLACE_SOURCES: &str = "DCC_MCP_MARKETPLACE_SOURCES";
pub const ENV_MARKETPLACE_NO_DEFAULT_SOURCES: &str = "DCC_MCP_MARKETPLACE_NO_DEFAULT_SOURCES";

// ── free functions ────────────────────────────────────────────────────────────

/// Serialises all marketplace file writes so concurrent callers (two
/// `save_config()` or two `save_installed_state()`) never share the same
/// temp file.  A `static Mutex` is fine here because the critical section
/// is disk I/O — tens of ms, not nanoseconds.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Serialises read-modify-write updates to `installed.json` so concurrent
/// `install()` / `uninstall()` tasks never drop each other's entries.
pub(crate) static INSTALLED_STATE_LOCK: Mutex<()> = Mutex::new(());

/// Serialises destination directory replacement in `handler.install()` so
/// concurrent `force=true` installs of the same package never race between
/// `remove_path(dest)` and `fs::rename(staging, dest)`.
pub(crate) static INSTALL_DEST_LOCK: Mutex<()> = Mutex::new(());

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Generate a collision-free suffix for temporary staging/promotion directories.
pub(crate) fn unique_temp_nonce() -> String {
    format!(
        "{}-{}-{}",
        now_ms(),
        std::process::id(),
        TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// Atomic write — write to a temp file, sync, then rename into place.
///
/// Same pattern as `FileRegistry::write_atomic` in `dcc-mcp-transport`.
/// Callers are serialised by [`WRITE_LOCK`] so same-target-path writes
/// cannot clobber one another.
pub fn write_atomic(path: &Path, content: &str) -> Result<(), MarketplaceError> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let temp_path = dir.join(format!(".tmp.{pid}.marketplace.json"));

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temp_path)
        .map_err(|err| {
            let _ = fs::remove_file(&temp_path);
            MarketplaceError::ConfigIo(temp_path.display().to_string(), err)
        })?;

    if let Err(err) = std::io::Write::write_all(&mut file, content.as_bytes()) {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(MarketplaceError::ConfigIo(
            temp_path.display().to_string(),
            err,
        ));
    }

    if let Err(err) = file.sync_data() {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(MarketplaceError::ConfigIo(
            temp_path.display().to_string(),
            err,
        ));
    }
    drop(file);

    const MAX_ATTEMPTS: u32 = 8;
    const BACKOFF_MS: u64 = 10;
    for attempt in 0..MAX_ATTEMPTS {
        match fs::rename(&temp_path, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                std::thread::sleep(std::time::Duration::from_millis(
                    BACKOFF_MS * (attempt as u64 + 1),
                ));
                if attempt == MAX_ATTEMPTS - 1 {
                    let _ = fs::remove_file(&temp_path);
                    return Err(MarketplaceError::ConfigIo(path.display().to_string(), e));
                }
            }
        }
    }
    unreachable!()
}

/// Check whether the `DCC_MCP_MARKETPLACE_NO_DEFAULT_SOURCES` env var is set.
pub fn default_sources_disabled() -> bool {
    std::env::var(ENV_MARKETPLACE_NO_DEFAULT_SOURCES)
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

/// Parse sources from the `DCC_MCP_MARKETPLACE_SOURCES` env var (comma-separated).
pub fn env_sources() -> Vec<MarketplaceSource> {
    let Ok(value) = std::env::var(ENV_MARKETPLACE_SOURCES) else {
        return Vec::new();
    };
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| normalise_source(s, MarketplaceSourceOrigin::Env))
        .collect()
}

/// Validate a path component for safe filesystem use.
pub fn path_component(kind: &str, value: &str) -> Result<String, MarketplaceError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(MarketplaceError::InvalidPathComponent {
            kind: kind.to_string(),
            value: value.to_string(),
        });
    }
    Ok(trimmed.to_string())
}

pub fn load_config(path: &Path) -> Result<MarketplaceSourceConfig, MarketplaceError> {
    if !path.exists() {
        return Ok(MarketplaceSourceConfig::default());
    }
    let text = fs::read_to_string(path)
        .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))?;
    serde_json::from_str(&text)
        .map_err(|err| MarketplaceError::ConfigParse(path.display().to_string(), err))
}

pub fn save_config(path: &Path, config: &MarketplaceSourceConfig) -> Result<(), MarketplaceError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
    }
    let text = serde_json::to_string_pretty(config)
        .expect("MarketplaceSourceConfig serialization should not fail");
    write_atomic(path, &text)
}

/// Resolve the DCC directory an entry is installed into.
///
/// Resolution rules:
///
/// - An explicit `--dcc <host>` selects the entry when it targets that host.
///   Host-neutral and multi-host entries still use the shared landing spot.
///   `"any"` and `"all"` request that same shared host-neutral location.
/// - An entry declaring exactly one host resolves to it, with or without
///   `--dcc`. That includes the host-neutral `"any"`: the entry already says
///   it is not tied to a specific host, so it installs into the shared
///   directory instead of demanding a host name the catalog never advertised.
/// - An entry declaring several hosts installs **once** into the shared
///   directory. Every declared host already lists that directory in its skill
///   search path, so one copy serves all of them; requiring `--dcc` here only
///   produced N byte-identical copies of one tree.
/// - `--dcc any|all` on an entry that declares a single concrete host is a
///   mismatch: the entry is host-specific, so it still lands in its own host
///   directory. Every rejection lists the hosts the entry supports.
/// - A host id the catalog declares under that exact name wins over the
///   `any`/`all` alias: the catalog owns its host ids, so a host genuinely
///   called `all` stays installable under its own name.
pub fn resolve_install_dcc(
    entry: &CatalogEntry,
    requested: Option<&str>,
) -> Result<String, MarketplaceError> {
    let dccs = entry_dcc_ids(entry);
    for dcc in &dccs {
        path_component("DCC name", dcc)?;
    }

    if let Some(dcc) = requested {
        let dcc_name = path_component("DCC name", dcc)?.to_lowercase();
        if let Some(shared) = shared_install_dcc(&dccs)
            && (dccs.contains(&dcc_name)
                || is_shared_dcc_request(&dcc_name)
                || entry_targets_dcc(entry, &dcc_name))
        {
            return Ok(shared);
        }
        if dccs.contains(&dcc_name) {
            return Ok(dcc_name);
        }
        if is_shared_dcc_request(&dcc_name) {
            return shared_install_dcc(&dccs).ok_or_else(|| MarketplaceError::DccMismatch {
                name: entry.name.clone(),
                dcc: dcc.to_string(),
                supported: dccs,
            });
        }
        if entry_targets_dcc(entry, &dcc_name) {
            return Ok(dcc_name);
        }
        return Err(MarketplaceError::DccMismatch {
            name: entry.name.clone(),
            dcc: dcc.to_string(),
            supported: dccs,
        });
    }

    match dccs.as_slice() {
        [dcc] => Ok(dcc.clone()),
        // No host declared: `--dcc` cannot satisfy this entry at all, so it is
        // reported separately instead of as "multiple DCCs (supported: none)".
        [] => Err(MarketplaceError::NoDeclaredDcc {
            name: entry.name.clone(),
            targets: entry_targets(entry)
                .into_iter()
                .filter(|target| target.kind != CatalogTargetKind::Dcc)
                .collect(),
        }),
        _ if dccs.len() > 1 => Ok(HOST_NEUTRAL_DCC.to_string()),
        _ => Err(MarketplaceError::AmbiguousDcc {
            name: entry.name.clone(),
            supported: dccs,
        }),
    }
}

/// The shared landing spot for an entry, when it has one.
///
/// An entry qualifies when it already declares itself host-neutral, or when it
/// declares several hosts: either way a single install serves every host that
/// can load it.
fn shared_install_dcc(dccs: &[String]) -> Option<String> {
    if dccs.len() > 1 || dccs.iter().any(|dcc| is_host_neutral_dcc(dcc)) {
        return Some(HOST_NEUTRAL_DCC.to_string());
    }
    None
}

pub fn ensure_entry_installable(entry: &CatalogEntry) -> Result<(), MarketplaceError> {
    if entry
        .policy
        .as_ref()
        .is_some_and(|policy| policy.installation == "not_available")
    {
        return Err(MarketplaceError::NotAvailable(entry.name.clone()));
    }
    let Some(required) = entry.min_core_version.as_deref() else {
        return Ok(());
    };
    let required_version =
        Version::parse(required).map_err(|_| MarketplaceError::InvalidMinCoreVersion {
            name: entry.name.clone(),
            required: required.to_string(),
        })?;
    let current = env!("CARGO_PKG_VERSION");
    let current_version =
        Version::parse(current).expect("workspace package version must be SemVer");
    if current_version < required_version {
        return Err(MarketplaceError::IncompatibleCoreVersion {
            name: entry.name.clone(),
            required: required.to_string(),
            current: current.to_string(),
        });
    }
    Ok(())
}

// ── install backends ─────────────────────────────────────────────────────────

pub fn install_from_git_command(
    install: &CatalogInstall,
    dest: &Path,
) -> Result<(), MarketplaceError> {
    let commit = required_git_commit(install)?;
    let url = install
        .url
        .as_deref()
        .ok_or_else(|| MarketplaceError::MissingInstall("git.url".into()))?;
    let output = git_command()
        .args(["init", "--quiet"])
        .arg(dest)
        .output()
        .map_err(|err| MarketplaceError::CommandFailed(format!("git init: {err}")))?;
    ensure_git_success("init", output)?;

    let output = git_command()
        .args(["remote", "add", "origin", url])
        .current_dir(dest)
        .output()
        .map_err(|err| MarketplaceError::CommandFailed(format!("git remote add: {err}")))?;
    ensure_git_success("remote add", output)?;

    let output = git_command()
        .args(["fetch", "--depth", "1", "origin", &commit])
        .current_dir(dest)
        .output()
        .map_err(|err| MarketplaceError::CommandFailed(format!("git fetch: {err}")))?;
    ensure_git_success("fetch pinned commit", output)?;

    let output = git_command()
        .args(["checkout", "--detach", "--quiet", "FETCH_HEAD"])
        .current_dir(dest)
        .output()
        .map_err(|err| MarketplaceError::CommandFailed(format!("git checkout: {err}")))?;
    ensure_git_success("checkout pinned commit", output)?;

    let actual = git_head_commit(dest).unwrap_or_else(|| "<unresolved>".into());
    if actual != commit {
        return Err(MarketplaceError::GitCommitMismatch {
            expected: commit,
            actual,
        });
    }
    Ok(())
}

pub(crate) fn ensure_git_success(
    operation: &str,
    output: std::process::Output,
) -> Result<(), MarketplaceError> {
    if output.status.success() {
        return Ok(());
    }
    Err(MarketplaceError::CommandFailed(format!(
        "git {operation} exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    )))
}

pub fn required_git_commit(install: &CatalogInstall) -> Result<String, MarketplaceError> {
    let reference = install.ref_.as_deref().unwrap_or_default().trim();
    if !is_full_git_oid(reference) {
        return Err(MarketplaceError::UnpinnedGitReference {
            reference: reference.to_string(),
        });
    }
    Ok(reference.to_ascii_lowercase())
}

pub fn immutable_git_commit(install: &CatalogInstall) -> Option<String> {
    if install.install_type != "git" {
        return None;
    }
    let ref_ = install.ref_.as_deref()?.trim();
    is_full_git_oid(ref_).then(|| ref_.to_ascii_lowercase())
}

#[allow(dead_code)]
pub fn resolved_git_commit(install: &CatalogInstall, dest: &Path) -> Option<String> {
    immutable_git_commit(install).or_else(|| git_head_commit(dest))
}

pub fn is_entry_outdated(
    entry: Option<&CatalogEntry>,
    installed: &InstalledMarketplacePackage,
) -> (bool, Option<String>) {
    let Some(entry) = entry else {
        return (false, None);
    };
    let version_changed = match (&entry.version, &installed.version) {
        (Some(latest), Some(current)) => latest != current,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let latest_commit = entry.install.as_ref().and_then(immutable_git_commit);
    let commit_changed = latest_commit
        .as_deref()
        .is_some_and(|latest| installed.resolved_commit.as_deref() != Some(latest));
    (version_changed || commit_changed, latest_commit)
}

pub fn is_full_git_oid(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn git_head_commit(repo_path: &Path) -> Option<String> {
    let output = git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let revision = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase();
    is_full_git_oid(&revision).then_some(revision)
}

pub fn install_from_path(install: &CatalogInstall, dest: &Path) -> Result<(), MarketplaceError> {
    let url = install
        .url
        .as_deref()
        .ok_or_else(|| MarketplaceError::MissingInstall("path.url".into()))?;
    let src = url
        .strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(url));
    if !src.join("SKILL.md").is_file() && collect_skill_dirs(&src).is_empty() {
        return Err(MarketplaceError::MissingSkill(src.display().to_string()));
    }
    copy_dir_recursive(&src, dest)
}

// ── zip / sha256 ─────────────────────────────────────────────────────────────

pub fn required_archive_sha256(install: &CatalogInstall) -> Result<String, MarketplaceError> {
    let url = install.url.as_deref().unwrap_or("<missing-url>");
    let Some(value) = install.sha256.as_deref() else {
        return Err(MarketplaceError::MissingArchiveChecksum { url: url.into() });
    };
    let normalized = normalize_sha256(value);
    if normalized.len() != 64 || !normalized.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(MarketplaceError::InvalidArchiveChecksum {
            value: value.to_string(),
        });
    }
    Ok(normalized)
}

pub fn validate_install_integrity(install: &CatalogInstall) -> Result<(), MarketplaceError> {
    match install.install_type.as_str() {
        "git" => required_git_commit(install).map(|_| ()),
        "zip" => required_archive_sha256(install).map(|_| ()),
        _ => Ok(()),
    }
}

#[allow(dead_code)]
pub fn verify_archive_sha256(
    bytes: &[u8],
    expected: &str,
    url: &str,
) -> Result<(), MarketplaceError> {
    let mut cursor = Cursor::new(bytes);
    verify_reader_sha256(&mut cursor, expected, url)
}

pub(crate) fn verify_reader_sha256<R: std::io::Read>(
    reader: &mut R,
    expected: &str,
    url: &str,
) -> Result<(), MarketplaceError> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| MarketplaceError::Read(url.to_string(), err))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut actual = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(actual, "{byte:02x}");
    }
    if actual.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    Err(MarketplaceError::HashMismatch {
        url: url.to_string(),
        expected: expected.to_string(),
        actual,
    })
}

fn normalize_sha256(value: &str) -> String {
    value
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(value.trim())
        .to_ascii_lowercase()
}

#[allow(dead_code)]
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[allow(dead_code)]
pub fn extract_zip_archive(bytes: &[u8], dest: &Path) -> Result<(), MarketplaceError> {
    extract_zip_reader(Cursor::new(bytes), dest, u64::MAX)
}

pub(crate) fn extract_zip_reader<R: std::io::Read + std::io::Seek>(
    reader: R,
    dest: &Path,
    max_extracted_bytes: u64,
) -> Result<(), MarketplaceError> {
    fs::create_dir_all(dest)
        .map_err(|err| MarketplaceError::ConfigIo(dest.display().to_string(), err))?;
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|err| MarketplaceError::Archive("zip".into(), err.to_string()))?;

    let mut total_extracted: u64 = 0;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|err| MarketplaceError::Archive("zip".into(), err.to_string()))?;
        let Some(enclosed_name) = file.enclosed_name() else {
            return Err(MarketplaceError::Archive(
                file.name().to_string(),
                "archive entry escapes install root".into(),
            ));
        };
        let out_path = dest.join(enclosed_name);
        if file.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|err| MarketplaceError::ConfigIo(out_path.display().to_string(), err))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| MarketplaceError::ConfigIo(parent.display().to_string(), err))?;
            }
            let mut out_file = fs::File::create(&out_path)
                .map_err(|err| MarketplaceError::ConfigIo(out_path.display().to_string(), err))?;
            let remaining = max_extracted_bytes.saturating_sub(total_extracted);
            let mut limited = std::io::Read::take(&mut file, remaining.saturating_add(1));
            let written = std::io::copy(&mut limited, &mut out_file)
                .map_err(|err| MarketplaceError::ConfigIo(out_path.display().to_string(), err))?;
            if written > remaining {
                return Err(MarketplaceError::Archive(
                    file.name().to_string(),
                    format!("extracted archive exceeds {max_extracted_bytes} byte limit"),
                ));
            }
            total_extracted = total_extracted.saturating_add(written);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = file.unix_mode() {
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode));
            }
        }
    }
    Ok(())
}

/// If the extracted directory already has a SKILL.md at the top, nothing to do.
///
/// Otherwise, if there is exactly one child directory, flatten that archive
/// wrapper into `dest`.
pub fn flatten_single_skill_directory(dest: &Path) -> Result<(), MarketplaceError> {
    if dest.join("SKILL.md").is_file() {
        return Ok(());
    }

    let child_dirs: Vec<PathBuf> = fs::read_dir(dest)
        .map_err(|err| MarketplaceError::ConfigIo(dest.display().to_string(), err))?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let file_type = entry.file_type().ok()?;
            if file_type.is_dir() {
                Some(entry.path())
            } else {
                None
            }
        })
        .collect();

    let [child] = child_dirs.as_slice() else {
        return Ok(());
    };

    let flatten_root = dest.join(format!(".flattening-{}", unique_temp_nonce()));
    fs::rename(child, &flatten_root)
        .map_err(|err| MarketplaceError::ConfigIo(flatten_root.display().to_string(), err))?;

    for entry in fs::read_dir(&flatten_root)
        .map_err(|err| MarketplaceError::ConfigIo(flatten_root.display().to_string(), err))?
    {
        let entry = entry
            .map_err(|err| MarketplaceError::ConfigIo(flatten_root.display().to_string(), err))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        fs::rename(&from, &to).map_err(|err| {
            MarketplaceError::ConfigIo(format!("move {} -> {}", from.display(), to.display()), err)
        })?;
    }

    let _ = remove_path(&flatten_root);
    Ok(())
}

pub fn promote_single_nested_skill_directory(dest: &Path) -> Result<(), MarketplaceError> {
    if dest.join("SKILL.md").is_file() {
        return Ok(());
    }

    let skill_dirs = collect_skill_dirs(dest);
    let [skill_dir] = skill_dirs.as_slice() else {
        return Ok(());
    };
    if skill_dir == dest {
        return Ok(());
    }

    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let promoted = parent.join(format!(".promoting-{}", unique_temp_nonce()));
    if promoted.exists() {
        remove_path(&promoted)?;
    }
    if let Err(err) = copy_dir_recursive(skill_dir, &promoted) {
        let _ = remove_path(&promoted);
        return Err(err);
    }
    remove_path(dest)?;
    fs::rename(&promoted, dest)
        .map_err(|err| MarketplaceError::ConfigIo(dest.display().to_string(), err))?;
    Ok(())
}

// ── fs helpers ───────────────────────────────────────────────────────────────

pub fn copy_dir_recursive(src: &Path, dest: &Path) -> Result<(), MarketplaceError> {
    fs::create_dir_all(dest)
        .map_err(|err| MarketplaceError::ConfigIo(dest.display().to_string(), err))?;
    for entry in fs::read_dir(src)
        .map_err(|err| MarketplaceError::ConfigIo(src.display().to_string(), err))?
    {
        let entry =
            entry.map_err(|err| MarketplaceError::ConfigIo(src.display().to_string(), err))?;
        let src_path = entry.path();
        let dest_path = dest.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|err| MarketplaceError::ConfigIo(src_path.display().to_string(), err))?;
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dest_path)?;
        } else if file_type.is_file() {
            fs::copy(&src_path, &dest_path).map_err(|err| {
                MarketplaceError::ConfigIo(
                    format!("copy {} -> {}", src_path.display(), dest_path.display()),
                    err,
                )
            })?;
        }
    }
    Ok(())
}

pub fn remove_path(path: &Path) -> Result<(), MarketplaceError> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|err| MarketplaceError::ConfigIo(path.display().to_string(), err))
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
