//! Package-handler port and infrastructure adapters.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use dcc_mcp_catalog::{CatalogComponent, CatalogComponentKind, CatalogPackageFormat};

use crate::bundle::{install_staged_package, remove_installed_path};
use crate::error::MarketplaceError;

#[derive(Debug)]
pub(crate) struct InstallRequest<'a> {
    pub staging: &'a Path,
    pub destination: &'a Path,
    pub target_root: &'a Path,
    pub package_name: &'a str,
    pub target_id: &'a str,
    pub skill_roots: Option<&'a [String]>,
    pub components: &'a [CatalogComponent],
    pub force: bool,
}

#[derive(Debug)]
pub(crate) struct UninstallRequest<'a> {
    pub installed_path: &'a Path,
    pub target_root: &'a Path,
    pub components: &'a [CatalogComponent],
}

pub(crate) trait PackageHandler: Send + Sync {
    fn install(&self, request: InstallRequest<'_>) -> Result<PathBuf, MarketplaceError>;
    fn uninstall(&self, request: UninstallRequest<'_>) -> Result<(), MarketplaceError>;
}

pub(crate) fn handler_for(
    format: CatalogPackageFormat,
) -> Result<Box<dyn PackageHandler>, MarketplaceError> {
    match format {
        CatalogPackageFormat::CuaProfile => Ok(Box::new(CuaProfileHandler::default())),
        CatalogPackageFormat::Skill
        | CatalogPackageFormat::SkillBundle
        | CatalogPackageFormat::AgentPlugin => Ok(Box::new(SkillPackageHandler)),
        CatalogPackageFormat::Composite => Err(MarketplaceError::CommandFailed(
            "composite package installation is not supported yet".into(),
        )),
    }
}

struct SkillPackageHandler;

impl PackageHandler for SkillPackageHandler {
    fn install(&self, request: InstallRequest<'_>) -> Result<PathBuf, MarketplaceError> {
        install_staged_package(
            request.staging,
            request.destination,
            request.target_root,
            request.package_name,
            request.target_id,
            request.skill_roots,
            request.force,
        )
    }

    fn uninstall(&self, request: UninstallRequest<'_>) -> Result<(), MarketplaceError> {
        remove_installed_path(request.target_root, request.installed_path)
    }
}

/// Maximum time a single `dcc-cua profile` subprocess may run. A hung child
/// must not hold the marketplace's global install lock indefinitely.
const DEFAULT_CUA_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Default)]
struct CuaProfileHandler {
    executable: Option<PathBuf>,
    timeout: Option<Duration>,
}

impl PackageHandler for CuaProfileHandler {
    fn install(&self, request: InstallRequest<'_>) -> Result<PathBuf, MarketplaceError> {
        let component = one_profile_component(request.components)?;
        let profile_root = resolve_component_root(request.staging, &component.root)?;
        self.run(vec![
            OsString::from("profile"),
            OsString::from("validate"),
            profile_root.as_os_str().to_owned(),
        ])?;
        let mut install = vec![
            OsString::from("profile"),
            OsString::from("install"),
            profile_root.as_os_str().to_owned(),
        ];
        if request.force {
            install.push(OsString::from("--replace"));
        }
        self.run(install)?;
        Ok(PathBuf::from(format!("dcc-cua-profile:{}", component.id)))
    }

    fn uninstall(&self, request: UninstallRequest<'_>) -> Result<(), MarketplaceError> {
        let component = one_profile_component(request.components)?;
        self.run([
            OsString::from("profile"),
            OsString::from("uninstall"),
            OsString::from(&component.id),
            OsString::from("--confirm"),
        ])
    }
}

impl CuaProfileHandler {
    fn run(&self, args: impl IntoIterator<Item = OsString>) -> Result<(), MarketplaceError> {
        let executable = self
            .executable
            .clone()
            .or_else(resolve_dcc_cua_executable)
            .unwrap_or_else(|| PathBuf::from("dcc-cua"));
        let mut command = Command::new(&executable);
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            MarketplaceError::CommandFailed(format!(
                "failed to execute '{}': {error}",
                executable.display()
            ))
        })?;

        // Drain both pipes on a helper thread so a chatty child cannot block
        // on a full pipe while we poll for completion with a deadline.
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut err = Vec::new();
            if let Some(mut pipe) = stdout {
                let _ = pipe.read_to_end(&mut out);
            }
            if let Some(mut pipe) = stderr {
                let _ = pipe.read_to_end(&mut err);
            }
            (out, err)
        });

        let timeout = self.timeout.unwrap_or(DEFAULT_CUA_COMMAND_TIMEOUT);
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Do not join the reader: a grandchild may still hold the
                    // pipe handle open, which would block past the deadline.
                    return Err(MarketplaceError::CommandFailed(format!(
                        "dcc-cua command timed out after {}s",
                        timeout.as_secs()
                    )));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(MarketplaceError::CommandFailed(format!(
                        "failed to wait for '{}': {error}",
                        executable.display()
                    )));
                }
            }
        };
        let (_, err) = reader.join().unwrap_or_default();
        if status.success() {
            return Ok(());
        }
        Err(MarketplaceError::CommandFailed(format!(
            "dcc-cua command exited with {}: {}",
            status,
            String::from_utf8_lossy(&err).trim()
        )))
    }
}

fn resolve_dcc_cua_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("DCC_MCP_CUA_BINARY").map(PathBuf::from) {
        return Some(path);
    }
    let sibling = std::env::current_exe()
        .ok()?
        .with_file_name(if cfg!(windows) {
            "dcc-cua.exe"
        } else {
            "dcc-cua"
        });
    sibling.is_file().then_some(sibling)
}

fn one_profile_component(
    components: &[CatalogComponent],
) -> Result<&CatalogComponent, MarketplaceError> {
    let profiles = components
        .iter()
        .filter(|component| component.kind == CatalogComponentKind::CuaProfile)
        .collect::<Vec<_>>();
    match profiles.as_slice() {
        [component] => Ok(component),
        [] => Err(MarketplaceError::CommandFailed(
            "cua-profile package requires one cua-profile component".into(),
        )),
        _ => Err(MarketplaceError::CommandFailed(
            "cua-profile package must not contain multiple cua-profile components".into(),
        )),
    }
}

fn resolve_component_root(staging: &Path, root: &str) -> Result<PathBuf, MarketplaceError> {
    if root == "." {
        return Ok(staging.to_path_buf());
    }
    let relative = Path::new(root);
    if root.trim().is_empty()
        || relative.is_absolute()
        || relative.components().any(|part| {
            matches!(
                part,
                Component::ParentDir
                    | Component::CurDir
                    | Component::RootDir
                    | Component::Prefix(_)
            )
        })
    {
        return Err(MarketplaceError::CommandFailed(format!(
            "marketplace component root '{root}' must be a safe relative path"
        )));
    }
    let direct = staging.join(relative);
    if direct.is_dir() {
        return Ok(direct);
    }
    let children = std::fs::read_dir(staging)
        .map_err(|error| MarketplaceError::ConfigIo(staging.display().to_string(), error))?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_type()
                .ok()
                .filter(|kind| kind.is_dir())
                .map(|_| entry.path())
        })
        .collect::<Vec<_>>();
    if let [child] = children.as_slice() {
        let nested = child.join(relative);
        if nested.is_dir() {
            return Ok(nested);
        }
    }
    Err(MarketplaceError::CommandFailed(format!(
        "marketplace component root '{root}' does not exist in package"
    )))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn component_root_rejects_parent_traversal() {
        let temp = tempfile::tempdir().unwrap();
        assert!(resolve_component_root(temp.path(), "../profile").is_err());
    }

    #[test]
    fn hung_cua_subprocess_is_terminated_at_deadline() {
        // A helper executable that never exits must not hold the caller (or
        // the marketplace's global install lock) indefinitely.
        let temp = tempfile::tempdir().unwrap();
        let script = temp
            .path()
            .join(if cfg!(windows) { "hang.cmd" } else { "hang.sh" });
        if cfg!(windows) {
            fs::write(&script, "@echo off\r\n:loop\r\ngoto loop\r\n").unwrap();
        } else {
            fs::write(&script, "#!/bin/sh\nsleep 30\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&script).unwrap().permissions();
                perms.set_mode(0o755);
                fs::set_permissions(&script, perms).unwrap();
            }
        }
        let handler = CuaProfileHandler {
            executable: Some(script),
            timeout: Some(Duration::from_millis(120)),
        };
        let start = Instant::now();
        let err = handler.run([OsString::from("profile")]).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(format!("{err}").contains("timed out"));
    }

    #[test]
    fn failing_cua_subprocess_reports_stderr() {
        let temp = tempfile::tempdir().unwrap();
        let script = temp
            .path()
            .join(if cfg!(windows) { "fail.cmd" } else { "fail.sh" });
        if cfg!(windows) {
            fs::write(
                &script,
                "@echo off\r\necho bad profile 1>&2\r\nexit /b 3\r\n",
            )
            .unwrap();
        } else {
            fs::write(&script, "#!/bin/sh\necho 'bad profile' >&2\nexit 3\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&script).unwrap().permissions();
                perms.set_mode(0o755);
                fs::set_permissions(&script, perms).unwrap();
            }
        }
        let handler = CuaProfileHandler {
            executable: Some(script),
            timeout: Some(Duration::from_secs(2)),
        };
        let err = handler.run([OsString::from("profile")]).unwrap_err();
        let message = format!("{err}");
        assert!(message.contains("exited with"), "{message}");
        assert!(message.contains("bad profile"), "{message}");
    }
}
