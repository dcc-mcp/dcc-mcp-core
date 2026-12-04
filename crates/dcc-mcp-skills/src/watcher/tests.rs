//! Unit tests for [`SkillWatcher`](super::SkillWatcher) and helpers.

use super::filter::{is_skill_related, should_reload};
use super::*;
use crate::constants::SKILL_METADATA_FILE;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tempfile::tempdir;

// Helpers

fn write_skill(dir: &Path, name: &str) {
    let skill_dir = dir.join(name);
    fs::create_dir_all(&skill_dir).unwrap();
    let content = format!(
        "---\nname: {name}\ndescription: test skill\nmetadata:\n  dcc-mcp.dcc: python\n---\n# {name}\n\nTest skill.",
    );
    fs::write(skill_dir.join(SKILL_METADATA_FILE), &content).unwrap();
}

mod test_new {
    use super::*;

    struct DropProbe(Arc<AtomicBool>);

    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[test]
    fn create_with_default_debounce() {
        let watcher = SkillWatcher::new(Duration::from_millis(300));
        assert!(watcher.is_ok());
    }

    #[test]
    fn create_with_zero_debounce() {
        let watcher = SkillWatcher::new(Duration::ZERO);
        assert!(watcher.is_ok());
    }

    #[test]
    fn dropping_watcher_releases_reload_callbacks() {
        let released = Arc::new(AtomicBool::new(false));
        {
            let watcher = SkillWatcher::new(Duration::from_millis(10)).unwrap();
            let probe = DropProbe(Arc::clone(&released));
            watcher.on_reload(move || {
                let _ = &probe;
            });
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !released.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            released.load(Ordering::Acquire),
            "dropping SkillWatcher must release registered callbacks"
        );
    }
}

mod test_watch {
    use super::*;

    #[test]
    fn watch_nonexistent_dir_returns_error() {
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        let result = watcher.watch("/path/that/does/not/exist/xyz");
        assert!(result.is_err());
    }

    #[test]
    fn watch_valid_dir_succeeds() {
        let tmp = tempdir().unwrap();
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        let result = watcher.watch(tmp.path());
        assert!(result.is_ok());
    }

    #[test]
    fn watch_and_immediate_skill_load() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "alpha");
        write_skill(tmp.path(), "beta");

        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        watcher.watch(tmp.path()).unwrap();

        let skills = watcher.skills();
        assert_eq!(
            skills.len(),
            2,
            "Should have loaded 2 skills, got {skills:?}"
        );
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"alpha"));
        assert!(names.contains(&"beta"));
    }

    #[test]
    fn watched_paths_contains_added_path() {
        let tmp = tempdir().unwrap();
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        watcher.watch(tmp.path()).unwrap();

        let paths = watcher.watched_paths();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], tmp.path());
    }
}

mod test_unwatch {
    use super::*;

    #[test]
    fn unwatch_removes_path() {
        let tmp = tempdir().unwrap();
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        watcher.watch(tmp.path()).unwrap();
        assert_eq!(watcher.watched_paths().len(), 1);

        let removed = watcher.unwatch(tmp.path());
        assert!(removed, "unwatch should return true for known path");
        assert_eq!(watcher.watched_paths().len(), 0);
    }

    #[test]
    fn unwatch_unknown_path_returns_false() {
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        let removed = watcher.unwatch("/no/such/path");
        assert!(!removed);
    }
}

mod test_reload {
    use super::*;

    #[test]
    fn manual_reload_updates_skill_count() {
        let tmp = tempdir().unwrap();
        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        watcher.watch(tmp.path()).unwrap();
        assert_eq!(watcher.skill_count(), 0);

        // Add a skill after initial watch
        write_skill(tmp.path(), "new-skill");

        // Trigger manual reload
        watcher.reload();
        assert_eq!(watcher.skill_count(), 1);
    }

    #[test]
    fn reload_reflects_removed_skill() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "removable");

        let watcher = SkillWatcher::new(Duration::from_millis(100)).unwrap();
        watcher.watch(tmp.path()).unwrap();
        assert_eq!(watcher.skill_count(), 1);

        // Remove the skill directory
        fs::remove_dir_all(tmp.path().join("removable")).unwrap();
        watcher.reload();
        assert_eq!(watcher.skill_count(), 0);
    }
}

mod test_skill_related {
    use super::*;

    #[test]
    fn skill_md_is_related() {
        assert!(is_skill_related(Path::new("/skills/my-skill/SKILL.md")));
    }

    #[test]
    fn depends_md_is_related() {
        assert!(is_skill_related(Path::new(
            "/skills/my-skill/metadata/depends.md"
        )));
    }

    #[test]
    fn python_script_is_related() {
        assert!(is_skill_related(Path::new(
            "/skills/my-skill/scripts/run.py"
        )));
    }

    #[test]
    fn mel_script_is_related() {
        assert!(is_skill_related(Path::new(
            "/skills/my-skill/scripts/rig.mel"
        )));
    }

    #[test]
    fn text_file_is_not_related() {
        assert!(!is_skill_related(Path::new("/skills/notes.txt")));
    }

    #[test]
    fn json_config_is_not_related() {
        assert!(!is_skill_related(Path::new("/skills/config.json")));
    }
}

mod test_should_reload {
    use super::*;
    use notify::EventKind;
    use notify::event::{CreateKind, ModifyKind, RemoveKind};

    fn make_event(kind: EventKind, path: &str) -> notify::Event {
        notify::Event {
            kind,
            paths: vec![PathBuf::from(path)],
            attrs: Default::default(),
        }
    }

    #[test]
    fn create_skill_md_triggers_reload() {
        let event = make_event(
            EventKind::Create(CreateKind::File),
            "/skills/new-skill/SKILL.md",
        );
        assert!(should_reload(&event));
    }

    #[test]
    fn modify_python_script_triggers_reload() {
        let event = make_event(
            EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Any)),
            "/skills/my-skill/scripts/run.py",
        );
        assert!(should_reload(&event));
    }

    #[test]
    fn remove_skill_md_triggers_reload() {
        let event = make_event(
            EventKind::Remove(RemoveKind::File),
            "/skills/old-skill/SKILL.md",
        );
        assert!(should_reload(&event));
    }

    #[test]
    fn access_event_does_not_trigger_reload() {
        let event = make_event(
            EventKind::Access(notify::event::AccessKind::Read),
            "/skills/my-skill/SKILL.md",
        );
        assert!(!should_reload(&event));
    }

    #[test]
    fn modify_non_skill_file_does_not_trigger_reload() {
        let event = make_event(
            EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Any)),
            "/skills/my-skill/README.md",
        );
        // "readme.md" is not SKILL.md / depends.md, and .md is not a
        // supported script extension — should not reload.
        assert!(!should_reload(&event));
    }
}

mod test_debug {
    use super::*;

    #[test]
    fn debug_format_shows_counts() {
        let watcher = SkillWatcher::new(Duration::from_millis(200)).unwrap();
        let debug = format!("{watcher:?}");
        assert!(debug.contains("SkillWatcher"));
        assert!(debug.contains("debounce_ms"));
    }
}

mod test_pr03_watcher_fixes {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn dropping_watcher_joins_debounce_thread_promptly() {
        let watcher = SkillWatcher::new(Duration::from_millis(5000)).unwrap();
        let start = std::time::Instant::now();
        drop(watcher);
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(200),
            "SkillWatcher::drop must wake and join debounce thread promptly, took {elapsed:?}"
        );
    }

    #[test]
    fn reentrant_on_reload_callback_does_not_deadlock() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "maya-rig");

        let watcher = Arc::new(SkillWatcher::new(Duration::from_millis(50)).unwrap());
        watcher.watch(tmp.path()).unwrap();

        let registered_second = Arc::new(AtomicBool::new(false));
        let second_invoked = Arc::new(AtomicUsize::new(0));

        let watcher_weak = Arc::downgrade(&watcher);
        let flag = Arc::clone(&registered_second);
        let count = Arc::clone(&second_invoked);
        watcher.on_reload(move || {
            if !flag.swap(true, Ordering::AcqRel)
                && let Some(w) = watcher_weak.upgrade()
            {
                let count_inner = Arc::clone(&count);
                // Re-entrantly read skills and register another callback while
                // `WatcherInner::reload` is running callbacks.
                assert!(!w.skills().is_empty());
                w.on_reload(move || {
                    count_inner.fetch_add(1, Ordering::Relaxed);
                });
            }
        });

        watcher.reload();
        assert!(registered_second.load(Ordering::Acquire));

        watcher.reload();
        assert_eq!(second_invoked.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn reentrant_on_reload_during_watch_and_unwatch_reads_state() {
        let tmp = tempdir().unwrap();
        let maya_root = tmp.path().join("maya");
        let blender_root = tmp.path().join("blender");
        fs::create_dir_all(&maya_root).unwrap();
        fs::create_dir_all(&blender_root).unwrap();
        write_skill(&maya_root, "maya-rig");
        write_skill(&blender_root, "blender-mesh");

        let watcher = Arc::new(SkillWatcher::new(Duration::from_millis(50)).unwrap());
        let observed = Arc::new(parking_lot::Mutex::new(Vec::<(usize, usize)>::new()));

        let watcher_weak = Arc::downgrade(&watcher);
        let observed_cb = Arc::clone(&observed);
        watcher.on_reload(move || {
            if let Some(w) = watcher_weak.upgrade() {
                let skills = w.skills();
                let paths = w.watched_paths();
                observed_cb.lock().push((skills.len(), paths.len()));
            }
        });

        watcher.watch(&maya_root).unwrap();
        watcher.watch(&blender_root).unwrap();
        assert!(watcher.unwatch(&maya_root));

        let snapshots = observed.lock().clone();
        assert!(
            snapshots.len() >= 3,
            "expected at least 3 re-entrant observations, got {snapshots:?}"
        );
        assert_eq!(snapshots[0], (1, 1));
        assert_eq!(snapshots[1], (2, 2));
        assert_eq!(snapshots[2], (1, 1));
    }

    #[test]
    fn selective_reload_only_rescans_changed_root() {
        let tmp = tempdir().unwrap();
        let maya_root = tmp.path().join("maya");
        let blender_root = tmp.path().join("blender");
        fs::create_dir_all(&maya_root).unwrap();
        fs::create_dir_all(&blender_root).unwrap();
        write_skill(&maya_root, "maya-rig");
        write_skill(&blender_root, "blender-mesh");

        let watcher = SkillWatcher::new(Duration::from_millis(30)).unwrap();
        watcher.watch(&maya_root).unwrap();
        watcher.watch(&blender_root).unwrap();
        assert_eq!(watcher.skill_count(), 2);

        let maya_canon = super::super::inner::canonicalize_for_match(&maya_root);
        let blender_canon = super::super::inner::canonicalize_for_match(&blender_root);
        assert_eq!(
            watcher
                .inner
                .root_scan_counts
                .read()
                .get(&maya_canon)
                .copied(),
            Some(1)
        );
        assert_eq!(
            watcher
                .inner
                .root_scan_counts
                .read()
                .get(&blender_canon)
                .copied(),
            Some(1)
        );

        // Add a new skill in maya_root and simulate a targeted notify event.
        write_skill(&maya_root, "maya-anim");
        watcher
            .inner
            .mark_event_paths(&[maya_root.join("maya-anim").join(SKILL_METADATA_FILE)]);

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while watcher.skill_count() < 3 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(watcher.skill_count(), 3);
        assert_eq!(
            watcher
                .inner
                .root_scan_counts
                .read()
                .get(&maya_canon)
                .copied(),
            Some(2),
            "changed maya_root must be rescanned once"
        );
        assert_eq!(
            watcher
                .inner
                .root_scan_counts
                .read()
                .get(&blender_canon)
                .copied(),
            Some(1),
            "unchanged blender_root must NOT be rescanned"
        );

        // Unwatch maya_root -> zero disk scans on blender_root, blender-mesh remains.
        assert!(watcher.unwatch(&maya_root));
        assert_eq!(watcher.skill_count(), 1);
        assert_eq!(watcher.skills()[0].name, "blender-mesh");
        assert_eq!(
            watcher
                .inner
                .root_scan_counts
                .read()
                .get(&blender_canon)
                .copied(),
            Some(1)
        );
    }

    #[test]
    fn concurrent_watch_and_unwatch_same_path_consistent_no_deadlock() {
        let tmp = tempdir().unwrap();
        let skills_dir = tmp.path().join("shared_skills");
        fs::create_dir_all(&skills_dir).unwrap();
        write_skill(&skills_dir, "maya-watch");
        write_skill(&skills_dir, "photoshop-watch");

        let watcher = Arc::new(SkillWatcher::new(Duration::from_millis(30)).unwrap());
        watcher.on_reload({
            let w = Arc::downgrade(&watcher);
            move || {
                if let Some(w) = w.upgrade() {
                    let _ = w.skills();
                    let _ = w.watched_paths();
                }
            }
        });

        for round in 0..20 {
            let barrier = Arc::new(std::sync::Barrier::new(3));

            let w_watch = Arc::clone(&watcher);
            let b_watch = Arc::clone(&barrier);
            let p_watch = skills_dir.clone();
            let t_watch = std::thread::spawn(move || {
                b_watch.wait();
                w_watch.watch(&p_watch).unwrap();
            });

            let w_unwatch = Arc::clone(&watcher);
            let b_unwatch = Arc::clone(&barrier);
            let p_unwatch = skills_dir.clone();
            let t_unwatch = std::thread::spawn(move || {
                b_unwatch.wait();
                let _ = w_unwatch.unwatch(&p_unwatch);
            });

            let w_read = Arc::clone(&watcher);
            let b_read = Arc::clone(&barrier);
            let t_read = std::thread::spawn(move || {
                b_read.wait();
                for _ in 0..30 {
                    let _ = w_read.skills();
                    let _ = w_read.watched_paths();
                    let _ = w_read.skill_count();
                }
            });

            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            for handle in [t_watch, t_unwatch, t_read] {
                while !handle.is_finished() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "round {round}: deadlock detected in concurrent watch/unwatch"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                handle.join().expect("watcher worker panicked");
            }

            let watched = watcher.watched_paths();
            let skills = watcher.skills();
            assert_eq!(
                watched.is_empty(),
                skills.is_empty(),
                "round {round}: watched_paths={watched:?} diverged from skills={skills:?}"
            );
            if !watched.is_empty() {
                assert_eq!(skills.len(), 2);
                assert!(watcher.unwatch(&skills_dir));
                assert!(watcher.watched_paths().is_empty());
                assert!(watcher.skills().is_empty());
            }
        }
    }
}

mod test_dcc_identity {
    use super::*;

    fn write_skill_with_dcc(dir: &Path, name: &str, dcc: &str) {
        let skill_dir = dir.join(name);
        fs::create_dir_all(&skill_dir).unwrap();
        let content = format!(
            "---\nname: {name}\ndescription: test skill\nmetadata:\n  dcc-mcp:\n    dcc: {dcc}\n---\n# {name}\n\nTest skill.",
        );
        fs::write(skill_dir.join(SKILL_METADATA_FILE), &content).unwrap();
    }

    #[test]
    fn same_name_skills_from_different_dccs_are_kept() {
        let tmp = tempdir().unwrap();
        let maya_root = tmp.path().join("maya");
        let blender_root = tmp.path().join("blender");
        fs::create_dir_all(&maya_root).unwrap();
        fs::create_dir_all(&blender_root).unwrap();
        write_skill_with_dcc(&maya_root, "export", "maya");
        write_skill_with_dcc(&blender_root, "export", "blender");

        let watcher = SkillWatcher::new(Duration::from_millis(10)).unwrap();
        watcher.watch(&maya_root).unwrap();
        watcher.watch(&blender_root).unwrap();

        let skills = watcher.skills();
        assert_eq!(
            skills.len(),
            2,
            "same-name skills from different DCCs must both survive dedup: {skills:?}"
        );
        assert!(skills.iter().any(|s| s.dcc == "maya"));
        assert!(skills.iter().any(|s| s.dcc == "blender"));
    }
}
