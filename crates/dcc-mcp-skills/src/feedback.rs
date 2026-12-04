//! Skill execution feedback — append-only `<skill>/.feedback.jsonl` records.
//!
//! Moved from `dcc-mcp-utils::filesystem` (issue #498).

use dcc_mcp_paths::FilesystemError;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Per-feedback-file append locks. GIL-releasing bindings can enter
/// `record_skill_feedback` from several Python threads at once; a `writeln!`
/// call emits the JSON payload and newline in separate writes, so concurrent
/// appends could interleave two records. Serialize each complete append by
/// path while leaving different files independent.
static APPEND_LOCKS: OnceLock<Mutex<HashMap<PathBuf, std::sync::Arc<Mutex<()>>>>> = OnceLock::new();

fn append_lock_for(path: &Path) -> std::sync::Arc<Mutex<()>> {
    let locks = APPEND_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = locks.lock();
    map.entry(path.to_path_buf())
        .or_insert_with(|| std::sync::Arc::new(Mutex::new(())))
        .clone()
}

/// Feedback entry for an evolved skill execution.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(
    feature = "python-bindings",
    pyo3::pyclass(name = "SkillFeedback", get_all, set_all, skip_from_py_object)
)]
pub struct SkillFeedback {
    /// ISO-8601 timestamp.
    pub timestamp: String,
    /// Whether the skill execution succeeded.
    pub success: bool,
    /// Optional user/agent correction or improved prompt.
    pub correction: Option<String>,
    /// Optional free-form notes.
    pub notes: Option<String>,
    /// Who provided the feedback (e.g. agent id, user name).
    pub caller: Option<String>,
}

/// Record feedback for a skill.
///
/// Appends a JSON line to `<skill_dir>/.feedback.jsonl`.
///
/// # Errors
/// Returns [`FilesystemError`] if the skill directory is invalid or writing fails.
pub fn record_skill_feedback(
    skill_dir: &Path,
    success: bool,
    correction: Option<&str>,
    notes: Option<&str>,
    caller: Option<&str>,
) -> Result<(), FilesystemError> {
    if !skill_dir.is_dir() {
        return Err(FilesystemError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("skill directory not found: {}", skill_dir.display()),
        )));
    }

    let feedback = SkillFeedback {
        timestamp: crate::versioning::format_system_time_now(),
        success,
        correction: correction.map(|s| s.to_string()),
        notes: notes.map(|s| s.to_string()),
        caller: caller.map(|s| s.to_string()),
    };

    let feedback_path = skill_dir.join(".feedback.jsonl");
    let line = serde_json::to_string(&feedback)?;
    let append_lock = append_lock_for(&feedback_path);
    let _guard = append_lock.lock();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&feedback_path)?;
    use std::io::Write;
    writeln!(file, "{line}")?;

    Ok(())
}

/// Read feedback entries for a skill.
///
/// Reads `<skill_dir>/.feedback.jsonl` and returns the most recent `limit` entries.
///
/// # Errors
/// Returns [`FilesystemError`] if reading fails.
pub fn get_skill_feedback(
    skill_dir: &Path,
    limit: Option<usize>,
) -> Result<Vec<SkillFeedback>, FilesystemError> {
    let feedback_path = skill_dir.join(".feedback.jsonl");
    if !feedback_path.is_file() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&feedback_path)?;
    let mut entries: Vec<SkillFeedback> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    entries.reverse();
    if let Some(n) = limit {
        entries.truncate(n);
    }
    Ok(entries)
}

// PyO3 bindings live in `crate::python::feedback`.
#[cfg(feature = "python-bindings")]
pub use crate::python::feedback::{py_get_skill_feedback, py_record_skill_feedback};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_appends_never_interleave_json_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("SKILL.md"), "# test").unwrap();

        let mut handles = Vec::new();
        for thread_id in 0..8 {
            let dir_path = path.to_path_buf();
            handles.push(std::thread::spawn(move || {
                for i in 0..25 {
                    record_skill_feedback(
                        &dir_path,
                        true,
                        Some(&format!("t{thread_id}-i{i}")),
                        None,
                        None,
                    )
                    .unwrap();
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        let entries = get_skill_feedback(path, None).unwrap();
        assert_eq!(entries.len(), 8 * 25, "every append must be a valid record");
        let mut corrections: Vec<String> = entries
            .into_iter()
            .filter_map(|entry| entry.correction)
            .collect();
        corrections.sort();
        corrections.dedup();
        assert_eq!(corrections.len(), 8 * 25, "no record may be lost or merged");
    }
}
