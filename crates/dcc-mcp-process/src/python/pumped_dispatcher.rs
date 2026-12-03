//! `PyPumpedDispatcher` — thread-affinity aware dispatcher with cooperative
//! main-thread pump, plus the `parse_affinity` helper.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use parking_lot::RwLock;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::{gen_stub_pyclass, gen_stub_pymethods};

use super::helpers::{DEFAULT_SUBMIT_TIMEOUT_MS, map_process_err, outcome_to_dict, runtime};
use crate::dispatcher::{HostDispatcher, JobRequest, ThreadAffinity};
use crate::error::ProcessError;
use crate::pump::PumpedDispatcher;

/// Maximum distinct `named:<thread>` affinities cached by [`intern_thread_name`].
const MAX_INTERNED_THREAD_NAMES: usize = 1024;

/// Thread-affinity aware dispatcher with cooperative main-thread pump.
///
/// Combines an ``ipckit::MainThreadPump`` for ``"main"``/``"named"`` affinity
/// jobs with Tokio worker execution for ``"any"`` affinity jobs.
///
/// Call :meth:`pump` from the DCC host's idle callback (e.g. Maya
/// ``scriptJob(idleEvent=...)``) to drain pending main-thread work items.
///
/// # Example (Python)
///
/// ```python
/// from dcc_mcp_core import PumpedDispatcher
///
/// dispatcher = PumpedDispatcher(budget_ms=8)
/// result = dispatcher.submit("update-ui", payload="refresh", affinity="main")
/// # In idle callback:
/// stats = dispatcher.pump()
/// print(f"processed={stats['processed']}, remaining={stats['remaining']}")
/// ```
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[pyclass(name = "PyPumpedDispatcher")]
pub struct PyPumpedDispatcher {
    inner: PumpedDispatcher,
}

#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pymethods]
impl PyPumpedDispatcher {
    /// Create a new pumped dispatcher.
    ///
    /// Parameters
    /// ----------
    /// budget_ms : int, optional
    ///     Wall-clock budget per ``pump()`` call in milliseconds (default 8).
    #[new]
    #[pyo3(signature = (budget_ms=8))]
    pub fn new(budget_ms: u64) -> Self {
        Self {
            inner: PumpedDispatcher::new(std::time::Duration::from_millis(budget_ms)),
        }
    }

    /// Drain pending main-thread work items.
    ///
    /// Call from the DCC host's idle/update callback. Processes as many
    /// main-thread jobs as possible within the configured budget.
    ///
    /// Returns a dict with ``processed`` and ``remaining`` counts.
    pub fn pump<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let stats = py.detach(|| self.inner.pump());
        let d = PyDict::new(py);
        d.set_item("processed", stats.processed)?;
        d.set_item("remaining", stats.remaining)?;
        Ok(d)
    }

    /// Drain with an explicit budget override for this call only.
    ///
    /// Parameters
    /// ----------
    /// budget_ms : int
    ///     Budget in milliseconds for this pump call.
    pub fn pump_with_budget<'py>(
        &self,
        py: Python<'py>,
        budget_ms: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let budget = Duration::from_millis(budget_ms);
        let stats = py.detach(|| self.inner.pump_with_budget(budget));
        let d = PyDict::new(py);
        d.set_item("processed", stats.processed)?;
        d.set_item("remaining", stats.remaining)?;
        Ok(d)
    }

    /// Submit a job and block for completion.
    ///
    /// Parameters
    /// ----------
    /// action_name : str
    ///     Logical action identifier used as request_id.
    /// payload : str, optional
    ///     Opaque payload text, returned in the output on success.
    /// affinity : str, optional
    ///     ``"any"`` (default), ``"main"``, or ``"named:ThreadName"``.
    ///     Main/named jobs are drained by ``pump()``; any jobs run on Tokio.
    /// timeout_ms : int, optional
    ///     Maximum milliseconds to wait for completion before raising
    ///     ``TimeoutError`` (default 30000).
    #[pyo3(signature = (action_name, payload=None, affinity="any", timeout_ms=None))]
    pub fn submit<'py>(
        &self,
        py: Python<'py>,
        action_name: &str,
        payload: Option<String>,
        affinity: &str,
        timeout_ms: Option<u64>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let aff = parse_affinity(affinity)?;
        let effective_timeout_ms = timeout_ms.unwrap_or(DEFAULT_SUBMIT_TIMEOUT_MS);

        let payload_val = payload.unwrap_or_default();
        let req = JobRequest::new(
            action_name,
            aff,
            Box::new(move || Ok(serde_json::Value::String(payload_val))),
        )
        .with_timeout_ms(effective_timeout_ms);

        let rt = runtime()?;
        let inner = self.inner.clone();
        let request_id = action_name.to_string();

        let outcome = py
            .detach(|| {
                rt.block_on(async move {
                    let rx = inner.submit(req);
                    match tokio::time::timeout(Duration::from_millis(effective_timeout_ms), rx)
                        .await
                    {
                        Ok(Ok(outcome)) => Ok(outcome),
                        Ok(Err(e)) => Err(ProcessError::internal(e.to_string())),
                        Err(_) => Err(ProcessError::DispatchTimeout {
                            request_id,
                            timeout_ms: effective_timeout_ms,
                        }),
                    }
                })
            })
            .map_err(map_process_err)?;

        outcome_to_dict(py, outcome)
    }

    /// Number of main-thread items currently waiting.
    pub fn pending(&self) -> usize {
        self.inner.pending()
    }

    /// Total items ever dispatched to the main-thread pump.
    #[getter]
    pub fn total_dispatched(&self) -> u64 {
        self.inner.total_dispatched()
    }

    /// Total items ever processed by the main-thread pump.
    #[getter]
    pub fn total_processed(&self) -> u64 {
        self.inner.total_processed()
    }

    /// Configured budget in milliseconds.
    #[getter]
    pub fn budget_ms(&self) -> u64 {
        self.inner.budget().as_millis() as u64
    }

    /// Return supported affinity values.
    pub fn supported(&self) -> Vec<String> {
        self.inner
            .supported()
            .iter()
            .map(std::string::ToString::to_string)
            .collect()
    }

    /// Return dispatcher capability flags as a dict.
    pub fn capabilities<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let caps = self.inner.capabilities();
        let d = PyDict::new(py);
        d.set_item("supports_main_thread", caps.supports_main_thread)?;
        d.set_item("supports_named_threads", caps.supports_named_threads)?;
        d.set_item("supports_any_thread", caps.supports_any_thread)?;
        d.set_item("supports_time_slicing", caps.supports_time_slicing)?;
        Ok(d)
    }

    pub fn __repr__(&self) -> String {
        format!(
            "PumpedDispatcher(pending={}, budget_ms={})",
            self.inner.pending(),
            self.inner.budget().as_millis()
        )
    }
}

fn intern_thread_name_in(
    lock: &RwLock<HashMap<String, &'static str>>,
    name: &str,
    max_entries: usize,
) -> PyResult<&'static str> {
    if let Some(&interned) = lock.read().get(name) {
        return Ok(interned);
    }
    let mut map = lock.write();
    if let Some(&interned) = map.get(name) {
        return Ok(interned);
    }
    if map.len() >= max_entries {
        return Err(PyValueError::new_err(format!(
            "too many distinct named thread affinities (max {max_entries})"
        )));
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    map.insert(name.to_owned(), leaked);
    Ok(leaked)
}

fn intern_thread_name(name: &str) -> PyResult<&'static str> {
    static CACHE: OnceLock<RwLock<HashMap<String, &'static str>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    intern_thread_name_in(lock, name, MAX_INTERNED_THREAD_NAMES)
}

fn parse_affinity(s: &str) -> PyResult<ThreadAffinity> {
    let lower = s.to_ascii_lowercase();
    if lower == "any" {
        Ok(ThreadAffinity::Any)
    } else if lower == "main" {
        Ok(ThreadAffinity::Main)
    } else if let Some(name) = lower.strip_prefix("named:") {
        if name.is_empty() {
            return Err(PyValueError::new_err(
                "named thread affinity requires a non-empty name: 'named:ThreadName'",
            ));
        }
        Ok(ThreadAffinity::Named(intern_thread_name(name)?))
    } else {
        Err(PyValueError::new_err(format!(
            "affinity must be one of: 'any', 'main', 'named:ThreadName'; got '{s}'"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intern_thread_name_reuses_entries_and_enforces_cap() {
        let cache = RwLock::new(HashMap::new());
        let first = intern_thread_name_in(&cache, "maya-viewport", 2).unwrap();
        let second = intern_thread_name_in(&cache, "maya-viewport", 2).unwrap();
        assert!(std::ptr::eq(first, second));
        assert_eq!(cache.read().len(), 1);

        let _houdini = intern_thread_name_in(&cache, "houdini-cook", 2).unwrap();
        assert_eq!(cache.read().len(), 2);

        // Existing entry still succeeds even at cap.
        let again = intern_thread_name_in(&cache, "maya-viewport", 2).unwrap();
        assert!(std::ptr::eq(first, again));

        // New distinct entry past cap is rejected cleanly.
        let err = intern_thread_name_in(&cache, "blender-render", 2).unwrap_err();
        assert!(err.to_string().contains("too many distinct"));
    }
}
