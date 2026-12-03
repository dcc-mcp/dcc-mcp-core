//! Python bindings for [`SkillWatcher`].
//!
//! Only compiled when the `python-bindings` Cargo feature is enabled.

use std::time::Duration;

use pyo3::prelude::*;
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::{gen_stub_pyclass, gen_stub_pymethods};

use dcc_mcp_models::SkillMetadata;

use crate::watcher::SkillWatcher;

/// Python-facing wrapper for [`SkillWatcher`].
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[pyclass(name = "SkillWatcher")]
pub struct PySkillWatcher {
    inner: Option<SkillWatcher>,
}

impl Drop for PySkillWatcher {
    fn drop(&mut self) {
        let Some(watcher) = self.inner.take() else {
            return;
        };
        // Detach the GIL before dropping `SkillWatcher` (which wakes and joins
        // the background debounce thread that may be running `on_reload`
        // Python callbacks via `Python::try_attach`).
        //
        // Using `Python::try_attach` directly is `abi3-py38` compatible (unlike
        // `PyGILState_Check`, which is excluded from Python's Limited API).
        // When dropped from Python (`tp_dealloc`, `gc.collect`, `atexit`, or
        // PyO3's deferred reference pool), PyO3's thread-local attach count is
        // already > 0 so `try_attach` assumes attachment without calling
        // `PyGILState_Ensure` and `py.detach` releases the GIL for the join.
        // When Python is uninitialized or finalizing, `try_attach` returns
        // `None` and `drop(slot)` cleans up directly.
        let mut slot = Some(watcher);
        let _ = Python::try_attach(|py| {
            let w = slot.take();
            py.detach(move || drop(w));
        });
        drop(slot);
    }
}

#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pymethods]
impl PySkillWatcher {
    /// Create a new SkillWatcher.
    ///
    /// Args:
    ///     debounce_ms: Milliseconds to wait before reloading after a change
    ///                  (default: 300).
    #[new]
    #[pyo3(signature = (debounce_ms=300))]
    pub fn new(debounce_ms: u64) -> pyo3::PyResult<Self> {
        let watcher = SkillWatcher::new(Duration::from_millis(debounce_ms))
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
        Ok(Self {
            inner: Some(watcher),
        })
    }

    /// Start watching *path* for skill changes.
    ///
    /// An immediate reload is performed so skills are available without waiting
    /// for a filesystem event.
    ///
    /// Raises:
    ///     RuntimeError: If the path cannot be watched.
    pub fn watch(&self, py: Python<'_>, path: &str) -> pyo3::PyResult<()> {
        let Some(watcher) = self.inner.as_ref() else {
            return Ok(());
        };
        py.detach(|| watcher.watch(path))
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
    }

    /// Stop watching *path*.
    ///
    /// Returns ``True`` if the path was being watched, ``False`` otherwise.
    pub fn unwatch(&self, py: Python<'_>, path: &str) -> bool {
        let Some(watcher) = self.inner.as_ref() else {
            return false;
        };
        py.detach(|| watcher.unwatch(path))
    }

    /// Return the current skill snapshot as a list.
    pub fn skills(&self, py: Python<'_>) -> Vec<SkillMetadata> {
        let Some(watcher) = self.inner.as_ref() else {
            return Vec::new();
        };
        py.detach(|| watcher.skills())
    }

    /// Return the number of loaded skills.
    pub fn skill_count(&self, py: Python<'_>) -> usize {
        self.inner
            .as_ref()
            .map_or(0, |w| py.detach(|| w.skill_count()))
    }

    /// Return the list of watched directory paths.
    pub fn watched_paths(&self, py: Python<'_>) -> Vec<String> {
        let Some(watcher) = self.inner.as_ref() else {
            return Vec::new();
        };
        py.detach(|| {
            watcher
                .watched_paths()
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
    }

    /// Manually trigger a reload.
    pub fn reload(&self, py: Python<'_>) {
        if let Some(watcher) = self.inner.as_ref() {
            py.detach(|| watcher.reload());
        }
    }

    /// Register a callback invoked after every automatic or manual reload.
    pub fn on_reload(&self, py: Python<'_>, callback: Py<PyAny>) -> PyResult<()> {
        if !callback.bind(py).is_callable() {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "reload callback must be callable",
            ));
        }
        if let Some(watcher) = self.inner.as_ref() {
            watcher.on_reload(move || {
                let Some(result) = Python::try_attach(|py| callback.call0(py)) else {
                    tracing::warn!("SkillWatcher reload callback skipped: Python is not attached");
                    return;
                };
                if let Err(err) = result {
                    tracing::error!("SkillWatcher reload callback failed: {err}");
                }
            });
        }
        Ok(())
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        let (skills, paths) = self.inner.as_ref().map_or((0, 0), |w| {
            py.detach(|| (w.skill_count(), w.watched_paths().len()))
        });
        format!("SkillWatcher(skills={skills}, paths={paths})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::tempdir;

    #[test]
    fn dropping_py_skill_watcher_without_python_init_completes_promptly() {
        const CHILD_ENV: &str = "DCC_MCP_TEST_PY_WATCHER_NO_INIT_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let output =
                std::process::Command::new(std::env::current_exe().expect("current test exe"))
                    .arg("python::watcher::tests::dropping_py_skill_watcher_without_python_init_completes_promptly")
                    .arg("--exact")
                    .arg("--nocapture")
                    .env(CHILD_ENV, "1")
                    .output()
                    .expect("run isolated uninitialized-Python watcher drop test");
            assert!(
                output.status.success(),
                "isolated test failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }

        let watcher = PySkillWatcher::new(5000).expect("create PySkillWatcher");
        let start = std::time::Instant::now();
        drop(watcher);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "PySkillWatcher::drop without Python initialized took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn dropping_py_skill_watcher_with_gil_held_and_active_callback_does_not_deadlock() {
        Python::initialize();
        let tmp = tempdir().expect("tempdir");
        let skill_dir = tmp.path().join("maya-drop");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: maya-drop\ndescription: initial\nmetadata:\n  dcc-mcp.dcc: maya\n---\n# maya-drop\n",
        )
        .unwrap();

        let callback_hits = Arc::new(AtomicUsize::new(0));
        let hits_for_cb = Arc::clone(&callback_hits);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let tx = std::sync::Mutex::new(Some(tx));

        Python::attach(|py| {
            let watcher = Py::new(py, PySkillWatcher::new(15).expect("create PySkillWatcher"))
                .expect("Py::new");
            let cb = pyo3::types::PyCFunction::new_closure(
                py,
                None,
                None,
                move |_args: &Bound<'_, pyo3::types::PyTuple>,
                      _kwargs: Option<&Bound<'_, pyo3::types::PyDict>>| {
                    hits_for_cb.fetch_add(1, Ordering::AcqRel);
                    if let Some(sender) = tx.lock().unwrap().take() {
                        let _ = sender.send(());
                    }
                    // Brief sleep while holding the GIL so the main thread's
                    // drop races with a live GIL-acquiring callback.
                    std::thread::sleep(Duration::from_millis(25));
                },
            )
            .expect("create PyCFunction");

            watcher
                .bind(py)
                .borrow()
                .on_reload(py, cb.into_any().unbind())
                .expect("register on_reload");
            watcher
                .bind(py)
                .borrow()
                .watch(py, tmp.path().to_str().unwrap())
                .expect("watch");

            // Trigger a debounced filesystem reload, wait until the callback
            // starts running on the debounce thread, then drop while holding GIL.
            std::fs::write(
                skill_dir.join("SKILL.md"),
                "---\nname: maya-drop\ndescription: updated\nmetadata:\n  dcc-mcp.dcc: maya\n---\n# maya-drop\n",
            )
            .unwrap();
            py.detach(move || {
                let _ = rx.recv_timeout(Duration::from_secs(3));
            });

            let start = std::time::Instant::now();
            drop(watcher);
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "PySkillWatcher::drop deadlocked or stalled while holding GIL: {:?}",
                start.elapsed()
            );
        });

        assert!(callback_hits.load(Ordering::Acquire) >= 1);
    }

    #[test]
    fn dropping_py_skill_watcher_from_worker_thread_while_main_holds_gil() {
        Python::initialize();
        let watcher = Python::attach(|py| {
            Py::new(py, PySkillWatcher::new(20).expect("create PySkillWatcher")).expect("Py::new")
        });

        Python::attach(|_py| {
            let start = std::time::Instant::now();
            let handle = std::thread::spawn(move || {
                drop(watcher);
            });
            handle.join().expect("worker thread must not panic");
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "worker drop while main holds GIL stalled: {:?}",
                start.elapsed()
            );
        });
    }
}
