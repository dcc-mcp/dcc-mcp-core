use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use dcc_mcp_job::job::{JobGcConfig, JobManager, JobPersistenceState, JobProgress, JobStatus};
use dcc_mcp_job::job_storage::{
    InMemoryStorage, JobFilter, JobStorage, JobStorageError, PersistedJob,
};
use serde_json::{Value, json};

fn run_with_timeout<F>(timeout: Duration, label: &str, f: F)
where
    F: FnOnce() + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    let handle = thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(timeout)
        .unwrap_or_else(|_| panic!("{label} timed out after {timeout:?} (possible deadlock)"));
    handle.join().expect("test worker panicked");
}

#[derive(Debug)]
struct BlockingPutStorage {
    entered: mpsc::SyncSender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl JobStorage for BlockingPutStorage {
    fn put(&self, _job: &dcc_mcp_job::job::Job) -> Result<(), JobStorageError> {
        let _ = self.entered.send(());
        let _ = self.release.lock().unwrap().recv();
        Ok(())
    }

    fn get(&self, _job_id: &str) -> Result<Option<dcc_mcp_job::job::Job>, JobStorageError> {
        Ok(None)
    }

    fn list(&self, _filter: JobFilter) -> Result<Vec<dcc_mcp_job::job::Job>, JobStorageError> {
        Ok(Vec::new())
    }

    fn update_status(
        &self,
        _job_id: &str,
        _status: JobStatus,
        _at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), JobStorageError> {
        Ok(())
    }

    fn delete_older_than(
        &self,
        _cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, JobStorageError> {
        Ok(0)
    }
}

#[derive(Debug)]
struct BlockingDeleteStorage {
    delete_entered: mpsc::SyncSender<()>,
    delete_release: Mutex<mpsc::Receiver<()>>,
}

impl JobStorage for BlockingDeleteStorage {
    fn put(&self, _job: &dcc_mcp_job::job::Job) -> Result<(), JobStorageError> {
        Ok(())
    }

    fn get(&self, _job_id: &str) -> Result<Option<dcc_mcp_job::job::Job>, JobStorageError> {
        Ok(None)
    }

    fn list(&self, _filter: JobFilter) -> Result<Vec<dcc_mcp_job::job::Job>, JobStorageError> {
        Ok(Vec::new())
    }

    fn update_status(
        &self,
        _job_id: &str,
        _status: JobStatus,
        _at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), JobStorageError> {
        Ok(())
    }

    fn delete_older_than(
        &self,
        _cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, JobStorageError> {
        let _ = self.delete_entered.send(());
        let _ = self.delete_release.lock().unwrap().recv();
        Ok(1)
    }

    fn delete_terminal_by_ids(&self, job_ids: &[String]) -> Result<u64, JobStorageError> {
        let _ = self.delete_entered.send(());
        let _ = self.delete_release.lock().unwrap().recv();
        Ok(job_ids.len() as u64)
    }
}

#[test]
fn reentrant_subscriber_across_all_transitions_never_deadlocks() {
    run_with_timeout(
        Duration::from_secs(5),
        "reentrant_subscriber_all_transitions",
        || {
            let storage = InMemoryStorage::shared();
            let jobs = Arc::new(JobManager::with_storage(storage));
            let reentered = Arc::new(AtomicUsize::new(0));

            let jobs_sub = Arc::clone(&jobs);
            let reentered_sub = Arc::clone(&reentered);
            jobs.subscribe(move |event| {
                // Only recurse on top-level multi-DCC jobs so child creation stays bounded.
                if event.tool_name.starts_with("reentrant::") {
                    return;
                }
                reentered_sub.fetch_add(1, Ordering::SeqCst);
                match event.status {
                    JobStatus::Pending => {
                        // Mutate the newly created job from inside its Pending subscriber!
                        jobs_sub.set_output(
                            &event.id,
                            Some(dcc_mcp_job::job::JobOutputTarget {
                                dir: "/tmp/renders".to_string(),
                                extensions: vec!["exr".to_string()],
                            }),
                        );
                        // Also create colliding-shard jobs across all DashMap shards.
                        for i in 0..64 {
                            let _ = jobs_sub.create(format!("reentrant::shard_{i}"));
                        }
                    }
                    JobStatus::Running => {
                        let child =
                            jobs_sub.create_with_parent("reentrant::child", Some(event.id.clone()));
                        let child_id = child.read().id.clone();
                        let _ = jobs_sub.start(&child_id);
                        let _ = jobs_sub.complete(&child_id, json!({"child": true}));
                        let _ = jobs_sub.gc_stale(chrono::Duration::hours(24));
                    }
                    JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled => {
                        let _ = jobs_sub.gc_stale(chrono::Duration::hours(24));
                        let _ = jobs_sub.create("reentrant::post_terminal");
                    }
                    JobStatus::Interrupted => {}
                }
            });

            // Exercise Pending -> Running -> Progress -> Completed
            let maya = jobs.create("maya__render_frame");
            let maya_id = maya.read().id.clone();
            assert_eq!(jobs.start(&maya_id), Some(()));
            assert_eq!(
                jobs.update_progress(
                    &maya_id,
                    JobProgress {
                        current: 1,
                        total: 2,
                        message: Some("rendering".into()),
                    }
                ),
                Some(())
            );
            assert_eq!(jobs.complete(&maya_id, json!({"frames": 2})), Some(()));

            // Exercise Pending -> Running -> Failed
            let houdini = jobs.create("houdini__cook_pyro");
            let houdini_id = houdini.read().id.clone();
            assert_eq!(jobs.start(&houdini_id), Some(()));
            assert_eq!(jobs.fail(&houdini_id, "oom"), Some(()));

            // Exercise Pending -> Running -> Cancel -> AcknowledgeCancel
            let blender = jobs.create("blender__cycles_bake");
            let blender_id = blender.read().id.clone();
            assert_eq!(jobs.start(&blender_id), Some(()));
            assert_eq!(jobs.cancel(&blender_id), Some(()));
            assert_eq!(jobs.acknowledge_cancel(&blender_id), Some(()));

            assert!(reentered.load(Ordering::SeqCst) >= 9);
        },
    );
}

#[test]
fn dashmap_shard_remains_unlocked_during_blocking_storage_put() {
    run_with_timeout(
        Duration::from_secs(5),
        "dashmap_unlocked_during_blocking_put",
        || {
            let (entered_tx, entered_rx) = mpsc::sync_channel(1);
            let (release_tx, release_rx) = mpsc::sync_channel(1);
            let storage = Arc::new(BlockingPutStorage {
                entered: entered_tx,
                release: Mutex::new(release_rx),
            });
            let jobs = Arc::new(JobManager::with_offloaded_storage(storage));

            let blocker = jobs.create("photoshop__export_psd");
            let blocker_id = blocker.read().id.clone();

            entered_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("BlockingPutStorage did not enter put");

            // Create 32 jobs (within PERSISTENCE_QUEUE_CAPACITY=64) and inspect
            // the blocked job while persistence I/O is stalled.
            for i in 0..32 {
                let h = jobs.create(format!("maya__probe_{i}"));
                let id = h.read().id.clone();
                assert!(jobs.get(&id).is_some());
            }
            assert!(jobs.get(&blocker_id).is_some());
            assert_eq!(jobs.list().len(), 33);

            release_tx.send(()).unwrap();
        },
    );
}

#[test]
fn dashmap_and_job_rwlock_unlocked_while_subscriber_blocks_in_emit() {
    run_with_timeout(
        Duration::from_secs(5),
        "dashmap_and_rwlock_unlocked_in_emit",
        || {
            let (sub_entered_tx, sub_entered_rx) = mpsc::sync_channel(1);
            let (sub_release_tx, sub_release_rx) = mpsc::sync_channel(1);
            let sub_release = Arc::new(Mutex::new(sub_release_rx));

            let jobs = Arc::new(JobManager::new());
            jobs.subscribe(move |event| {
                if event.tool_name == "maya__blocked_emit" && event.status == JobStatus::Running {
                    let _ = sub_entered_tx.send(());
                    let _ = sub_release.lock().unwrap().recv();
                }
            });

            let blocker = jobs.create("maya__blocked_emit");
            let blocker_id = blocker.read().id.clone();

            let jobs_bg = Arc::clone(&jobs);
            let blocker_bg = blocker_id.clone();
            let worker = thread::spawn(move || {
                jobs_bg.start(&blocker_bg).unwrap();
            });

            sub_entered_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("subscriber did not enter emit");

            // While worker is blocked inside `emit` for `blocker_id`, another thread
            // mutating 256 jobs (guaranteed to collide with every DashMap shard) AND
            // mutating/reading `blocker_id` itself must proceed without deadlock.
            for i in 0..256 {
                let h = jobs.create(format!("blender__probe_{i}"));
                let id = h.read().id.clone();
                jobs.start(&id).unwrap();
                jobs.complete(&id, json!({"i": i})).unwrap();
            }
            assert!(jobs.get(&blocker_id).is_some());
            assert_eq!(jobs.cancel(&blocker_id), Some(()));

            sub_release_tx.send(()).unwrap();
            worker.join().unwrap();
        },
    );
}

#[test]
fn arc_value_sharing_and_serde_parity_zero_deep_clone() {
    let payload: Value = json!({
        "dcc": "maya",
        "scene": "hero_rig.ma",
        "meshes": (0..1024).map(|i| json!({"id": i, "verts": [i, i + 1, i + 2]})).collect::<Vec<_>>(),
    });
    let shared = Arc::new(payload.clone());

    let jobs = JobManager::new();
    let handle = jobs.create("maya__export_scene");
    let id = handle.read().id.clone();
    jobs.start(&id).unwrap();
    jobs.complete(&id, Arc::clone(&shared)).unwrap();

    let job_guard = handle.read();
    let job_arc = job_guard.result.as_ref().expect("result present");
    assert!(
        Arc::ptr_eq(&shared, job_arc),
        "complete(Arc<Value>) must reuse caller Arc"
    );

    let cloned_job = job_guard.clone();
    assert!(
        Arc::ptr_eq(job_arc, cloned_job.result.as_ref().unwrap()),
        "Job::clone must share Arc<Value>"
    );

    let persisted = PersistedJob::from_job(&job_guard);
    assert!(
        Arc::ptr_eq(job_arc, persisted.result.as_ref().unwrap()),
        "PersistedJob::from_job must share Arc<Value>"
    );
    let rehydrated = persisted.to_job();
    assert!(
        Arc::ptr_eq(job_arc, rehydrated.result.as_ref().unwrap()),
        "PersistedJob::to_job must share Arc<Value>"
    );

    // JSON serialization parity
    let serialized = serde_json::to_value(&*job_guard).expect("Job serializes cleanly");
    assert_eq!(serialized["result"], payload);
    let status_json = job_guard.to_status_json();
    assert_eq!(status_json["result"], payload);

    // None result omitted on Job serde, null on status JSON
    let pending = jobs.create("blender__render");
    let pending_json = serde_json::to_value(&*pending.read()).unwrap();
    assert!(pending_json.get("result").is_none());
    assert!(pending.read().to_status_json()["result"].is_null());
}

#[cfg(feature = "job-persist-sqlite")]
#[test]
fn sqlite_roundtrip_preserves_arc_result_json() {
    use dcc_mcp_job::job_storage::SqliteStorage;

    let store = Arc::new(SqliteStorage::open_in_memory().unwrap());
    let jobs = JobManager::with_storage(store.clone());
    let h = jobs.create("unreal__movie_queue");
    let id = h.read().id.clone();
    let expected = json!({"sequence": "/Game/Shots/SH010", "frames": [1001, 1002, 1003]});
    jobs.start(&id).unwrap();
    jobs.complete(&id, expected.clone()).unwrap();

    let got = store.get(&id).unwrap().expect("row persisted in sqlite");
    assert_eq!(got.result.as_deref(), Some(&expected));
}

#[test]
fn automatic_ttl_gc_evicts_only_terminal_jobs() {
    let gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_millis(40)),
        max_terminal_jobs: None,
        gc_interval: Duration::from_millis(15),
    };
    let jobs = JobManager::with_gc_config(gc_cfg);

    let running = jobs.create("maya__interactive_viewport");
    let running_id = running.read().id.clone();
    jobs.start(&running_id).unwrap();

    let pending = jobs.create("photoshop__queued_export");
    let pending_id = pending.read().id.clone();

    let mut terminal_ids = Vec::new();
    for tool in [
        "maya__render",
        "blender__bake",
        "houdini__sim",
        "photoshop__export",
    ] {
        let h = jobs.create(tool);
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, json!({"tool": tool})).unwrap();
        terminal_ids.push(id);
    }

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if terminal_ids.iter().all(|id| jobs.get(id).is_none()) {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    for id in &terminal_ids {
        assert!(
            jobs.get(id).is_none(),
            "expired terminal job {id} must be evicted by background TTL GC"
        );
    }
    assert!(
        jobs.get(&running_id).is_some(),
        "Running job must not be evicted"
    );
    assert!(
        jobs.get(&pending_id).is_some(),
        "Pending job must not be evicted"
    );
}

#[cfg(feature = "job-persist-sqlite")]
#[test]
fn automatic_cap_gc_evicts_oldest_terminal_jobs_and_syncs_sqlite() {
    use dcc_mcp_job::job_storage::SqliteStorage;

    let store = Arc::new(SqliteStorage::open_in_memory().unwrap());

    // Seed the 25 older completed jobs before constructing the offloaded
    // JobManager under test so we never race direct `store.put` writes
    // against an active offloaded PersistenceWriter queue.
    let mut completed_ids = Vec::with_capacity(35);
    let base_time = chrono::Utc::now() - chrono::Duration::seconds(100);
    {
        let seed_jobs = JobManager::new();
        for idx in 0..25usize {
            let tool = match idx % 3 {
                0 => "maya__bake_rig",
                1 => "houdini__cook_pyro",
                _ => "unreal__movie_queue",
            };
            let h = seed_jobs.create(tool);
            let id = h.read().id.clone();
            seed_jobs.start(&id).unwrap();
            seed_jobs.complete(&id, json!({"idx": idx})).unwrap();
            let ts = base_time + chrono::Duration::milliseconds((idx as i64) * 10);
            {
                let mut guard = h.write();
                guard.created_at = ts;
                guard.updated_at = ts;
                guard.completed_at = Some(ts);
            }
            store.put(&h.read()).unwrap();
            completed_ids.push(id);
        }
    }

    let gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(10),
        gc_interval: Duration::from_secs(60),
    };
    let jobs = JobManager::with_storage_and_gc_config(store.clone(), false, gc_cfg);
    assert_eq!(jobs.recover_from_storage().unwrap(), 0);

    let active_running = jobs.create("maya__live_session");
    let active_running_id = active_running.read().id.clone();
    jobs.start(&active_running_id).unwrap();
    let active_pending = jobs.create("unreal__queued_shot");
    let active_pending_id = active_pending.read().id.clone();

    for idx in 25..35usize {
        let tool = match idx % 3 {
            0 => "maya__bake_rig",
            1 => "houdini__cook_pyro",
            _ => "unreal__movie_queue",
        };
        let h = jobs.create(tool);
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, json!({"idx": idx})).unwrap();
        completed_ids.push(id);
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if jobs.list().len() == 12 && store.list(JobFilter::default()).unwrap().len() == 12 {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        jobs.persistence_status().state,
        JobPersistenceState::Healthy
    );
    assert_eq!(
        jobs.list().len(),
        12,
        "expected 10 newest terminal + 2 active jobs"
    );

    // Oldest 25 must be evicted from both in-memory map and SQLite.
    for old_id in &completed_ids[..25] {
        assert!(
            jobs.get(old_id).is_none(),
            "oldest job {old_id} should be evicted"
        );
        assert!(
            store.get(old_id).unwrap().is_none(),
            "oldest job {old_id} should be deleted from SQLite"
        );
    }
    // Newest 10 + 2 active must survive in both memory and SQLite.
    for kept_id in &completed_ids[25..] {
        assert!(
            jobs.get(kept_id).is_some(),
            "newest job {kept_id} must remain"
        );
        assert!(
            store.get(kept_id).unwrap().is_some(),
            "newest job {kept_id} must remain in SQLite"
        );
    }
    assert!(jobs.get(&active_running_id).is_some());
    assert!(jobs.get(&active_pending_id).is_some());
    assert_eq!(store.list(JobFilter::default()).unwrap().len(), 12);
}

#[test]
fn high_throughput_concurrent_gc_stress_test() {
    run_with_timeout(
        Duration::from_secs(15),
        "high_throughput_concurrent_gc_stress",
        || {
            let gc_cfg = JobGcConfig {
                terminal_ttl: Some(Duration::from_secs(3600)),
                max_terminal_jobs: Some(64),
                gc_interval: Duration::from_millis(10),
            };
            let jobs = Arc::new(JobManager::with_gc_config(gc_cfg));
            let events_seen = Arc::new(AtomicUsize::new(0));
            let events_sub = Arc::clone(&events_seen);
            jobs.subscribe(move |_| {
                events_sub.fetch_add(1, Ordering::Relaxed);
            });

            let active_running = jobs.create("houdini__long_sim");
            let active_running_id = active_running.read().id.clone();
            jobs.start(&active_running_id).unwrap();

            let n_producers = 8usize;
            let per_producer = 500usize;
            let start_barrier = Arc::new(Barrier::new(n_producers + 2));
            let stop_readers = Arc::new(std::sync::atomic::AtomicBool::new(false));

            let mut producer_handles = Vec::with_capacity(n_producers);
            for t in 0..n_producers {
                let jobs = Arc::clone(&jobs);
                let barrier = Arc::clone(&start_barrier);
                producer_handles.push(thread::spawn(move || {
                    barrier.wait();
                    for i in 0..per_producer {
                        let h = jobs.create(format!("dcc_{t}__task_{i}"));
                        let id = h.read().id.clone();
                        jobs.start(&id);
                        jobs.complete(&id, json!({"thread": t, "idx": i, "items": [1, 2, 3]}));
                    }
                }));
            }

            let mut reader_handles = Vec::with_capacity(2);
            for _ in 0..2 {
                let jobs = Arc::clone(&jobs);
                let barrier = Arc::clone(&start_barrier);
                let stop = Arc::clone(&stop_readers);
                reader_handles.push(thread::spawn(move || {
                    barrier.wait();
                    while !stop.load(Ordering::Relaxed) {
                        let list = jobs.list();
                        for h in list.iter().take(8) {
                            let _ = h.read().to_status_json();
                        }
                        thread::yield_now();
                    }
                }));
            }

            for h in producer_handles {
                h.join().expect("producer panicked");
            }
            stop_readers.store(true, Ordering::Relaxed);
            for h in reader_handles {
                h.join().expect("reader panicked");
            }

            // Background GC converges terminal count <= 64 (plus 1 active running job = 65).
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if jobs.list().len() <= 65 {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(
                jobs.list().len() <= 65,
                "expected <= 65 jobs after stress GC, got {}",
                jobs.list().len()
            );
            assert!(jobs.get(&active_running_id).is_some());
            assert_eq!(
                events_seen.load(Ordering::Relaxed),
                n_producers * per_producer * 3 + 2
            );
        },
    );
}

#[test]
fn gc_drop_is_bounded_and_preserves_rows_when_delete_blocks() {
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let storage = Arc::new(BlockingDeleteStorage {
        delete_entered: entered_tx,
        delete_release: Mutex::new(release_rx),
    });
    let gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(1),
        gc_interval: Duration::from_millis(10),
    };
    let jobs = JobManager::with_storage_and_gc_config(storage, false, gc_cfg);

    for i in 0..3 {
        let h = jobs.create(format!("maya__drop_test_{i}"));
        let id = h.read().id.clone();
        jobs.start(&id).unwrap();
        jobs.complete(&id, json!({"i": i})).unwrap();
    }

    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("GC worker should enter blocking delete");

    // While blocked on storage, all 3 rows remain preserved in memory.
    assert_eq!(jobs.list().len(), 3);

    // Dropping JobManager must complete promptly (< 500ms) even while delete is blocked!
    let drop_started = Instant::now();
    drop(jobs);
    let elapsed = drop_started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "JobManager::drop took {elapsed:?}, expected < 500ms"
    );

    let _ = release_tx.send(());
}

#[test]
fn ttl_gc_handles_extreme_durations_without_panic() {
    for ttl in [
        Duration::MAX,
        Duration::from_secs(u64::MAX),
        Duration::from_secs(10_000_000_000_000),
    ] {
        let gc_cfg = JobGcConfig {
            terminal_ttl: Some(ttl),
            max_terminal_jobs: Some(2),
            gc_interval: Duration::from_millis(10),
        };
        let jobs = JobManager::with_gc_config(gc_cfg);
        for (i, tool) in [
            "maya__export_fbx",
            "photoshop__flatten_layers",
            "blender__render_still",
            "houdini__export_vdb",
            "zbrush__decimate",
        ]
        .iter()
        .enumerate()
        {
            let h = jobs.create(*tool);
            let id = h.read().id.clone();
            jobs.start(&id).unwrap();
            jobs.complete(&id, json!({"i": i})).unwrap();
        }

        // Direct sweep and background GcWorker must both survive extreme TTLs.
        let _ = jobs.run_gc();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if jobs.list().len() <= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            jobs.list().len() <= 2,
            "cap GC must still enforce <= 2 jobs with extreme ttl {ttl:?}"
        );
        assert_eq!(jobs.gc_stale(chrono::Duration::MAX), 0);
        let _ = jobs.gc_stale(chrono::Duration::MIN);
    }
}

#[cfg(feature = "job-persist-sqlite")]
#[test]
fn offloaded_sqlite_burst_120_jobs_avoids_queue_full_and_syncs_cap_gc() {
    use dcc_mcp_job::job_storage::SqliteStorage;

    let store = Arc::new(SqliteStorage::open_in_memory().unwrap());
    let gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(18),
        gc_interval: Duration::from_millis(20),
    };
    let jobs = Arc::new(JobManager::with_storage_and_gc_config(
        store.clone(),
        false,
        gc_cfg,
    ));

    let barrier = Arc::new(Barrier::new(4));
    let tools = [
        "maya__rig_build",
        "photoshop__batch_export",
        "houdini__cache_sim",
        "unreal__render_movie",
    ];
    let handles: Vec<_> = (0..4usize)
        .map(|worker_idx| {
            let jobs = Arc::clone(&jobs);
            let barrier = Arc::clone(&barrier);
            let tool = tools[worker_idx];
            thread::spawn(move || {
                barrier.wait();
                for i in 0..30usize {
                    let h = jobs.create(format!("{tool}_{i}"));
                    let id = h.read().id.clone();
                    jobs.start(&id).unwrap();
                    jobs.complete(&id, json!({"worker": worker_idx, "i": i}))
                        .unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("burst worker panicked");
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let mem_len = jobs.list().len();
        let db_len = store.list(JobFilter::default()).unwrap().len();
        if mem_len <= 18 && db_len == mem_len {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(
        jobs.persistence_status().state,
        JobPersistenceState::Healthy
    );
    let mem_len = jobs.list().len();
    let db_len = store.list(JobFilter::default()).unwrap().len();
    assert!(mem_len <= 18, "expected <= 18 retained jobs, got {mem_len}");
    assert_eq!(db_len, mem_len, "SQLite count must match in-memory count");
}

#[test]
fn auto_gc_bounds_in_memory_jobs_when_persistence_disabled() {
    #[derive(Debug)]
    struct ReadonlyCountingStorage {
        delete_calls: Arc<AtomicUsize>,
    }

    impl JobStorage for ReadonlyCountingStorage {
        fn put(&self, _job: &dcc_mcp_job::job::Job) -> Result<(), JobStorageError> {
            Err(JobStorageError::Backend(
                "attempt to write a readonly database".to_string(),
            ))
        }

        fn get(&self, _job_id: &str) -> Result<Option<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(None)
        }

        fn list(&self, _filter: JobFilter) -> Result<Vec<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(Vec::new())
        }

        fn update_status(
            &self,
            _job_id: &str,
            _status: JobStatus,
            _at: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), JobStorageError> {
            Ok(())
        }

        fn delete_older_than(
            &self,
            _cutoff: chrono::DateTime<chrono::Utc>,
        ) -> Result<u64, JobStorageError> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }

        fn delete_terminal_by_ids(&self, _job_ids: &[String]) -> Result<u64, JobStorageError> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }
    }

    #[derive(Debug)]
    struct QueueFullCountingStorage {
        entered: mpsc::SyncSender<()>,
        release: Mutex<mpsc::Receiver<()>>,
        delete_calls: Arc<AtomicUsize>,
    }

    impl JobStorage for QueueFullCountingStorage {
        fn put(&self, _job: &dcc_mcp_job::job::Job) -> Result<(), JobStorageError> {
            let _ = self.entered.send(());
            let _ = self.release.lock().unwrap().recv();
            Ok(())
        }

        fn get(&self, _job_id: &str) -> Result<Option<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(None)
        }

        fn list(&self, _filter: JobFilter) -> Result<Vec<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(Vec::new())
        }

        fn update_status(
            &self,
            _job_id: &str,
            _status: JobStatus,
            _at: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), JobStorageError> {
            Ok(())
        }

        fn delete_older_than(
            &self,
            _cutoff: chrono::DateTime<chrono::Utc>,
        ) -> Result<u64, JobStorageError> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }

        fn delete_terminal_by_ids(&self, _job_ids: &[String]) -> Result<u64, JobStorageError> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }
    }

    // 1) Disabled via "readonly" put failures: auto-GC bounds memory with 0 delete calls,
    //    while explicit cleanup_older_than_hours stays fail-closed (returns 0).
    let ro_deletes = Arc::new(AtomicUsize::new(0));
    let ro_gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(3),
        gc_interval: Duration::from_millis(15),
    };
    let ro_jobs = JobManager::with_storage_and_gc_config(
        Arc::new(ReadonlyCountingStorage {
            delete_calls: Arc::clone(&ro_deletes),
        }),
        true,
        ro_gc_cfg,
    );
    for i in 0..3 {
        let _ = ro_jobs.create(format!("maya__trip_readonly_{i}"));
    }
    assert_eq!(
        ro_jobs.persistence_status().state,
        JobPersistenceState::Disabled
    );
    assert_eq!(
        ro_jobs.persistence_status().last_error_kind.as_deref(),
        Some("readonly")
    );

    for i in 0..10 {
        let h = ro_jobs.create(format!("photoshop__readonly_burst_{i}"));
        let id = h.read().id.clone();
        ro_jobs.start(&id).unwrap();
        ro_jobs.complete(&id, json!({"i": i})).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let terminal_count = ro_jobs
            .list()
            .into_iter()
            .filter(|h| h.read().status.is_terminal())
            .count();
        if terminal_count <= 3 {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    let ro_terminal_left = ro_jobs
        .list()
        .into_iter()
        .filter(|h| h.read().status.is_terminal())
        .count();
    assert!(
        ro_terminal_left <= 3,
        "readonly-disabled manager must still bound terminal jobs <= 3, got {ro_terminal_left}"
    );
    assert_eq!(ro_jobs.cleanup_older_than_hours(0), 0);
    assert_eq!(ro_deletes.load(Ordering::SeqCst), 0);

    // 2) Disabled via "queue_full": auto-GC bounds memory with 0 delete calls,
    //    while explicit cleanup_older_than_hours stays fail-closed (returns 0).
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let qf_deletes = Arc::new(AtomicUsize::new(0));
    let qf_gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(3),
        gc_interval: Duration::from_millis(15),
    };
    let qf_jobs = JobManager::with_storage_and_gc_config(
        Arc::new(QueueFullCountingStorage {
            entered: entered_tx,
            release: Mutex::new(release_rx),
            delete_calls: Arc::clone(&qf_deletes),
        }),
        false,
        qf_gc_cfg,
    );
    let first = qf_jobs.create("blender__blocker");
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should enter blocking put");

    let mut extra_ids = Vec::new();
    for i in 0..=1024usize {
        let h = qf_jobs.create(format!("blender__flood_{i}"));
        if i < 12 {
            extra_ids.push(h.read().id.clone());
        }
        if qf_jobs.persistence_status().state == JobPersistenceState::Disabled {
            break;
        }
    }
    let _ = release_tx.send(());
    assert_eq!(
        qf_jobs.persistence_status().state,
        JobPersistenceState::Disabled
    );
    assert_eq!(
        qf_jobs.persistence_status().last_error_kind.as_deref(),
        Some("queue_full")
    );
    let first_id = first.read().id.clone();
    extra_ids.push(first_id);
    for (idx, id) in extra_ids.iter().enumerate() {
        qf_jobs.start(id).unwrap();
        qf_jobs.complete(id, json!({"idx": idx})).unwrap();
    }

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let terminal_count = qf_jobs
            .list()
            .into_iter()
            .filter(|h| h.read().status.is_terminal())
            .count();
        if terminal_count <= 3 {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    let qf_terminal_left = qf_jobs
        .list()
        .into_iter()
        .filter(|h| h.read().status.is_terminal())
        .count();
    assert!(
        qf_terminal_left <= 3,
        "queue_full-disabled manager must still bound terminal jobs <= 3, got {qf_terminal_left}"
    );
    assert_eq!(qf_jobs.cleanup_older_than_hours(0), 0);
    assert_eq!(qf_deletes.load(Ordering::SeqCst), 0);
}

/// A terminal Put must be enqueued on the shared persistence channel before
/// GC can observe the terminal job. Otherwise the GC worker can enqueue
/// `delete_terminal_by_ids` first; FIFO processing then applies the delete and
/// the later Put re-inserts the row, so an evicted job reappears after restart.
#[test]
fn concurrent_terminal_completion_never_lets_gc_delete_precede_put() {
    #[derive(Debug, Default)]
    struct OrderObservingStorage {
        terminal_puts: std::sync::Mutex<std::collections::HashSet<String>>,
        violations: AtomicUsize,
    }

    impl JobStorage for OrderObservingStorage {
        fn put(&self, job: &dcc_mcp_job::job::Job) -> Result<(), JobStorageError> {
            if job.status.is_terminal() {
                self.terminal_puts.lock().unwrap().insert(job.id.clone());
            }
            Ok(())
        }
        fn get(&self, _job_id: &str) -> Result<Option<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(None)
        }
        fn list(&self, _filter: JobFilter) -> Result<Vec<dcc_mcp_job::job::Job>, JobStorageError> {
            Ok(Vec::new())
        }
        fn update_status(
            &self,
            _job_id: &str,
            _status: JobStatus,
            _at: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), JobStorageError> {
            Ok(())
        }
        fn delete_older_than(
            &self,
            _cutoff: chrono::DateTime<chrono::Utc>,
        ) -> Result<u64, JobStorageError> {
            Ok(0)
        }
        fn delete_terminal_by_ids(&self, job_ids: &[String]) -> Result<u64, JobStorageError> {
            let seen = self.terminal_puts.lock().unwrap();
            for id in job_ids {
                if !seen.contains(id) {
                    self.violations.fetch_add(1, Ordering::SeqCst);
                }
            }
            Ok(job_ids.len() as u64)
        }
    }

    let storage = Arc::new(OrderObservingStorage::default());
    let gc_cfg = JobGcConfig {
        terminal_ttl: Some(Duration::from_secs(3600)),
        max_terminal_jobs: Some(4),
        gc_interval: Duration::from_millis(1),
    };
    let jobs = Arc::new(JobManager::with_storage_and_gc_config(
        Arc::clone(&storage) as Arc<dyn JobStorage>,
        false,
        gc_cfg,
    ));

    let barrier = Arc::new(Barrier::new(8));
    let mut workers = Vec::new();
    for thread_idx in 0..8usize {
        let jobs = Arc::clone(&jobs);
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            barrier.wait();
            for idx in 0..40usize {
                let handle = jobs.create(format!("maya__order_{thread_idx}_{idx}"));
                let id = handle.read().id.clone();
                jobs.start(&id).unwrap();
                jobs.complete(&id, json!({"thread": thread_idx, "idx": idx}))
                    .unwrap();
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if jobs
            .list()
            .iter()
            .filter(|h| h.read().status.is_terminal())
            .count()
            <= 4
        {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(100));

    assert_eq!(
        storage.violations.load(Ordering::SeqCst),
        0,
        "GC enqueued a terminal delete before the job's completion Put was persisted"
    );
}
