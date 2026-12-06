//! Non-blocking async I/O helpers for [`super::MarketplaceService`].
//!
//! Moves `git` subprocess execution to `tokio::process::Command` with
//! explicit timeouts and `kill_on_drop(true)`, streams zip/catalog HTTP bodies
//! within bounded size caps, and offloads CPU/disk-heavy archive verification,
//! zip extraction, and filesystem mutations onto `tokio::task::spawn_blocking`.

use std::fs;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use dcc_mcp_catalog::CatalogInstall;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::async_git_command;
use crate::error::MarketplaceError;
use crate::service::service_internals::{
    ensure_git_success, extract_zip_reader, flatten_single_skill_directory, immutable_git_commit,
    is_full_git_oid, required_archive_sha256, required_git_commit, verify_reader_sha256,
};

/// Default timeout for `git` subprocesses during marketplace installs.
pub const DEFAULT_GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// Default maximum compressed zip archive size accepted during download/read (256 MiB).
pub const DEFAULT_MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;

/// Default maximum total uncompressed bytes extracted from a zip archive (512 MiB).
pub const DEFAULT_MAX_EXTRACTED_BYTES: u64 = 512 * 1024 * 1024;

/// Default maximum catalog JSON/YAML response size (16 MiB).
pub const DEFAULT_MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;

pub(crate) async fn run_blocking<T, F>(f: F) -> Result<T, MarketplaceError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, MarketplaceError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| MarketplaceError::CommandFailed(format!("blocking task failed: {err}")))?
}

async fn run_git_step_with_deadline(
    mut cmd: tokio::process::Command,
    op_label: &str,
    deadline: tokio::time::Instant,
    timeout: Duration,
) -> Result<std::process::Output, MarketplaceError> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| MarketplaceError::CommandFailed(format!("git {op_label}: {err}")))?;
    #[cfg(windows)]
    let job = assign_kill_on_close_job(&child).ok();
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let wait_fut = async {
        let read_out = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stdout_pipe {
                let _ = pipe.read_to_end(&mut buf).await;
            }
            buf
        };
        let read_err = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stderr_pipe {
                let _ = pipe.read_to_end(&mut buf).await;
            }
            buf
        };
        let (status_res, stdout, stderr) = tokio::join!(child.wait(), read_out, read_err);
        status_res.map(|status| std::process::Output {
            status,
            stdout,
            stderr,
        })
    };

    match tokio::time::timeout_at(deadline, wait_fut).await {
        Ok(Ok(output)) => {
            #[cfg(windows)]
            drop(job);
            Ok(output)
        }
        Ok(Err(err)) => {
            #[cfg(windows)]
            drop(job);
            Err(MarketplaceError::CommandFailed(format!(
                "git {op_label}: {err}"
            )))
        }
        Err(_elapsed) => {
            #[cfg(windows)]
            drop(job);
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(MarketplaceError::CommandFailed(format!(
                "git install timed out after {}s",
                timeout.as_secs()
            )))
        }
    }
}

#[cfg(windows)]
struct ChildJob {
    _handle: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
fn assign_kill_on_close_job(child: &tokio::process::Child) -> std::io::Result<ChildJob> {
    use std::mem::size_of;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let configured = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    let process = child
        .raw_handle()
        .ok_or_else(|| std::io::Error::other("child exited before job assignment"))?;
    let assigned =
        configured != 0 && unsafe { AssignProcessToJobObject(job, process as HANDLE) } != 0;
    if !assigned {
        let error = std::io::Error::last_os_error();
        unsafe { CloseHandle(job) };
        return Err(error);
    }
    Ok(ChildJob {
        _handle: unsafe { OwnedHandle::from_raw_handle(job as _) },
    })
}

pub(crate) async fn install_from_git_command_async(
    install: &CatalogInstall,
    dest: &Path,
    timeout: Duration,
) -> Result<(), MarketplaceError> {
    let commit = required_git_commit(install)?;
    let url = install
        .url
        .as_deref()
        .ok_or_else(|| MarketplaceError::MissingInstall("git.url".into()))?
        .to_string();
    let dest = dest.to_path_buf();
    let deadline = tokio::time::Instant::now() + timeout;

    let mut cmd = async_git_command();
    cmd.args(["init", "--quiet"]).arg(&dest);
    let output = run_git_step_with_deadline(cmd, "init", deadline, timeout).await?;
    ensure_git_success("init", output)?;

    let mut cmd = async_git_command();
    cmd.args(["remote", "add", "origin", &url])
        .current_dir(&dest);
    let output = run_git_step_with_deadline(cmd, "remote add", deadline, timeout).await?;
    ensure_git_success("remote add", output)?;

    let mut cmd = async_git_command();
    cmd.args(["fetch", "--depth", "1", "origin", &commit])
        .current_dir(&dest);
    let output = run_git_step_with_deadline(cmd, "fetch", deadline, timeout).await?;
    ensure_git_success("fetch pinned commit", output)?;

    let mut cmd = async_git_command();
    cmd.args(["checkout", "--detach", "--quiet", "FETCH_HEAD"])
        .current_dir(&dest);
    let output = run_git_step_with_deadline(cmd, "checkout", deadline, timeout).await?;
    ensure_git_success("checkout pinned commit", output)?;

    let mut cmd = async_git_command();
    cmd.args(["rev-parse", "HEAD"]).current_dir(&dest);
    let actual = match run_git_step_with_deadline(cmd, "rev-parse", deadline, timeout).await {
        Ok(out) if out.status.success() => {
            let rev = String::from_utf8_lossy(&out.stdout)
                .trim()
                .to_ascii_lowercase();
            if is_full_git_oid(&rev) {
                rev
            } else {
                "<unresolved>".into()
            }
        }
        Ok(_) => "<unresolved>".into(),
        Err(err) => return Err(err),
    };
    if actual != commit {
        return Err(MarketplaceError::GitCommitMismatch {
            expected: commit,
            actual,
        });
    }
    Ok(())
}

pub(crate) async fn git_head_commit_async(repo_path: &Path) -> Option<String> {
    let output = async_git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_path)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let revision = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase();
    is_full_git_oid(&revision).then_some(revision)
}

pub(crate) async fn resolved_git_commit_async(
    install: &CatalogInstall,
    dest: &Path,
    timeout: Duration,
) -> Option<String> {
    if let Some(commit) = immutable_git_commit(install) {
        return Some(commit);
    }
    tokio::time::timeout(timeout, git_head_commit_async(dest))
        .await
        .ok()
        .flatten()
}

pub(crate) async fn download_and_extract_zip(
    client: &reqwest::Client,
    install: &CatalogInstall,
    dest: &Path,
    max_archive_bytes: usize,
) -> Result<(), MarketplaceError> {
    let expected_sha256 = required_archive_sha256(install)?;
    let url = install
        .url
        .as_deref()
        .ok_or_else(|| MarketplaceError::MissingInstall("zip.url".into()))?
        .to_string();
    let dest_buf = dest.to_path_buf();

    if url.starts_with("http://") || url.starts_with("https://") {
        let mut response = client
            .get(&url)
            .header("User-Agent", "dcc-mcp marketplace")
            .send()
            .await
            .map_err(|err| MarketplaceError::Fetch(url.clone(), err))?
            .error_for_status()
            .map_err(|err| MarketplaceError::Fetch(url.clone(), err))?;

        if let Some(content_len) = response.content_length()
            && content_len > max_archive_bytes as u64
        {
            return Err(MarketplaceError::Archive(
                url,
                format!(
                    "archive size {content_len} bytes exceeds max_archive_bytes={max_archive_bytes}"
                ),
            ));
        }

        let (mut named, async_std_file) = run_blocking(|| {
            let named = tempfile::NamedTempFile::new()
                .map_err(|err| MarketplaceError::ConfigIo("temp archive".into(), err))?;
            let reopened = named
                .reopen()
                .map_err(|err| MarketplaceError::ConfigIo("temp archive reopen".into(), err))?;
            Ok((named, reopened))
        })
        .await?;

        let mut async_file = tokio::fs::File::from_std(async_std_file);
        let mut total: usize = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| MarketplaceError::Fetch(url.clone(), err))?
        {
            total = total
                .checked_add(chunk.len())
                .filter(|&n| n <= max_archive_bytes)
                .ok_or_else(|| {
                    MarketplaceError::Archive(
                        url.clone(),
                        format!("archive stream exceeds max_archive_bytes={max_archive_bytes}"),
                    )
                })?;
            async_file
                .write_all(&chunk)
                .await
                .map_err(|err| MarketplaceError::ConfigIo("temp archive write".into(), err))?;
        }
        async_file
            .flush()
            .await
            .map_err(|err| MarketplaceError::ConfigIo("temp archive flush".into(), err))?;
        drop(async_file);

        return run_blocking(move || {
            let file = named.as_file_mut();
            file.seek(SeekFrom::Start(0))
                .map_err(|err| MarketplaceError::Read(url.clone(), err))?;
            verify_reader_sha256(file, &expected_sha256, &url)?;
            file.seek(SeekFrom::Start(0))
                .map_err(|err| MarketplaceError::Read(url.clone(), err))?;
            extract_zip_reader(BufReader::new(file), &dest_buf, DEFAULT_MAX_EXTRACTED_BYTES)?;
            flatten_single_skill_directory(&dest_buf)?;
            Ok(())
        })
        .await;
    }

    let path = url
        .strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&url));
    run_blocking(move || {
        // Snapshot the archive into a private file so verification and extraction
        // see identical bytes even if the source is replaced concurrently (TOCTOU).
        let mut snapshot = tempfile::NamedTempFile::new()
            .map_err(|err| MarketplaceError::ConfigIo("temp archive".into(), err))?;
        let mut source = fs::File::open(&path)
            .map_err(|err| MarketplaceError::Read(path.display().to_string(), err))?;
        let copied = std::io::copy(&mut source, snapshot.as_file_mut())
            .map_err(|err| MarketplaceError::Read(path.display().to_string(), err))?;
        if copied > max_archive_bytes as u64 {
            return Err(MarketplaceError::Archive(
                url,
                format!(
                    "archive size {copied} bytes exceeds max_archive_bytes={max_archive_bytes}"
                ),
            ));
        }
        let file = snapshot.as_file_mut();
        file.seek(SeekFrom::Start(0))
            .map_err(|err| MarketplaceError::Read(url.clone(), err))?;
        verify_reader_sha256(file, &expected_sha256, &url)?;
        file.seek(SeekFrom::Start(0))
            .map_err(|err| MarketplaceError::Read(url.clone(), err))?;
        extract_zip_reader(BufReader::new(file), &dest_buf, DEFAULT_MAX_EXTRACTED_BYTES)?;
        flatten_single_skill_directory(&dest_buf)?;
        Ok(())
    })
    .await
}

pub(crate) async fn fetch_bounded_bytes(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, MarketplaceError> {
    let mut response = client
        .get(url)
        .header("User-Agent", "dcc-mcp marketplace")
        .send()
        .await
        .map_err(|err| MarketplaceError::Fetch(url.to_string(), err))?
        .error_for_status()
        .map_err(|err| MarketplaceError::Fetch(url.to_string(), err))?;

    if let Some(content_len) = response.content_length()
        && content_len > max_bytes as u64
    {
        return Err(MarketplaceError::Archive(
            url.to_string(),
            format!("response size {content_len} bytes exceeds max_bytes={max_bytes}"),
        ));
    }

    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| MarketplaceError::Fetch(url.to_string(), err))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(MarketplaceError::Archive(
                url.to_string(),
                format!("response stream exceeds max_bytes={max_bytes}"),
            ));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
