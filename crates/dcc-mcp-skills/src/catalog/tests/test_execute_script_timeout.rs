//! Subprocess timeout, pipe-deadlock, process-tree kill, and concurrency
//! semaphore regression tests (PR 03: R1-P0-2).

use super::fixtures::make_catalog_with_dispatcher;
use crate::catalog::execute::{
    SubprocessSemaphore, execute_script_with_options, resolve_script_timeout,
};
use dcc_mcp_test_utils::{EnvVarGuard, EnvVarsGuard};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn have_program(program: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path_var).any(|dir| {
        exts.iter()
            .any(|ext| dir.join(format!("{program}{ext}")).is_file())
    })
}

fn write_script(name: &str, body: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(name);
    std::fs::write(&path, body).expect("write script");
    (dir, path)
}

#[test]
fn test_resolve_script_timeout_precedence_and_cap() {
    let _guard = EnvVarGuard::set("DCC_MCP_SCRIPT_TIMEOUT_SECS", Some("45"));
    assert_eq!(resolve_script_timeout(Some(10)), Duration::from_secs(10));
    assert_eq!(
        resolve_script_timeout(Some(99999)),
        Duration::from_secs(3600)
    );
    assert_eq!(resolve_script_timeout(Some(0)), Duration::from_secs(45));
    assert_eq!(resolve_script_timeout(None), Duration::from_secs(45));
}

#[test]
fn test_execute_script_enforces_timeout_and_kills_child() {
    if !have_program("python") {
        return;
    }
    let _guard = EnvVarGuard::set("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1"));
    let (_dir, script) = write_script("hang.py", "import time\ntime.sleep(30)\n");
    let sem = SubprocessSemaphore::new(4);

    let start = Instant::now();
    let err = execute_script_with_options(
        &script.to_string_lossy(),
        serde_json::json!({}),
        Some("maya"),
        Duration::from_millis(250),
        &sem,
    )
    .unwrap_err();
    let elapsed = start.elapsed();

    assert!(
        err.contains("timed out"),
        "expected timeout error, got: {err}"
    );
    assert!(
        elapsed < Duration::from_secs(4),
        "timeout took too long: {elapsed:?}"
    );
}

#[test]
fn test_load_skill_propagates_timeout_hint_secs_on_dispatcher() {
    if !have_program("python") {
        return;
    }
    let _guard = EnvVarsGuard::set(&[
        ("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1")),
        ("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", Some("1")),
    ]);

    let tmp = TempDir::new().unwrap();
    let skill_dir = tmp.path().join("blender-slow-render");
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::write(
        skill_dir.join("scripts").join("slow_op.py"),
        "import time\ntime.sleep(30)\n",
    )
    .unwrap();
    std::fs::write(
        skill_dir.join(crate::constants::SKILL_METADATA_FILE),
        "---\nname: blender-slow-render\ndescription: slow blender render\nmetadata:\n  dcc-mcp:\n    dcc: blender\n    tools: tools.yaml\n---\n# blender-slow-render\n",
    )
    .unwrap();
    std::fs::write(
        skill_dir.join("tools.yaml"),
        "tools:\n  - name: slow_op\n    description: sleeps\n    timeout_hint_secs: 1\n    source_file: scripts/slow_op.py\n",
    )
    .unwrap();

    let (catalog, dispatcher) = make_catalog_with_dispatcher();
    let paths = vec![tmp.path().to_string_lossy().to_string()];
    assert_eq!(catalog.discover(Some(&paths), Some("blender")), 1);
    catalog.load_skill("blender-slow-render").unwrap();

    let start = Instant::now();
    let err = dispatcher
        .dispatch("blender_slow_render__slow_op", serde_json::json!({}), None)
        .unwrap_err();
    let elapsed = start.elapsed();

    assert!(
        err.to_string().contains("timed out"),
        "expected dispatcher timeout error, got: {err}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "dispatcher timeout took too long: {elapsed:?}"
    );
}

#[test]
fn test_execute_script_timeout_kills_descendant_shell_tree() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1"))]);
    let sem = SubprocessSemaphore::new(4);
    #[cfg(windows)]
    let (_dir, script) = {
        if !have_program("cmd") || !have_program("python") {
            return;
        }
        // Child cmd spawns grandchild python holding inherited stdout pipe.
        write_script(
            "tree.bat",
            "@echo off\r\npython -c \"import time; time.sleep(30)\"\r\n",
        )
    };
    #[cfg(unix)]
    let (_dir, script) = {
        if !have_program("bash") {
            return;
        }
        write_script("tree.sh", "#!/usr/bin/env bash\nsleep 30 &\nwait\n")
    };

    let start = Instant::now();
    let err = execute_script_with_options(
        &script.to_string_lossy(),
        serde_json::json!({}),
        None,
        Duration::from_millis(300),
        &sem,
    )
    .unwrap_err();
    let elapsed = start.elapsed();

    assert!(
        err.contains("timed out"),
        "expected timeout error, got: {err}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "descendant tree kept pipe open / delayed timeout return: {elapsed:?}"
    );
}

#[test]
fn test_execute_script_large_stdin_payload_no_pipe_deadlock() {
    if !have_program("python") {
        return;
    }
    let _guard = EnvVarGuard::set("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1"));
    // Script intentionally ignores sys.stdin and writes >128 KiB to stdout,
    // exceeding OS pipe buffers in both directions simultaneously.
    let (_dir, script) = write_script(
        "ignore_stdin.py",
        "import json\nprint(json.dumps({'ok': True, 'blob': 'y' * 131072}))\n",
    );
    let large_payload = "x".repeat(512 * 1024);
    let sem = SubprocessSemaphore::new(4);

    let out = execute_script_with_options(
        &script.to_string_lossy(),
        serde_json::json!({ "big": large_payload }),
        Some("photoshop"),
        Duration::from_secs(10),
        &sem,
    )
    .expect("large payload without reading stdin must not deadlock pipes");

    assert_eq!(out["ok"], serde_json::json!(true));
    assert_eq!(out["blob"].as_str().unwrap().len(), 131072);
}

#[test]
fn test_execute_script_concurrency_semaphore_bounds_and_saturation() {
    if !have_program("python") {
        return;
    }
    let _guard = EnvVarGuard::set("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1"));

    // 1. Verify saturation timeout when all permits are held.
    let sem = Arc::new(SubprocessSemaphore::new(2));
    let _p1 = sem
        .acquire_until(Instant::now() + Duration::from_secs(1))
        .unwrap();
    let _p2 = sem
        .acquire_until(Instant::now() + Duration::from_secs(1))
        .unwrap();

    let (_dir, script) = write_script("ok.py", "import json\nprint(json.dumps({'ok': True}))\n");
    let start = Instant::now();
    let err = execute_script_with_options(
        &script.to_string_lossy(),
        serde_json::json!({}),
        None,
        Duration::from_millis(150),
        &sem,
    )
    .unwrap_err();
    assert!(
        err.contains("concurrency limit (2) saturated"),
        "expected semaphore saturation error, got: {err}"
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(_p1);
    drop(_p2);

    // 2. Verify concurrent callers succeed through the bounded semaphore without starving.
    let active_workers = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..6 {
        let sem_c = Arc::clone(&sem);
        let path_c = script.to_string_lossy().to_string();
        let active_c = Arc::clone(&active_workers);
        handles.push(std::thread::spawn(move || {
            let res = execute_script_with_options(
                &path_c,
                serde_json::json!({}),
                None,
                Duration::from_secs(30),
                &sem_c,
            )
            .expect("queued script execution must succeed");
            assert_eq!(res["ok"], serde_json::json!(true));
            active_c.fetch_add(1, Ordering::Relaxed);
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(active_workers.load(Ordering::Relaxed), 6);
}

/// Regression: the direct child exits immediately while a detached descendant
/// inherits stdout/stderr. `try_wait()` returns `Some(status)` right away, but
/// the reader threads block on EOF until the descendant exits. The deadline
/// must still fire and return within the configured timeout.
#[test]
fn test_execute_script_timeout_covers_output_collection_after_child_exit() {
    let _guard = EnvVarsGuard::set(&[("DCC_MCP_ALLOW_AMBIENT_PYTHON", Some("1"))]);
    let sem = SubprocessSemaphore::new(4);
    #[cfg(windows)]
    let (_dir, script) = {
        if !have_program("cmd") || !have_program("python") {
            return;
        }
        write_script(
            "orphan.bat",
            "@echo off\r\nstart \"\" /b python -c \"import time; time.sleep(30)\"\r\n",
        )
    };
    #[cfg(unix)]
    let (_dir, script) = {
        if !have_program("bash") {
            return;
        }
        write_script("orphan.sh", "#!/usr/bin/env bash\nsleep 30 &\nexit 0\n")
    };

    let start = Instant::now();
    let result = execute_script_with_options(
        &script.to_string_lossy(),
        serde_json::json!({}),
        None,
        Duration::from_millis(400),
        &sem,
    );
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_secs(5),
        "deadline must cover output collection; call hung for {elapsed:?}: {result:?}"
    );
}
