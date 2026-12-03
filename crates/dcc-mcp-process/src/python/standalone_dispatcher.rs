//! `PyStandaloneDispatcher` — reference host dispatcher for non-DCC environments.

use std::time::Duration;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::{gen_stub_pyclass, gen_stub_pymethods};

use super::helpers::{DEFAULT_SUBMIT_TIMEOUT_MS, map_process_err, outcome_to_dict, runtime};
use crate::dispatcher::{HostDispatcher, JobRequest, StandaloneDispatcher, ThreadAffinity};
use crate::error::ProcessError;

/// Reference host dispatcher implementation for non-DCC environments.
///
/// Supports only ``ThreadAffinity.Any`` and executes submitted jobs on a Tokio
/// worker task. Useful for tests and standalone CLI integrations.
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[pyclass(name = "PyStandaloneDispatcher")]
pub struct PyStandaloneDispatcher {
    inner: StandaloneDispatcher,
}

#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pymethods]
impl PyStandaloneDispatcher {
    #[new]
    pub fn new() -> Self {
        Self {
            inner: StandaloneDispatcher::new(),
        }
    }

    /// Submit a lightweight job and block for completion.
    ///
    /// Parameters
    /// ----------
    /// action_name : str
    ///     Logical action identifier used as request_id.
    /// payload : str, optional
    ///     Opaque payload text, returned in the output on success.
    /// affinity : str, optional
    ///     ``"any"`` (default) or ``"main"``.
    ///     Standalone dispatcher only supports ``"any"``; ``"main"`` will
    ///     return an error outcome.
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
        let affinity = match affinity.to_ascii_lowercase() {
            s if s == "any" => ThreadAffinity::Any,
            s if s == "main" => ThreadAffinity::Main,
            _ => {
                return Err(PyValueError::new_err(
                    "affinity must be one of: any, main (standalone only supports 'any')",
                ));
            }
        };
        let effective_timeout_ms = timeout_ms.unwrap_or(DEFAULT_SUBMIT_TIMEOUT_MS);

        let payload_val = payload.unwrap_or_default();
        let req = JobRequest::new(
            action_name,
            affinity,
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
}

impl Default for PyStandaloneDispatcher {
    fn default() -> Self {
        Self::new()
    }
}
