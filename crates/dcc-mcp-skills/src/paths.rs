//! Skill-search-path resolution and skill-scope directories.
//!
//! Skill-specific layer over [`dcc-mcp-paths`]. The platform-dir helpers
//! (`get_data_dir`, `get_config_dir`, …) and [`FilesystemError`] live in
//! [`dcc-mcp-paths`] because they are not skill-specific; this module
//! adds the SKILL.md / scope-aware semantics on top.
//!
//! [`FilesystemError`]: dcc_mcp_paths::FilesystemError

use crate::constants::{
    ENV_SKILL_PATHS, ENV_TEAM_SKILL_PATHS, ENV_USER_SKILL_PATHS, SKILL_METADATA_FILE,
    app_skill_paths_env_key, team_skill_paths_env_key, user_skill_paths_env_key,
};
use dcc_mcp_paths::{FilesystemError, get_data_dir, path_to_string};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Per-destination replacement locks. Detached Python bindings may replace the
/// same installed skill concurrently; the archive/remove/copy sequence is not
/// atomic, so serialize complete replacements by destination path.
static REPLACE_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();

fn replace_lock_for(dest: &Path) -> Arc<Mutex<()>> {
    let locks = REPLACE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = locks.lock();
    map.entry(dest.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

const ENV_MARKETPLACE_INSTALL_ROOT: &str = "DCC_MCP_MARKETPLACE_INSTALL_ROOT";
const MARKETPLACE_HOST_NEUTRAL_DIR: &str = "any";

/// Return marketplace-installed skill roots in discovery priority order.
///
/// The shared `any` root is checked before the legacy `all` root and the
/// host-specific root so one multi-DCC package cannot be shadowed by an older
/// per-host copy.
#[must_use]
pub fn get_marketplace_skill_paths(dcc_name: Option<&str>) -> Vec<String> {
    let root = env::var(ENV_MARKETPLACE_INSTALL_ROOT)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".dcc-mcp").join("marketplace")));
    let Some(root) = root else {
        return Vec::new();
    };

    let mut candidates = vec![root.join(MARKETPLACE_HOST_NEUTRAL_DIR), root.join("all")];
    if let Some(dcc) = dcc_name.map(str::trim).filter(|dcc| !dcc.is_empty()) {
        candidates.push(root.join(dcc.to_lowercase()));
    }

    let mut seen = std::collections::HashSet::new();
    candidates
        .into_iter()
        .filter(|path| path.is_dir())
        .map(|path| path_to_string(&path))
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

/// Get skills directory.
///
/// # Errors
/// Returns [`FilesystemError`] if the platform data dir cannot be determined.
#[must_use = "this returns the skills directory path; the directory is not created"]
pub fn get_skills_dir(dcc_name: Option<&str>) -> Result<String, FilesystemError> {
    let mut dir = PathBuf::from(get_data_dir()?).join("skills");
    if let Some(dcc) = dcc_name {
        dir = dir.join(dcc.to_lowercase());
    }
    Ok(path_to_string(&dir))
}

/// Get the local developer skill directory under `~/.dcc-mcp`.
///
/// For a DCC-scoped server this returns `~/.dcc-mcp/{dcc}/skills`.
/// Without a DCC name it returns `~/.dcc-mcp/skills`.
///
/// # Errors
/// Returns [`FilesystemError`] if the user's home directory cannot be determined.
#[must_use = "this returns the local developer skill directory path; the directory is not created"]
pub fn get_local_skills_dir(dcc_name: Option<&str>) -> Result<String, FilesystemError> {
    let mut dir = dirs::home_dir()
        .ok_or_else(|| FilesystemError::PlatformDirNotFound("home".to_string()))?
        .join(".dcc-mcp");
    if let Some(dcc) = dcc_name.map(str::trim).filter(|dcc| !dcc.is_empty()) {
        dir = dir.join(dcc.to_lowercase()).join("skills");
    } else {
        dir = dir.join("skills");
    }
    Ok(path_to_string(&dir))
}

/// Get skill search paths from environment variable.
///
/// Reads `DCC_MCP_SKILL_PATHS` (colon-separated on Unix, semicolon on Windows).
/// Only returns paths that exist on the filesystem.
#[must_use]
pub fn get_skill_paths_from_env() -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(value) = env::var(ENV_SKILL_PATHS) {
        for p in value.split(if cfg!(windows) { ';' } else { ':' }) {
            let p = p.trim();
            if !p.is_empty() && Path::new(p).is_dir() {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

/// Get skill search paths for a specific app from environment variables.
///
/// Reads **both** paths in priority order (most specific first):
/// 1. `DCC_MCP_{APP}_SKILL_PATHS` — per-app paths (e.g. `DCC_MCP_MAYA_SKILL_PATHS`)
/// 2. `DCC_MCP_SKILL_PATHS` — global fallback
///
/// Paths are deduplicated while preserving order. Only existing directories
/// are returned.
///
/// # Examples
///
/// ```no_run
/// use dcc_mcp_skills::paths::get_app_skill_paths_from_env;
///
/// // With DCC_MCP_MAYA_SKILL_PATHS=/studio/maya-skills
/// // and  DCC_MCP_SKILL_PATHS=/shared/skills
/// let paths = get_app_skill_paths_from_env("maya");
/// // → ["/studio/maya-skills", "/shared/skills"]  (deduped, existing only)
/// ```
#[must_use]
pub fn get_app_skill_paths_from_env(app_name: &str) -> Vec<String> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut seen = std::collections::HashSet::new();
    let mut paths = Vec::new();

    let mut add = |value: &str| {
        for p in value.split(sep) {
            let p = p.trim();
            if !p.is_empty() && Path::new(p).is_dir() && seen.insert(p.to_string()) {
                paths.push(p.to_string());
            }
        }
    };

    let app_key = app_skill_paths_env_key(app_name);
    if let Ok(v) = env::var(&app_key) {
        add(&v);
    }

    if let Ok(v) = env::var(ENV_SKILL_PATHS) {
        add(&v);
    }

    paths
}

/// Get user-level accumulated skill search paths from environment variable.
///
/// Reads `DCC_MCP_USER_SKILL_PATHS` (colon-separated on Unix, semicolon on Windows).
/// Only returns paths that exist on the filesystem.
#[must_use]
pub fn get_user_skill_paths_from_env() -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(value) = env::var(ENV_USER_SKILL_PATHS) {
        for p in value.split(if cfg!(windows) { ';' } else { ':' }) {
            let p = p.trim();
            if !p.is_empty() && Path::new(p).is_dir() {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

/// Get team-level accumulated skill search paths from environment variable.
///
/// Reads `DCC_MCP_TEAM_SKILL_PATHS` (colon-separated on Unix, semicolon on Windows).
/// Only returns paths that exist on the filesystem.
#[must_use]
pub fn get_team_skill_paths_from_env() -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(value) = env::var(ENV_TEAM_SKILL_PATHS) {
        for p in value.split(if cfg!(windows) { ';' } else { ':' }) {
            let p = p.trim();
            if !p.is_empty() && Path::new(p).is_dir() {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

/// Get user-level accumulated skill search paths for a specific app.
///
/// Reads **both** paths in priority order (most specific first):
/// 1. `DCC_MCP_USER_{APP}_SKILL_PATHS` — per-app paths
/// 2. `DCC_MCP_USER_SKILL_PATHS` — global fallback
///
/// Paths are deduplicated while preserving order. Only existing directories
/// are returned.
#[must_use]
pub fn get_app_user_skill_paths_from_env(app_name: &str) -> Vec<String> {
    accumulate_app_paths(&user_skill_paths_env_key(app_name), ENV_USER_SKILL_PATHS)
}

/// Get team-level accumulated skill search paths for a specific app.
///
/// Reads **both** paths in priority order (most specific first):
/// 1. `DCC_MCP_TEAM_{APP}_SKILL_PATHS` — per-app paths
/// 2. `DCC_MCP_TEAM_SKILL_PATHS` — global fallback
///
/// Paths are deduplicated while preserving order. Only existing directories
/// are returned.
#[must_use]
pub fn get_app_team_skill_paths_from_env(app_name: &str) -> Vec<String> {
    accumulate_app_paths(&team_skill_paths_env_key(app_name), ENV_TEAM_SKILL_PATHS)
}

/// Internal helper: accumulate per-app + scope-fallback paths, deduped.
fn accumulate_app_paths(app_key: &str, fallback_key: &str) -> Vec<String> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut seen = std::collections::HashSet::new();
    let mut paths = Vec::new();

    let mut add = |value: &str| {
        for p in value.split(sep) {
            let p = p.trim();
            if !p.is_empty() && Path::new(p).is_dir() && seen.insert(p.to_string()) {
                paths.push(p.to_string());
            }
        }
    };

    if let Ok(v) = env::var(app_key) {
        add(&v);
    }
    if let Ok(v) = env::var(fallback_key) {
        add(&v);
    }
    paths
}

/// Get user-level accumulated skills directory.
///
/// # Errors
/// Returns [`FilesystemError`] if the platform data dir cannot be determined.
#[must_use = "this returns the directory path and also creates it as a side effect"]
pub fn get_user_skills_dir(dcc_name: Option<&str>) -> Result<String, FilesystemError> {
    let mut dir = PathBuf::from(get_data_dir()?).join("skills").join("user");
    if let Some(dcc) = dcc_name {
        dir = dir.join(dcc.to_lowercase());
    }
    std::fs::create_dir_all(&dir)?;
    Ok(path_to_string(&dir))
}

/// Get team-level accumulated skills directory.
///
/// # Errors
/// Returns [`FilesystemError`] if the platform data dir cannot be determined.
#[must_use = "this returns the directory path and also creates it as a side effect"]
pub fn get_team_skills_dir(dcc_name: Option<&str>) -> Result<String, FilesystemError> {
    let mut dir = PathBuf::from(get_data_dir()?).join("skills").join("team");
    if let Some(dcc) = dcc_name {
        dir = dir.join(dcc.to_lowercase());
    }
    std::fs::create_dir_all(&dir)?;
    Ok(path_to_string(&dir))
}

/// Copy a skill directory to the user-level accumulated skills directory.
///
/// Validates that `src` contains a `SKILL.md` file.
/// Returns the destination path.
///
/// # Errors
/// Returns [`FilesystemError`] if the source is invalid or the copy fails.
pub fn copy_skill_to_user_dir(
    src: &Path,
    dcc_name: Option<&str>,
) -> Result<PathBuf, FilesystemError> {
    copy_skill_to_scope_dir(src, &get_user_skills_dir(dcc_name)?)
}

/// Copy a skill directory to the team-level accumulated skills directory.
///
/// Validates that `src` contains a `SKILL.md` file.
/// Returns the destination path.
///
/// # Errors
/// Returns [`FilesystemError`] if the source is invalid or the copy fails.
pub fn copy_skill_to_team_dir(
    src: &Path,
    dcc_name: Option<&str>,
) -> Result<PathBuf, FilesystemError> {
    copy_skill_to_scope_dir(src, &get_team_skills_dir(dcc_name)?)
}

fn copy_skill_to_scope_dir(src: &Path, dest_base: &str) -> Result<PathBuf, FilesystemError> {
    if !src.is_dir() {
        return Err(FilesystemError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("source is not a directory: {}", src.display()),
        )));
    }
    let skill_md = src.join(SKILL_METADATA_FILE);
    if !skill_md.is_file() {
        return Err(FilesystemError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "source directory missing {}: {}",
                SKILL_METADATA_FILE,
                src.display()
            ),
        )));
    }

    let skill_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown");
    let dest = Path::new(dest_base).join(skill_name);
    // Hold the destination lock across the whole replacement so a concurrent
    // detached caller cannot remove files we have just enumerated.
    let replace_lock = replace_lock_for(&dest);
    let _replace_guard = replace_lock.lock();

    // If destination already exists, archive current version before overwrite.
    if dest.exists() {
        crate::versioning::archive_skill_version(&dest, None)?;
        // Remove existing (except .versions and .feedback.jsonl)
        for entry in std::fs::read_dir(&dest)? {
            let entry = entry?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == ".versions" || name_str == ".feedback.jsonl" {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                std::fs::remove_dir_all(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
        }
        // Now copy new content into the existing directory
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let src_path = entry.path();
            let dest_path = dest.join(entry.file_name());
            if src_path.is_dir() {
                copy_dir_recursive(&src_path, &dest_path)?;
            } else {
                std::fs::copy(&src_path, &dest_path)?;
            }
        }
    } else {
        copy_dir_recursive(src, &dest)?;
    }

    crate::versioning::update_version_manifest(&dest, skill_name)?;

    Ok(dest)
}

pub(crate) fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let dest_path = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &dest_path)?;
        } else {
            std::fs::copy(&path, &dest_path)?;
        }
    }
    Ok(())
}

// PyO3 bindings live in `crate::python::paths`.
#[cfg(feature = "python-bindings")]
pub use crate::python::paths::{
    py_copy_skill_to_team_dir, py_copy_skill_to_user_dir, py_get_app_skill_paths_from_env,
    py_get_app_team_skill_paths_from_env, py_get_app_user_skill_paths_from_env,
    py_get_local_skills_dir, py_get_skill_paths_from_env, py_get_skills_dir,
    py_get_team_skill_paths_from_env, py_get_team_skills_dir, py_get_user_skill_paths_from_env,
    py_get_user_skills_dir,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_skills_dir_no_dcc() {
        let result = get_skills_dir(None);
        assert!(result.is_ok());
        assert!(result.unwrap().contains("skills"));
    }

    #[test]
    fn test_get_skills_dir_with_dcc() {
        let result = get_skills_dir(Some("maya"));
        assert!(result.is_ok());
        let path = result.unwrap();
        assert!(path.contains("maya"));
        assert!(path.contains("skills"));
    }

    #[test]
    fn test_get_skills_dir_dcc_is_lowercase() {
        let lower = get_skills_dir(Some("blender")).unwrap();
        let upper = get_skills_dir(Some("BLENDER")).unwrap();
        assert!(lower.contains("blender"));
        assert!(upper.contains("blender"));
    }

    #[test]
    fn test_get_local_skills_dir_with_dcc() {
        let path = get_local_skills_dir(Some("BLENDER")).unwrap();
        assert!(path.contains(".dcc-mcp"), "path={path}");
        assert!(path.contains("blender"), "path={path}");
        assert!(path.ends_with(&format!(
            "{}blender{}skills",
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR
        )));
    }

    #[test]
    fn test_marketplace_skill_paths_put_shared_roots_first() {
        let tmp = tempfile::tempdir().unwrap();
        let any = tmp.path().join("any");
        let all = tmp.path().join("all");
        let blender = tmp.path().join("blender");
        for path in [&any, &all, &blender] {
            std::fs::create_dir_all(path).unwrap();
        }
        let root = tmp.path().to_string_lossy().to_string();
        let _guard =
            dcc_mcp_test_utils::EnvVarGuard::set("DCC_MCP_MARKETPLACE_INSTALL_ROOT", Some(&root));

        assert_eq!(
            get_marketplace_skill_paths(Some("BLENDER")),
            vec![
                any.to_string_lossy().to_string(),
                all.to_string_lossy().to_string(),
                blender.to_string_lossy().to_string(),
            ]
        );
    }

    #[test]
    fn test_get_skill_paths_from_env_returns_vec() {
        let paths = get_skill_paths_from_env();
        assert!(paths.iter().all(|p| !p.is_empty()));
    }

    #[test]
    fn test_get_skill_paths_from_env_with_temp_dir() {
        use std::fs;
        let tmp = env::temp_dir().join("dcc_mcp_skills_test_skill_path");
        let _ = fs::create_dir_all(&tmp);
        let tmp_str = tmp.to_string_lossy().to_string();

        let sep = if cfg!(windows) { ';' } else { ':' };
        // SAFETY: single-threaded test; the env-mutation is contained.
        unsafe {
            env::set_var(ENV_SKILL_PATHS, &tmp_str);
        }
        let paths = get_skill_paths_from_env();
        // SAFETY: restore env to avoid leaking state.
        unsafe {
            env::remove_var(ENV_SKILL_PATHS);
        }
        let _ = fs::remove_dir(&tmp);

        assert!(
            paths
                .iter()
                .any(|p| p.contains("dcc_mcp_skills_test_skill_path")),
            "Expected temp dir in paths (sep={sep:?}), got: {paths:?}"
        );
    }
}
