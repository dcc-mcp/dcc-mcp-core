//! Handle returned by `McpHttpServer.start()`.

use super::*;
use dcc_mcp_pybridge::py_json::py_dict_to_json_map;
use pyo3::types::PyDict;
use std::collections::HashMap;
use std::time::Duration;

#[cfg(feature = "stub-gen")]
use pyo3_stub_gen_derive::{gen_stub_pyclass, gen_stub_pymethods};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

struct SafeRuntimeDrop(Option<Arc<Runtime>>);

impl Drop for SafeRuntimeDrop {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            drop_runtime_safely(rt);
        }
    }
}

fn shutdown_handle_detached(handle: McpServerHandle, runtime: Arc<Runtime>) {
    if tokio::runtime::Handle::try_current().is_ok() {
        // Cannot call runtime.block_on() directly on an active Tokio thread.
        // Signal immediately and run bounded graceful shutdown on a helper thread.
        handle.signal_shutdown();
        tracing::warn!(
            "McpServerHandle.shutdown() called from inside an active Tokio runtime; \
             signalled shutdown and offloaded graceful drain"
        );
        let rt_guard = SafeRuntimeDrop(Some(runtime));
        if let Err(err) = std::thread::Builder::new()
            .name("dcc-mcp-http-shutdown".into())
            .spawn(move || {
                if let Some(rt) = rt_guard.0.as_ref() {
                    let _ = rt.block_on(async {
                        tokio::time::timeout(SHUTDOWN_TIMEOUT, handle.shutdown()).await
                    });
                }
                drop(rt_guard);
            })
        {
            tracing::error!(%err, "failed to spawn detached shutdown thread");
        }
        return;
    }
    if runtime
        .block_on(async { tokio::time::timeout(SHUTDOWN_TIMEOUT, handle.shutdown()).await })
        .is_err()
    {
        tracing::error!(
            timeout_secs = SHUTDOWN_TIMEOUT.as_secs(),
            "McpServerHandle shutdown timed out"
        );
    }
    drop_runtime_safely(runtime);
}

/// Drop a shared Tokio [`Runtime`] without ever running `Runtime::drop()`
/// synchronously on the caller's thread (neither while holding the Python GIL
/// nor inside an active Tokio runtime).
pub(crate) fn drop_runtime_safely(rt: Arc<Runtime>) {
    match Arc::try_unwrap(rt) {
        Ok(raw_rt) => raw_rt.shutdown_background(),
        Err(shared) => {
            if let Err(err) = std::thread::Builder::new()
                .name("dcc-mcp-http-rt-drop".into())
                .spawn(move || drop(shared))
            {
                tracing::error!(%err, "failed to spawn non-blocking runtime drop thread");
            }
        }
    }
}

/// Handle returned by `McpHttpServer.start()`.
///
/// Example::
///
///     handle = server.start()
///     # ... later ...
///     handle.shutdown()
#[cfg_attr(feature = "stub-gen", gen_stub_pyclass)]
#[pyclass(name = "McpServerHandle", skip_from_py_object)]
pub struct PyServerHandle {
    pub(crate) inner: Option<McpServerHandle>,
    pub(crate) runtime: Option<Arc<Runtime>>,
    pub port: u16,
    pub bind_addr: String,
    /// ``True`` if this process won the gateway port competition.
    pub is_gateway: bool,
    /// Canonical string form of the UUID registered in `FileRegistry`.
    pub instance_id: Option<String>,
    /// Shared live metadata — mirrors `McpHttpServer::live_meta` so Python
    /// can push scene/version/documents updates that flow into FileRegistry
    /// on the next heartbeat tick.
    pub(crate) live_meta: Arc<RwLock<LiveMetaInner>>,
    /// Opt-in safety net for forgotten explicit shutdown calls.
    pub(crate) shutdown_on_drop: bool,
    pub(crate) split_phase_store: Option<Arc<dcc_mcp_skills::catalog::execute::SplitPhaseStore>>,
}

impl Drop for PyServerHandle {
    fn drop(&mut self) {
        let store = self.split_phase_store.take();
        let handle = self.inner.take();
        let runtime = self.runtime.take();

        if let Some(store) = store {
            store.drain();
        }

        let Some(handle) = handle else {
            // Even after shutdown, avoid dropping the last Arc<Runtime> on a Tokio thread.
            if let Some(rt) = runtime {
                drop_runtime_safely(rt);
            }
            return;
        };

        if !self.shutdown_on_drop {
            tracing::warn!(
                "McpServerHandle dropped without explicit shutdown(); call shutdown() or set McpHttpConfig.shutdown_on_drop=True"
            );
            handle.signal_shutdown();
            let rt_guard = SafeRuntimeDrop(runtime);
            if let Err(err) = std::thread::Builder::new()
                .name("dcc-mcp-http-drop".into())
                .spawn(move || {
                    drop(handle);
                    drop(rt_guard);
                })
            {
                tracing::error!(%err, "failed to spawn non-blocking drop thread");
            }
            return;
        }

        tracing::warn!(
            "McpServerHandle dropped without explicit shutdown(); signalling non-blocking shutdown_on_drop"
        );
        handle.signal_shutdown();
        if let Some(rt) = runtime {
            let rt_guard = SafeRuntimeDrop(Some(rt));
            if let Err(err) = std::thread::Builder::new()
                .name("dcc-mcp-http-drop-shutdown".into())
                .spawn(move || {
                    if let Some(rt) = rt_guard.0.as_ref()
                        && rt
                            .block_on(async {
                                tokio::time::timeout(SHUTDOWN_TIMEOUT, handle.shutdown()).await
                            })
                            .is_err()
                    {
                        tracing::error!("McpServerHandle drop shutdown timed out after 5s");
                    }
                    drop(rt_guard);
                })
            {
                tracing::error!(%err, "failed to spawn non-blocking drop shutdown thread");
            }
        }
    }
}

#[cfg_attr(feature = "stub-gen", gen_stub_pymethods)]
#[pymethods]
impl PyServerHandle {
    /// The actual port the server is listening on.
    #[getter]
    fn port(&self) -> u16 {
        self.port
    }

    /// The bind address (e.g. ``127.0.0.1:8765``).
    #[getter]
    fn bind_addr(&self) -> &str {
        &self.bind_addr
    }

    /// The full MCP endpoint URL.
    fn mcp_url(&self) -> String {
        format!("http://{}/mcp", self.bind_addr)
    }

    /// Gracefully shut down the server.
    fn shutdown(mut slf: PyRefMut<'_, Self>) {
        let py = slf.py();
        let store = slf.split_phase_store.take();
        let handle = slf.inner.take();
        let runtime = slf.runtime.take();
        // Release the PyCell mutable borrow before detaching the GIL so
        // concurrent Python readers/signalers cannot hit PyBorrowError.
        drop(slf);
        if let Some(store) = store {
            // Drain any Py<PyAny> continuations while the GIL is held.
            store.drain();
        }
        if let (Some(handle), Some(runtime)) = (handle, runtime) {
            py.detach(move || shutdown_handle_detached(handle, runtime));
        }
    }

    fn __enter__(slf: PyRefMut<'_, Self>) -> PyRefMut<'_, Self> {
        slf
    }

    fn __exit__(slf: PyRefMut<'_, Self>, _exc_type: Py<PyAny>, _exc: Py<PyAny>, _tb: Py<PyAny>) {
        Self::shutdown(slf);
    }

    /// Signal shutdown without blocking.
    fn signal_shutdown(&self) {
        if let Some(store) = self.split_phase_store.as_ref() {
            store.drain();
        }
        if let Some(handle) = &self.inner {
            handle.signal_shutdown();
        }
    }

    /// ``True`` if this process won the gateway port competition.
    #[getter]
    fn is_gateway(&self) -> bool {
        self.is_gateway
    }

    /// The exact UUID registered in ``FileRegistry``, or ``None``.
    ///
    /// ``None`` means gateway registration was disabled or unavailable. The
    /// value is cached on the handle and remains readable after ``shutdown()``.
    #[getter]
    fn instance_id(&self) -> Option<&str> {
        self.instance_id.as_deref()
    }

    /// Update the live instance metadata in the gateway registry.
    ///
    /// Works for both single-document DCCs (Maya, Blender — pass ``scene``
    /// only) and multi-document DCCs (Photoshop, After Effects — also pass
    /// ``documents`` with the full list of open files and optionally
    /// ``display_name`` to label the instance).
    ///
    /// Values are written into the shared live-metadata store and propagated
    /// to ``FileRegistry`` on the next heartbeat tick (≤ 5 s).  After the
    /// update, ``list_dcc_instances`` reflects the change so AI agents and
    /// users can identify the correct instance without restarting.
    ///
    /// Pass ``None`` to leave a field unchanged; pass ``""`` / ``[]`` to
    /// clear it.
    ///
    /// Examples::
    ///
    ///     # Maya — single active scene:
    ///     handle.update_scene("C:/projects/hero/rig.ma")
    ///
    ///     # Photoshop — active document + all open docs + instance label:
    ///     handle.update_scene(
    ///         scene="hero_comp.psd",
    ///         documents=["hero_comp.psd", "bg_plate.psd", "overlay.psd"],
    ///         display_name="PS-Marketing",
    ///     )
    ///
    ///     # Clear the document list (single-doc mode again):
    ///     handle.update_scene(documents=[])
    ///
    /// Args:
    ///     scene: Active/focused scene or document path.
    ///             ``None`` = no change, ``""`` = clear.
    ///     version: DCC application version string.
    ///              ``None`` = no change, ``""`` = clear.
    ///     documents: Full list of open documents (multi-doc DCCs).
    ///                ``None`` = no change, ``[]`` = clear list.
    ///     display_name: Human-readable instance label (e.g. ``"PS-Marketing"``).
    ///                   ``None`` = no change, ``""`` = clear.
    #[pyo3(signature = (scene=None, version=None, documents=None, display_name=None))]
    fn update_scene(
        &self,
        scene: Option<String>,
        version: Option<String>,
        documents: Option<Vec<String>>,
        display_name: Option<String>,
    ) {
        let mut guard = self.live_meta.write();
        if let Some(s) = scene {
            guard.scene = if s.is_empty() { None } else { Some(s) };
        }
        if let Some(v) = version {
            guard.version = if v.is_empty() { None } else { Some(v) };
        }
        if let Some(docs) = documents {
            guard.documents = docs.into_iter().filter(|d| !d.is_empty()).collect();
        }
        if let Some(name) = display_name {
            guard.display_name = if name.is_empty() { None } else { Some(name) };
        }
    }

    /// Merge arbitrary string metadata into the FileRegistry row.
    ///
    /// Values propagate on the next heartbeat tick. Empty values clear the
    /// matching key while preserving unrelated metadata.
    fn update_gateway_metadata(&self, metadata: HashMap<String, String>) {
        let mut guard = self.live_meta.write();
        for (name, value) in metadata {
            if value.is_empty() {
                guard.metadata.remove(&name);
            } else {
                guard.metadata.insert(name, value);
            }
        }
    }

    /// Merge arbitrary JSON-typed extras into the FileRegistry row.
    ///
    /// Type-preserving counterpart of :meth:`update_gateway_metadata` (issue
    /// #2500): values keep their JSON type, so ``int``, ``bool``, ``list``
    /// and nested ``dict`` values all survive the ``services.json``
    /// round-trip instead of being coerced to strings.
    ///
    /// Values land in ``ServiceEntry.extras`` on the next heartbeat tick
    /// (≤ 5 s) and are then visible to ``list_dcc_instances`` and to the
    /// gateway instance listing. Passing ``None`` clears the matching key
    /// while preserving unrelated extras.
    ///
    /// Examples::
    ///
    ///     # WebView panel announcing its DevTools endpoint:
    ///     handle.update_gateway_extras({
    ///         "url": "http://localhost:3000",
    ///         "cdp_port": 9222,
    ///         "window_title": "My Tool",
    ///         "host_dcc": "maya-2024",
    ///     })
    ///
    ///     # Drop one key, keep the rest:
    ///     handle.update_gateway_extras({"cdp_port": None})
    ///
    /// Args:
    ///     extras: Mapping of extra keys to JSON-serializable values.
    ///
    /// Raises:
    ///     TypeError: If ``extras`` is not a mapping.
    fn update_gateway_extras(&self, extras: &Bound<'_, PyDict>) -> PyResult<()> {
        let mut guard = self.live_meta.write();
        // A ``None`` is stored as a JSON null tombstone rather than dropped
        // here: the heartbeat publishes a *merge patch*, so a locally removed
        // key would carry no instruction to delete it from the registry row.
        guard.extras.extend(py_dict_to_json_map(extras)?);
        Ok(())
    }

    fn __repr__(&self) -> String {
        format!(
            "McpServerHandle(addr={}, running={}, is_gateway={})",
            self.bind_addr,
            self.inner.is_some(),
            self.is_gateway,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_inside_active_tokio_runtime_does_not_panic() {
        for shutdown_on_drop in [true, false] {
            let server_rt = Arc::new(build_python_runtime().expect("build server runtime"));
            let mut config = McpHttpConfig::default();
            config.server.port = 0;
            config.server.self_probe_timeout_ms = 0;
            config.gateway.gateway_port = 0;

            let inner = server_rt
                .block_on(McpHttpServer::new(Arc::new(ToolRegistry::new()), config).start())
                .expect("start server");

            let handle = PyServerHandle {
                port: inner.port,
                bind_addr: inner.bind_addr.clone(),
                is_gateway: inner.is_gateway,
                instance_id: inner.instance_id.map(|id| id.to_string()),
                inner: Some(inner),
                runtime: Some(Arc::clone(&server_rt)),
                live_meta: Arc::new(RwLock::new(LiveMetaInner::default())),
                shutdown_on_drop,
                split_phase_store: None,
            };

            let caller_rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build caller runtime");
            caller_rt.block_on(async move {
                assert!(tokio::runtime::Handle::try_current().is_ok());
                drop(handle);
            });
            drop_runtime_safely(server_rt);
        }

        // Also verify shutdown_handle_detached runs without panicking on tokio::time::timeout.
        let server_rt = Arc::new(build_python_runtime().expect("build server runtime"));
        let mut config = McpHttpConfig::default();
        config.server.port = 0;
        config.server.self_probe_timeout_ms = 0;
        config.gateway.gateway_port = 0;
        let inner = server_rt
            .block_on(McpHttpServer::new(Arc::new(ToolRegistry::new()), config).start())
            .expect("start server");
        shutdown_handle_detached(inner, server_rt);
    }

    #[test]
    fn drop_runtime_safely_never_blocks_on_active_blocking_task() {
        for shared in [false, true] {
            let rt = Arc::new(build_python_runtime().expect("build runtime"));
            let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
            let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
            let _task = rt.spawn_blocking(move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
            });
            entered_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("blocking task entered");

            let extra_ref = if shared { Some(Arc::clone(&rt)) } else { None };
            let started = std::time::Instant::now();
            drop_runtime_safely(rt);
            if let Some(extra) = extra_ref {
                drop_runtime_safely(extra);
            }
            assert!(
                started.elapsed() < Duration::from_millis(200),
                "drop_runtime_safely blocked for {:?}",
                started.elapsed()
            );
            let _ = release_tx.send(());
        }
    }
}
