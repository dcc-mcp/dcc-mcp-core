//! PyO3 bindings for `SkillCatalog`.

use std::sync::Arc;

use pyo3::prelude::*;
#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::gen_stub_pymethods;

use crate::catalog::{SkillCatalog, SkillSummary, helpers};
use dcc_mcp_actions::EventBus;
use dcc_mcp_actions::registry::ToolRegistry;
use dcc_mcp_models::SkillMetadata;

#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pymethods]
impl SkillCatalog {
    #[new]
    fn py_new(registry: ToolRegistry) -> Self {
        Self::new(Arc::new(registry))
    }

    /// Return the catalog lifecycle event bus.
    #[pyo3(name = "event_bus")]
    fn py_event_bus(&self) -> EventBus {
        self.event_bus()
    }

    /// Activate a tool group (enable every action in it).
    ///
    /// Returns the number of actions whose ``enabled`` flag changed.
    #[pyo3(name = "activate_group")]
    fn py_activate_group(&self, py: Python<'_>, group_name: &str) -> usize {
        py.detach(|| self.activate_group(group_name))
    }

    /// Deactivate a tool group.
    #[pyo3(name = "deactivate_group")]
    fn py_deactivate_group(&self, py: Python<'_>, group_name: &str) -> usize {
        py.detach(|| self.deactivate_group(group_name))
    }

    /// Return the list of currently-active tool groups.
    #[pyo3(name = "active_groups")]
    fn py_active_groups(&self, py: Python<'_>) -> Vec<String> {
        py.detach(|| self.active_groups())
    }

    /// List all declared groups as ``(skill_name, group_name, active)`` tuples.
    #[pyo3(name = "list_groups")]
    fn py_list_groups(&self, py: Python<'_>) -> Vec<(String, String, bool)> {
        py.detach(|| self.list_groups())
    }

    /// Discover skills from standard scan paths.
    ///
    /// Args:
    ///     extra_paths: Additional directories to scan.
    ///     dcc_name: DCC name filter (e.g. "maya", "blender").
    ///
    /// Returns the number of newly discovered skills.
    #[pyo3(name = "discover")]
    #[pyo3(signature = (extra_paths=None, dcc_name=None))]
    fn py_discover(
        &self,
        py: Python<'_>,
        extra_paths: Option<Vec<String>>,
        dcc_name: Option<&str>,
    ) -> usize {
        py.detach(|| self.discover(extra_paths.as_deref(), dcc_name))
    }

    /// Re-scan search paths, replace changed skill metadata, and refresh any
    /// loaded tools whose declarations changed on disk.
    ///
    /// Returns the number of added, updated, or removed entries, or ``None``
    /// when the scan itself failed hard (for example a circular skill
    /// dependency). ``None`` means the catalog was **not** rebuilt: callers
    /// that track the roots the catalog was built from must keep the previous
    /// ones, because saving the roots of a failed scan would make the saved
    /// configuration disagree with the catalog.
    #[pyo3(name = "rediscover")]
    #[pyo3(signature = (extra_paths=None, dcc_name=None))]
    fn py_rediscover(
        &self,
        py: Python<'_>,
        extra_paths: Option<Vec<String>>,
        dcc_name: Option<&str>,
    ) -> Option<usize> {
        py.detach(|| self.rediscover(extra_paths.as_deref(), dcc_name).ok())
    }

    /// Recompute cached optional runtime probes for all skills in the catalog.
    #[pyo3(name = "refresh_runtime_states")]
    fn py_refresh_runtime_states(&self, py: Python<'_>) {
        py.detach(|| self.refresh_runtime_states());
    }

    /// Register a Python callable as the in-process script executor.
    ///
    /// When registered, skill scripts are executed inside the **current**
    /// Python interpreter (the one running inside the DCC application) rather
    /// than being spawned as a subprocess.  This is the correct behaviour for
    /// Maya, Blender, Houdini, and any other DCC that embeds its own Python —
    /// the callable receives the script path and a params dict and must return
    /// a JSON-serialisable dict.
    ///
    /// The callable signature must be:
    ///
    /// ```python
    ///     def executor(script_path: str, params: dict, *, action_name: str,
    ///                  skill_name: str | None, thread_affinity: str,
    ///                  execution: str, timeout_hint_secs: int | None) -> dict:
    ///         ...
    /// ```
    ///
    /// Example (Maya adapter):
    ///
    /// ```python
    ///     def _maya_exec(script_path: str, params: dict) -> dict:
    ///         import importlib.util, sys
    ///         spec = importlib.util.spec_from_file_location("_skill_script", script_path)
    ///         mod = importlib.util.module_from_spec(spec)
    ///         mod.__mcp_params__ = params
    ///         spec.loader.exec_module(mod)
    ///         return getattr(mod, "__mcp_result__", {"success": True})
    ///
    ///     catalog.set_in_process_executor(_maya_exec)
    /// ```
    ///
    /// Pass ``None`` to revert to subprocess execution.
    #[pyo3(name = "set_in_process_executor")]
    fn py_set_in_process_executor(&self, executor: Option<Py<PyAny>>) -> PyResult<()> {
        match executor {
            None => {
                self.clear_in_process_executor();
            }
            Some(py_fn) => {
                let executor_fn =
                    move |script_path: String,
                          params: serde_json::Value,
                          context: crate::catalog::execute::ScriptExecutionContext|
                          -> Result<serde_json::Value, String> {
                        use dcc_mcp_models::ExecutionMode;
                        use dcc_mcp_pybridge::py_json::{
                            json_value_to_pyobject, py_any_to_json_value,
                        };
                        use pyo3::types::PyDict;
                        Python::try_attach(|py| {
                            let py_params = json_value_to_pyobject(py, &params)
                                .map_err(|e| format!("params → Python: {e}"))?;
                            let kwargs = PyDict::new(py);
                            kwargs
                                .set_item("action_name", &context.action_name)
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            kwargs
                                .set_item("skill_name", context.skill_name.as_deref())
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            kwargs
                                .set_item("thread_affinity", context.thread_affinity.as_str())
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            kwargs
                                .set_item(
                                    "execution",
                                    match context.execution {
                                        ExecutionMode::Sync => "sync",
                                        ExecutionMode::Async => "async",
                                    },
                                )
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            kwargs
                                .set_item("timeout_hint_secs", context.timeout_hint_secs)
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            kwargs
                                .set_item("job_strategy", context.job_strategy.as_str())
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            crate::catalog::execute::set_job_context_kwargs(py, &kwargs)
                                .map_err(|e| format!("executor kwargs: {e}"))?;
                            let result = crate::catalog::execute::call_python_executor(
                                py,
                                &py_fn,
                                script_path.as_str(),
                                py_params.bind(py),
                                &kwargs,
                            )
                            .map_err(|e| format!("in-process executor failed: {e}"))?;
                            let bound = result.into_bound(py);
                            py_any_to_json_value(&bound).map_err(|e| format!("result → JSON: {e}"))
                        })
                        .ok_or_else(|| "Python interpreter not attached".to_string())
                        .and_then(|r| r)
                    };
                self.set_in_process_executor(executor_fn);
            }
        }
        Ok(())
    }

    /// Register a callable that can mutate or veto skill metadata before load.
    ///
    /// The callable receives a detached ``SkillMetadata`` object. It may mutate
    /// that object and return ``None``, or return a replacement
    /// ``SkillMetadata``. Raising an exception vetoes the load. The skill name
    /// must remain unchanged.
    #[pyo3(name = "set_skill_load_transform")]
    fn py_set_skill_load_transform(
        &self,
        py: Python<'_>,
        transform: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        match transform {
            None => self.clear_skill_load_transform(),
            Some(py_fn) => {
                if !py_fn.bind(py).is_callable() {
                    return Err(pyo3::exceptions::PyTypeError::new_err(
                        "skill load transform must be callable",
                    ));
                }
                let transform_ref = py_fn.clone_ref(py);
                self.set_skill_load_transform(move |metadata| {
                    Python::try_attach(|gil| {
                        let py_metadata = Py::new(gil, metadata)
                            .map_err(|e| format!("metadata to Python: {e}"))?;
                        let result = transform_ref
                            .call1(gil, (py_metadata.clone_ref(gil),))
                            .map_err(|e| format!("skill load transform failed: {e}"))?;
                        let bound = result.bind(gil);
                        if bound.is_none() {
                            Ok(py_metadata.borrow(gil).clone())
                        } else {
                            bound.extract::<SkillMetadata>().map_err(|e| {
                                format!("skill load transform returned invalid metadata: {e}")
                            })
                        }
                    })
                    .ok_or_else(|| "Python interpreter not attached".to_string())
                    .and_then(|r| r)
                });
            }
        }
        Ok(())
    }

    /// Clear any registered skill-load transform.
    #[pyo3(name = "clear_skill_load_transform")]
    fn py_clear_skill_load_transform(&self) {
        self.clear_skill_load_transform();
    }

    /// Register a callable that observes successfully registered skill tools.
    ///
    /// The callable receives ``(skill_metadata, registered_actions)``. Errors
    /// are logged as lifecycle events but do not roll back the already-loaded
    /// skill; use ``set_skill_load_transform`` when policy must veto a load.
    #[pyo3(name = "set_after_load_skill_hook")]
    fn py_set_after_load_skill_hook(
        &self,
        py: Python<'_>,
        hook: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        match hook {
            None => self.clear_after_load_hook(),
            Some(py_fn) => {
                if !py_fn.bind(py).is_callable() {
                    return Err(pyo3::exceptions::PyTypeError::new_err(
                        "after-load skill hook must be callable",
                    ));
                }
                let hook_ref = py_fn.clone_ref(py);
                self.set_after_load_hook(move |metadata, registered| {
                    Python::try_attach(|gil| {
                        let py_metadata = Py::new(gil, metadata.clone())
                            .map_err(|e| format!("metadata to Python: {e}"))?;
                        hook_ref
                            .call1(gil, (py_metadata, registered.to_vec()))
                            .map(|_| ())
                            .map_err(|e| format!("after-load skill hook failed: {e}"))
                    })
                    .ok_or_else(|| "Python interpreter not attached".to_string())
                    .and_then(|r| r)
                });
            }
        }
        Ok(())
    }

    /// Clear any registered after-load skill hook.
    #[pyo3(name = "clear_after_load_skill_hook")]
    fn py_clear_after_load_skill_hook(&self) {
        self.clear_after_load_hook();
    }

    /// Register a callable invoked after a skill is unloaded (#1405).
    ///
    /// The callable receives ``(skill_name, unregistered_actions)``. Used
    /// by the persistence layer to evict the row from the on-disk store.
    #[pyo3(name = "set_after_unload_skill_hook")]
    fn py_set_after_unload_skill_hook(
        &self,
        py: Python<'_>,
        hook: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        match hook {
            None => self.clear_after_unload_hook(),
            Some(py_fn) => {
                if !py_fn.bind(py).is_callable() {
                    return Err(pyo3::exceptions::PyTypeError::new_err(
                        "after-unload skill hook must be callable",
                    ));
                }
                let hook_ref = py_fn.clone_ref(py);
                self.set_after_unload_hook(move |skill_name, unregistered| {
                    Python::try_attach(|gil| {
                        hook_ref
                            .call1(gil, (skill_name.to_string(), unregistered.to_vec()))
                            .map(|_| ())
                            .map_err(|e| format!("after-unload skill hook failed: {e}"))
                    })
                    .ok_or_else(|| "Python interpreter not attached".to_string())
                    .and_then(|r| r)
                });
            }
        }
        Ok(())
    }

    /// Clear any registered after-unload skill hook.
    #[pyo3(name = "clear_after_unload_skill_hook")]
    fn py_clear_after_unload_skill_hook(&self) {
        self.clear_after_unload_hook();
    }

    /// Register a callable invoked after a tool group is activated or
    /// deactivated (#1405). Receives ``(group_name, activated: bool)``.
    #[pyo3(name = "set_after_group_change_hook")]
    fn py_set_after_group_change_hook(
        &self,
        py: Python<'_>,
        hook: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        match hook {
            None => self.clear_after_group_change_hook(),
            Some(py_fn) => {
                if !py_fn.bind(py).is_callable() {
                    return Err(pyo3::exceptions::PyTypeError::new_err(
                        "after-group-change hook must be callable",
                    ));
                }
                let hook_ref = py_fn.clone_ref(py);
                self.set_after_group_change_hook(move |group_name, activated| {
                    Python::try_attach(|gil| {
                        hook_ref
                            .call1(gil, (group_name.to_string(), activated))
                            .map(|_| ())
                            .map_err(|e| format!("after-group-change hook failed: {e}"))
                    })
                    .ok_or_else(|| "Python interpreter not attached".to_string())
                    .and_then(|r| r)
                });
            }
        }
        Ok(())
    }

    /// Clear any registered after-group-change hook.
    #[pyo3(name = "clear_after_group_change_hook")]
    fn py_clear_after_group_change_hook(&self) {
        self.clear_after_group_change_hook();
    }

    /// Register the persistence-only observer for exact scoped group keys.
    #[pyo3(name = "set_after_scoped_group_change_hook")]
    fn py_set_after_scoped_group_change_hook(
        &self,
        py: Python<'_>,
        hook: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        match hook {
            None => self.clear_after_scoped_group_change_hook(),
            Some(py_fn) => {
                if !py_fn.bind(py).is_callable() {
                    return Err(pyo3::exceptions::PyTypeError::new_err(
                        "after-scoped-group-change hook must be callable",
                    ));
                }
                let hook_ref = py_fn.clone_ref(py);
                self.set_after_scoped_group_change_hook(move |key, activated| {
                    Python::try_attach(|gil| {
                        hook_ref
                            .call1(gil, (key.to_string(), activated))
                            .map(|_| ())
                            .map_err(|e| format!("after-scoped-group-change hook failed: {e}"))
                    })
                    .ok_or_else(|| "Python interpreter not attached".to_string())
                    .and_then(|r| r)
                });
            }
        }
        Ok(())
    }

    /// Clear the scoped persistence observer.
    #[pyo3(name = "clear_after_scoped_group_change_hook")]
    fn py_clear_after_scoped_group_change_hook(&self) {
        self.clear_after_scoped_group_change_hook();
    }

    /// Replay a persisted set of loaded skills + active groups (#1405).
    ///
    /// ``state_json`` is the JSON-encoded ``PersistedCatalogState`` (the
    /// shape returned by ``LoadedStateStore.snapshot().to_json()`` plus
    /// ``json.dumps``).
    ///
    /// ``policy`` is one of ``"skip_on_drift"`` (default),
    /// ``"require_exact_version"``, or ``"ignore_version"``.
    ///
    /// Returns the ``ReplayReport`` as a JSON-encoded string so callers
    /// can parse it with ``json.loads`` without an extra Python
    /// conversion dependency.
    #[pyo3(name = "replay_loaded")]
    #[pyo3(signature = (state_json, policy = "skip_on_drift"))]
    fn py_replay_loaded(&self, py: Python<'_>, state_json: &str, policy: &str) -> PyResult<String> {
        let out: Result<String, (bool, String)> = py.detach(|| {
            let parsed_state: crate::catalog::persistence::PersistedCatalogState =
                serde_json::from_str(state_json)
                    .map_err(|e| (true, format!("invalid state JSON: {e}")))?;
            let parsed_policy: crate::catalog::persistence::LoadReplayPolicy = match policy {
                "skip_on_drift" => crate::catalog::persistence::LoadReplayPolicy::SkipOnDrift,
                "require_exact_version" => {
                    crate::catalog::persistence::LoadReplayPolicy::RequireExactVersion
                }
                "ignore_version" => crate::catalog::persistence::LoadReplayPolicy::IgnoreVersion,
                other => return Err((true, format!("unknown LoadReplayPolicy: {other}"))),
            };
            let report = self.replay_loaded(&parsed_state, parsed_policy);
            serde_json::to_string(&report).map_err(|e| (false, format!("serialise report: {e}")))
        });
        out.map_err(|(is_value_err, msg)| {
            if is_value_err {
                pyo3::exceptions::PyValueError::new_err(msg)
            } else {
                pyo3::exceptions::PyRuntimeError::new_err(msg)
            }
        })
    }

    /// Load a skill by name — registers its tools.
    ///
    /// Returns a list of registered action names.
    /// Raises ValueError if the skill is not found.
    #[pyo3(name = "load_skill")]
    fn py_load_skill(&self, py: Python<'_>, skill_name: &str) -> PyResult<Vec<String>> {
        py.detach(|| self.load_skill(skill_name))
            .map_err(pyo3::exceptions::PyValueError::new_err)
    }

    /// Return a detached, mutable skill metadata object.
    ///
    /// Mutating the returned object does not affect catalog state until it is
    /// passed back to ``load_skill_object``.
    #[pyo3(name = "get_skill")]
    fn py_get_skill(&self, py: Python<'_>, skill_name: &str) -> Option<SkillMetadata> {
        py.detach(|| self.get_skill(skill_name))
    }

    /// Load a caller-supplied skill metadata object through core registration.
    ///
    /// This lets adapters adjust tool declarations at runtime without parsing
    /// or rewriting ``SKILL.md`` / ``tools.yaml`` sidecar files.
    #[pyo3(name = "load_skill_object")]
    fn py_load_skill_object(
        &self,
        py: Python<'_>,
        metadata: SkillMetadata,
    ) -> PyResult<Vec<String>> {
        py.detach(|| self.load_skill_object(metadata))
            .map_err(pyo3::exceptions::PyValueError::new_err)
    }

    /// Unload a skill — removes its tools from the registry.
    ///
    /// Returns the number of actions removed.
    /// Raises ValueError if the skill is not loaded.
    #[pyo3(name = "unload_skill")]
    fn py_unload_skill(&self, py: Python<'_>, skill_name: &str) -> PyResult<usize> {
        py.detach(|| self.unload_skill(skill_name))
            .map_err(pyo3::exceptions::PyValueError::new_err)
    }

    /// Unified skill discovery (issue #340).
    ///
    /// Optional ``scope`` (str: "repo" |
    /// "user" | "system" | "admin") and ``limit``. Empty ``query`` with no
    /// other filters returns the top ``limit`` skills ordered by scope
    /// precedence (Admin > System > User > Repo) then name.
    #[pyo3(name = "search_skills")]
    #[pyo3(signature = (query=None, tags=vec![], dcc=None, scope=None, limit=None))]
    fn py_search_skills(
        &self,
        py: Python<'_>,
        query: Option<&str>,
        tags: Vec<String>,
        dcc: Option<&str>,
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> PyResult<Vec<SkillSummary>> {
        py.detach(|| -> Result<Vec<SkillSummary>, String> {
            let tag_refs: Vec<&str> = tags.iter().map(String::as_str).collect();
            let scope_enum = match scope {
                None => None,
                Some(s) => Some(helpers::parse_scope_str(s)?),
            };
            Ok(self.search_skills(query, &tag_refs, dcc, scope_enum, limit))
        })
        .map_err(pyo3::exceptions::PyValueError::new_err)
    }

    /// List all skills with their load status.
    #[pyo3(name = "list_skills")]
    #[pyo3(signature = (status=None))]
    fn py_list_skills(&self, py: Python<'_>, status: Option<&str>) -> Vec<SkillSummary> {
        py.detach(|| self.list_skills(status))
    }

    /// Get detailed info about a specific skill.
    ///
    /// Returns None if the skill is not found. The detail is returned as a
    /// Python dict (serialized via serde_json). Pass ``include_markdown=False``
    /// to skip reading ``SKILL.md`` from disk when only metadata is needed.
    #[pyo3(name = "get_skill_info")]
    #[pyo3(signature = (skill_name, include_markdown=true))]
    fn py_get_skill_info(
        &self,
        py: Python<'_>,
        skill_name: &str,
        include_markdown: bool,
    ) -> PyResult<Option<Py<PyAny>>> {
        use dcc_mcp_pybridge::py_json::json_value_to_pyobject;
        let val = py
            .detach(|| {
                self.get_skill_info_with_options(skill_name, include_markdown)
                    .map(|info| serde_json::to_value(&info))
                    .transpose()
            })
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
        match val {
            Some(val) => Ok(Some(json_value_to_pyobject(py, &val)?)),
            None => Ok(None),
        }
    }

    /// Number of skills in the catalog.
    fn __len__(&self) -> usize {
        self.len()
    }

    /// Whether the catalog is empty.
    fn __bool__(&self) -> bool {
        !self.is_empty()
    }

    /// Check if a skill is loaded.
    #[pyo3(name = "is_loaded")]
    fn py_is_loaded(&self, skill_name: &str) -> bool {
        self.is_loaded(skill_name)
    }

    /// Number of loaded skills.
    #[pyo3(name = "loaded_count")]
    fn py_loaded_count(&self) -> usize {
        self.loaded_count()
    }

    fn __repr__(&self) -> String {
        format!(
            "SkillCatalog(total={}, loaded={})",
            self.len(),
            self.loaded_count()
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Once;

    use dcc_mcp_actions::ToolDispatcher;
    use dcc_mcp_models::ToolDeclaration;
    use pyo3::ffi::c_str;
    use pyo3::types::PyDict;

    use super::*;

    static PYTHON_INIT: Once = Once::new();

    #[test]
    fn legacy_metadata_executor_is_called_once() {
        PYTHON_INIT.call_once(Python::initialize);
        let registry = Arc::new(ToolRegistry::new());
        let dispatcher = Arc::new(ToolDispatcher::new((*registry).clone()));
        let catalog = SkillCatalog::new_with_dispatcher(registry, Arc::clone(&dispatcher));

        Python::attach(|py| -> PyResult<()> {
            let locals = PyDict::new(py);
            py.run(
                c_str!(
                    r#"
calls = 0
def executor(script_path, params, *, action_name, skill_name, thread_affinity, execution, timeout_hint_secs):
    global calls
    calls += 1
    return {"calls": calls, "action_name": action_name}
"#
                ),
                Some(&locals),
                Some(&locals),
            )?;
            let executor = locals
                .get_item("executor")?
                .expect("executor")
                .unbind();
            catalog.py_set_in_process_executor(Some(executor))
        })
        .expect("register legacy executor");

        catalog.add_skill(SkillMetadata {
            name: "legacy-metadata".into(),
            description: "legacy metadata executor".into(),
            dcc: "python".into(),
            version: "1.0.0".into(),
            tools: vec![ToolDeclaration {
                name: "run".into(),
                source_file: "scripts/run.py".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        catalog.load_skill("legacy-metadata").expect("load skill");

        let result = dispatcher
            .dispatch("legacy_metadata__run", serde_json::json!({}), None)
            .expect("dispatch skill");
        assert_eq!(result.output["calls"], 1);
        assert_eq!(result.output["action_name"], "legacy_metadata__run");
    }
}
