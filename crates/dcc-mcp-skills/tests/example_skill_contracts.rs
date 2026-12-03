//! Regression guard for the audited example skills.
//!
//! The skill audit found four `tools.yaml` entries in `examples/skills/`
//! pointing at `source_file` scripts that were never shipped. A broken
//! `source_file` is not cosmetic: the loader resolves it at load time and the
//! tool becomes uncallable even though it is advertised in `tools/list`.
//!
//! These tests run the production validator over the real example package
//! directories so a future edit cannot silently reintroduce a dangling
//! declaration. They use `CARGO_MANIFEST_DIR` rather than the process CWD so
//! `cargo test` works from any directory.

use std::path::{Path, PathBuf};

use dcc_mcp_skills::validate_skill_dir;

/// Workspace root, derived from this crate's manifest location.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate manifest is inside the workspace")
        .to_path_buf()
}

fn example_skill(name: &str) -> PathBuf {
    workspace_root().join("examples").join("skills").join(name)
}

/// Every tool in these skills declares a `source_file`; assert each resolves
/// to a real, executable entry point and that the package has no errors.
#[test]
fn audited_example_skills_have_resolvable_source_files() {
    // (skill directory, number of file-backed tools that were previously broken)
    let cases = [
        ("ffmpeg-media", "scripts/extract_frames.py"),
        ("git-automation", "scripts/log.py"),
        ("git-automation", "scripts/diff.py"),
        ("maya-geometry", "scripts/bevel_edges.py"),
    ];

    for (skill, source_file) in cases {
        let dir = example_skill(skill);
        assert!(
            dir.join(source_file).is_file(),
            "{skill}: declared source_file {source_file} is missing"
        );
        let report = validate_skill_dir(&dir);
        assert!(
            !report.has_errors(),
            "{skill} failed validation: {:?}",
            report
                .issues
                .iter()
                .map(|issue| &issue.message)
                .collect::<Vec<_>>()
        );
    }
}
