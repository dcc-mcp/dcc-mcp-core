//! Internal helpers shared across every `Py*` wrapper in [`crate::python`].
//!
//! Keeps the shared Tokio runtime, the `ProcessError → PyErr` adaptor,
//! and the `ProcessStatus`-as-string serialiser in one place so the
//! per-class bindings stay focused on their own surface.

use std::sync::Arc;

use pyo3::exceptions::{PyRuntimeError, PyTimeoutError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
use tokio::runtime::Runtime;

use crate::dispatcher::ActionOutcome;
use crate::error::ProcessError;
use crate::types::ProcessStatus;

/// Default timeout for Python dispatcher `submit()` waits when `timeout_ms` is `None`.
pub(super) const DEFAULT_SUBMIT_TIMEOUT_MS: u64 = 30_000;

pub(super) fn runtime() -> PyResult<Arc<Runtime>> {
    static RT: std::sync::OnceLock<Arc<Runtime>> = std::sync::OnceLock::new();
    RT.get_or_init(|| {
        Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("failed to build process tokio runtime"),
        )
    });
    Ok(Arc::clone(
        RT.get().expect("OnceLock initialized by get_or_init above"),
    ))
}

pub(super) fn map_process_err(e: ProcessError) -> PyErr {
    match e {
        ProcessError::DispatchTimeout { .. } => PyTimeoutError::new_err(e.to_string()),
        other => PyRuntimeError::new_err(other.to_string()),
    }
}

/// Convert an [`ActionOutcome`] into a Python `dict`.
pub(super) fn outcome_to_dict<'py>(
    py: Python<'py>,
    outcome: ActionOutcome,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("request_id", outcome.request_id)?;
    d.set_item("affinity", outcome.affinity.to_string())?;
    d.set_item("success", outcome.success)?;
    match outcome.output {
        Some(v) => d.set_item("output", v.to_string())?,
        None => d.set_item("output", py.None())?,
    }
    match outcome.error {
        Some(e) => d.set_item("error", e)?,
        None => d.set_item("error", py.None())?,
    }
    Ok(d)
}

/// Convert `ProcessStatus` to its string representation.
pub(super) fn status_to_str(s: ProcessStatus) -> &'static str {
    match s {
        ProcessStatus::Running => "running",
        ProcessStatus::Starting => "starting",
        ProcessStatus::Stopped => "stopped",
        ProcessStatus::Crashed => "crashed",
        ProcessStatus::Unresponsive => "unresponsive",
        ProcessStatus::Restarting => "restarting",
    }
}
