//! Shared `FileRegistry` location contract.
//!
//! DCC hosts, sidecars, gateways and the CLI rendezvous through one registry
//! directory, but every process embeds its own Core. Resolve the location here
//! instead of composing it in callers, so every Rust and Python reader agrees.

use std::path::{Path, PathBuf};

use crate::FilesystemError;

/// Environment variable that pins the registry directory for every process.
pub const REGISTRY_DIR_ENV: &str = "DCC_MCP_REGISTRY_DIR";

/// Registry directory name used by Core releases before 0.20.54, under the OS
/// temp directory.
const LEGACY_REGISTRY_DIR_NAME: &str = "dcc-mcp-registry";

/// Return the shared per-user registry, `<home>/.dcc-mcp/registry-live`.
///
/// # Errors
/// Returns [`FilesystemError::RegistryDirUnavailable`] when the user home is
/// missing or relative.
pub fn user_registry_dir() -> Result<PathBuf, FilesystemError> {
    let home_env = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(home_env)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or(FilesystemError::RegistryDirUnavailable(
            "cannot resolve user home",
        ))?;
    if !home.is_absolute() {
        return Err(FilesystemError::RegistryDirUnavailable(
            "cannot resolve absolute user home",
        ));
    }
    Ok(home.join(".dcc-mcp").join("registry-live"))
}

/// Return the registry directory: [`REGISTRY_DIR_ENV`] when it is set and not
/// empty, otherwise [`user_registry_dir`].
///
/// # Errors
/// Returns [`FilesystemError::RegistryDirUnavailable`] when no override is set
/// and the user home cannot be resolved.
pub fn default_registry_dir() -> Result<PathBuf, FilesystemError> {
    match std::env::var_os(REGISTRY_DIR_ENV) {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir)),
        _ => user_registry_dir(),
    }
}

/// Return the legacy registries a reader must also consult for `registry_dir`.
///
/// Hosts that embed Core < 0.20.54 register under `<temp>/dcc-mcp-registry`.
/// When `registry_dir` is the shared user registry, readers also read that
/// directory, read-only, so those hosts stay discoverable during upgrades. A
/// custom `registry_dir` is an exact pin and yields no extra directory.
#[must_use]
pub fn legacy_registry_dirs_for(registry_dir: &Path) -> Vec<PathBuf> {
    user_registry_dir()
        .map(|user_dir| legacy_dirs_for(registry_dir, &user_dir, &std::env::temp_dir()))
        .unwrap_or_default()
}

fn legacy_dirs_for(registry_dir: &Path, user_dir: &Path, temp_dir: &Path) -> Vec<PathBuf> {
    let legacy = temp_dir.join(LEGACY_REGISTRY_DIR_NAME);
    if same_dir(registry_dir, user_dir) && !same_dir(registry_dir, &legacy) {
        vec![legacy]
    } else {
        Vec::new()
    }
}

fn same_dir(left: &Path, right: &Path) -> bool {
    if let (Ok(left), Ok(right)) = (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        return left == right;
    }
    lexical_key(left) == lexical_key(right)
}

fn lexical_key(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| {
            let text = component.as_os_str().to_string_lossy();
            if cfg!(windows) {
                text.to_lowercase()
            } else {
                text.into_owned()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_user_registry_also_reads_the_legacy_temp_registry() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let user_dir = home.path().join(".dcc-mcp").join("registry-live");

        assert_eq!(
            legacy_dirs_for(&user_dir, &user_dir, temp.path()),
            vec![temp.path().join("dcc-mcp-registry")]
        );
    }

    #[test]
    fn existing_shared_registry_matches_through_an_equivalent_spelling() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let user_dir = home.path().join(".dcc-mcp").join("registry-live");
        std::fs::create_dir_all(&user_dir).unwrap();
        let spelled = home
            .path()
            .join(".dcc-mcp")
            .join("..")
            .join(".dcc-mcp")
            .join("registry-live");

        assert_eq!(legacy_dirs_for(&spelled, &user_dir, temp.path()).len(), 1);
    }

    #[test]
    fn custom_registry_is_an_exact_pin() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let user_dir = home.path().join(".dcc-mcp").join("registry-live");
        let studio_dir = home.path().join("studio-registry");

        assert!(legacy_dirs_for(&studio_dir, &user_dir, temp.path()).is_empty());
    }

    #[test]
    fn legacy_registry_is_never_listed_twice() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp.path().join("dcc-mcp-registry");

        assert!(legacy_dirs_for(&legacy, &legacy, temp.path()).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_registry_paths_compare_case_insensitively() {
        let temp = tempfile::tempdir().unwrap();
        let user_dir = Path::new(r"C:\Users\Artist\.dcc-mcp\registry-live");
        let spelled = Path::new(r"c:\users\artist\.DCC-MCP\Registry-Live\");

        assert_eq!(legacy_dirs_for(spelled, user_dir, temp.path()).len(), 1);
    }
}
