//! Script execution helpers for the skill catalog.
//!
//! Provides two execution paths used by [`SkillCatalog::load_skill`]:
//!
//! 1. **In-process** (preferred when running inside a DCC application):
//!    The script is executed directly inside the current Python interpreter
//!    via PyO3.  This is correct for Maya, Blender, Houdini, etc. because
//!    the host DCC already provides its own interpreter with all DCC modules
//!    available (`maya.cmds`, `bpy`, `hou`, …).  Spawning a subprocess in
//!    that scenario would start a *second* interpreter (or a whole new DCC
//!    instance when `DCC_MCP_PYTHON_EXECUTABLE` is set to `mayapy`), which
//!    has no access to the live scene.
//!
//! 2. **Subprocess** (fallback for standalone / non-DCC environments):
//!    The original behaviour — spawn `python` (or the executable named by
//!    `DCC_MCP_PYTHON_EXECUTABLE`) as a child process and communicate via
//!    stdin/stdout JSON.  Still required when dcc-mcp-core runs outside of
//!    a DCC process (e.g. a standalone gateway, test harness, or a DCC that
//!    has no embedded Python).
//!
//! The catalog switches between these paths automatically: if a
//! [`ScriptExecutorFn`] has been registered (via
//! [`SkillCatalog::with_in_process_executor`]) it is used; otherwise the
//! subprocess path is taken.

use dcc_mcp_models::{ExecutionMode, JobStrategy, ThreadAffinity, ToolDeclaration};
use parking_lot::{Condvar, Mutex};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

#[cfg(feature = "python-bindings")]
use dcc_mcp_actions::{DispatchJobContext, current_dispatch_job_context};
#[cfg(feature = "python-bindings")]
use pyo3::prelude::*;
#[cfg(feature = "python-bindings")]
use pyo3::types::PyDict;

/// Metadata passed to an in-process skill executor for a specific tool call.
#[derive(Clone, Debug)]
pub struct ScriptExecutionContext {
    pub action_name: String,
    pub skill_name: Option<String>,
    pub thread_affinity: ThreadAffinity,
    pub enforce_thread_affinity: bool,
    pub execution: ExecutionMode,
    pub timeout_hint_secs: Option<u32>,
    pub job_strategy: JobStrategy,
}

/// Opaque continuation callback retained between the bounded host phase and
/// the request/job worker. The callback never crosses the MCP/REST wire.
pub type SplitPhaseContinuation =
    dyn Fn(SplitPhaseControl) -> Result<serde_json::Value, String> + Send + Sync;

#[derive(Clone)]
pub struct SplitPhaseControl {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
    lifecycle: Weak<SplitPhaseStore>,
    generation: u64,
}

impl SplitPhaseControl {
    pub fn cancelled(&self) -> bool {
        if self.cancelled.load(Ordering::Acquire) || Instant::now() >= self.deadline {
            return true;
        }
        let Some(store) = self.lifecycle.upgrade() else {
            return true;
        };
        store.shutdown.load(Ordering::Acquire) || store.generation() != self.generation
    }

    pub fn check(&self) -> Result<(), String> {
        if self.cancelled() {
            Err("split-phase continuation cancelled before durable commit".to_string())
        } else {
            Ok(())
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

pub struct SplitPhaseRegistration {
    id: String,
    pub callback: Arc<SplitPhaseContinuation>,
    pub timeout: Duration,
    pub created_at: Instant,
    store: Weak<SplitPhaseStore>,
    control: SplitPhaseControl,
}

impl SplitPhaseRegistration {
    pub fn commit_allowed(&self) -> bool {
        self.control.check().is_ok()
    }

    pub fn cancel(&self) {
        self.control.cancel();
    }
    pub fn control(&self) -> SplitPhaseControl {
        self.control.clone()
    }
}

impl Drop for SplitPhaseRegistration {
    fn drop(&mut self) {
        self.control.cancel();
        if let Some(store) = self.store.upgrade() {
            store.active.lock().remove(&self.id);
        }
    }
}

pub struct SplitPhaseStore {
    owner: String,
    generation: std::sync::atomic::AtomicU64,
    shutdown: std::sync::atomic::AtomicBool,
    /// Serializes admission with shutdown/generation transitions.
    admission: Mutex<()>,
    entries: Mutex<HashMap<String, SplitPhaseRegistration>>,
    active: Mutex<HashMap<String, SplitPhaseControl>>,
}

static SPLIT_PHASE_STORES: OnceLock<Mutex<HashMap<String, Weak<SplitPhaseStore>>>> =
    OnceLock::new();

fn stores() -> &'static Mutex<HashMap<String, Weak<SplitPhaseStore>>> {
    SPLIT_PHASE_STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

impl SplitPhaseStore {
    pub fn new() -> Arc<Self> {
        let store = Arc::new(Self {
            owner: uuid::Uuid::new_v4().to_string(),
            generation: std::sync::atomic::AtomicU64::new(0),
            shutdown: std::sync::atomic::AtomicBool::new(false),
            admission: Mutex::new(()),
            entries: Mutex::new(HashMap::new()),
            active: Mutex::new(HashMap::new()),
        });
        stores()
            .lock()
            .insert(store.owner.clone(), Arc::downgrade(&store));
        let weak = Arc::downgrade(&store);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(store) = weak.upgrade() else { break };
                store.reap_expired();
            }
        });
        store
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn register(
        self: &Arc<Self>,
        continuation: Arc<SplitPhaseContinuation>,
        timeout: Duration,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let _admission = self.admission.lock();
        if self.shutdown.load(std::sync::atomic::Ordering::Acquire) {
            // Preserve the marker shape for callers while ensuring the
            // rejected registration has no retained callback to execute.
            return id;
        }
        let generation = self.generation();
        let control = SplitPhaseControl {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + timeout.min(Duration::from_secs(300)),
            lifecycle: Arc::downgrade(self),
            generation,
        };
        self.entries.lock().insert(
            id.clone(),
            SplitPhaseRegistration {
                id: id.clone(),
                callback: continuation,
                timeout,
                created_at: Instant::now(),
                store: Arc::downgrade(self),
                control,
            },
        );
        id
    }

    pub fn take(&self, id: &str) -> Option<SplitPhaseRegistration> {
        let _admission = self.admission.lock();
        self.take_inner(id)
    }

    fn take_inner(&self, id: &str) -> Option<SplitPhaseRegistration> {
        self.reap_expired();
        let registration = self.entries.lock().remove(id);
        if let Some(registration) = registration.as_ref() {
            self.active
                .lock()
                .insert(id.to_owned(), registration.control());
        }
        registration
    }

    pub fn reap_expired(&self) {
        let mut entries = self.entries.lock();
        entries.retain(|_, value| {
            value.created_at.elapsed() < value.timeout.min(Duration::from_secs(300))
        });
    }

    pub fn take_if_generation(&self, id: &str, generation: u64) -> Option<SplitPhaseRegistration> {
        let _admission = self.admission.lock();
        (self.generation() == generation)
            .then(|| self.take_inner(id))
            .flatten()
    }

    pub fn drain(&self) {
        let _admission = self.admission.lock();
        self.shutdown
            .store(true, std::sync::atomic::Ordering::Release);
        self.entries.lock().clear();
        for control in self.active.lock().values() {
            control.cancel();
        }
        self.active.lock().clear();
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn resume(&self) {
        let _admission = self.admission.lock();
        self.shutdown
            .store(false, std::sync::atomic::Ordering::Release);
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for SplitPhaseStore {
    fn drop(&mut self) {
        self.entries.lock().clear();
        self.active.lock().clear();
        stores().lock().remove(&self.owner);
    }
}

/// Take (consume) a continuation by id. Consumption enforces one-shot
/// ownership and prevents replay after a terminal result.
pub fn take_split_phase_continuation(owner: &str, id: &str) -> Option<SplitPhaseRegistration> {
    stores().lock().get(owner).and_then(Weak::upgrade)?.take(id)
}

pub fn take_split_phase_continuation_if_generation(
    owner: &str,
    id: &str,
    generation: u64,
) -> Option<SplitPhaseRegistration> {
    stores()
        .lock()
        .get(owner)
        .and_then(Weak::upgrade)?
        .take_if_generation(id, generation)
}

/// Extract the reserved transport marker from a handler output.
pub fn split_phase_marker(value: &serde_json::Value) -> Option<(&str, &str, u64)> {
    value.get("_dcc_mcp_split_phase").and_then(|v| {
        if v.get("kind").and_then(serde_json::Value::as_str) != Some("continuation.v1") {
            return None;
        }
        Some((
            v.get("owner")?.as_str()?,
            v.get("continuation_id")?.as_str()?,
            v.get("generation")?.as_u64()?,
        ))
    })
}

/// Return whether a value carries the reserved split-phase field, even when
/// its payload is malformed. Callers at transport boundaries must fail closed
/// instead of treating malformed reserved data as ordinary handler output.
pub fn has_split_phase_marker(value: &serde_json::Value) -> bool {
    value.get("_dcc_mcp_split_phase").is_some()
}

/// Python-facing read-only view of a Rust cancellation probe.
#[cfg(feature = "python-bindings")]
#[pyclass(frozen)]
pub struct DispatchCancellationProbe {
    pub context: DispatchJobContext,
    pub control: Option<SplitPhaseControl>,
}

#[cfg(feature = "python-bindings")]
#[pymethods]
impl DispatchCancellationProbe {
    #[getter]
    fn cancelled(&self) -> bool {
        self.context.is_cancelled()
            || self
                .control
                .as_ref()
                .map_or(false, SplitPhaseControl::cancelled)
    }

    fn check(&self) -> PyResult<()> {
        if self.cancelled() {
            Err(pyo3::exceptions::PyRuntimeError::new_err(
                "split-phase continuation cancelled before durable commit",
            ))
        } else {
            Ok(())
        }
    }

    #[getter]
    fn job_id(&self) -> &str {
        self.context.job_id()
    }
}

/// Construct a Python cancellation probe for a retained continuation.
#[cfg(feature = "python-bindings")]
pub fn cancellation_probe(
    py: Python<'_>,
    context: DispatchJobContext,
    control: SplitPhaseControl,
) -> PyResult<Py<PyAny>> {
    Ok(Py::new(
        py,
        DispatchCancellationProbe {
            context,
            control: Some(control),
        },
    )?
    .into_any())
}

/// Add server-owned job identity and a read-only cancellation probe to Python
/// executor keyword arguments.
#[cfg(feature = "python-bindings")]
pub fn set_job_context_kwargs(py: Python<'_>, kwargs: &Bound<'_, PyDict>) -> PyResult<()> {
    let job_context = current_dispatch_job_context();
    if let Some(job_context) = job_context {
        kwargs.set_item("job_id", job_context.job_id())?;
        kwargs.set_item(
            "cancel_token",
            Py::new(
                py,
                DispatchCancellationProbe {
                    context: job_context,
                    control: None,
                },
            )?,
        )?;
    } else {
        kwargs.set_item("job_id", py.None())?;
        kwargs.set_item("cancel_token", py.None())?;
    }
    Ok(())
}

#[cfg(feature = "python-bindings")]
fn signature_accepts(
    signature: &Bound<'_, PyAny>,
    script_path: &str,
    params: &Bound<'_, PyAny>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<bool> {
    match signature.call_method("bind", (script_path, params), kwargs) {
        Ok(_) => Ok(true),
        Err(err) if err.is_instance_of::<pyo3::exceptions::PyTypeError>(signature.py()) => {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Invoke an in-process Python executor without re-running user code when its
/// callable signature only supports an older metadata contract.
#[cfg(feature = "python-bindings")]
pub fn call_python_executor<'py>(
    py: Python<'py>,
    executor: &Py<PyAny>,
    script_path: &str,
    params: &Bound<'py, PyAny>,
    kwargs: &Bound<'py, PyDict>,
) -> PyResult<Py<PyAny>> {
    let signature = match py
        .import("inspect")
        .and_then(|inspect| inspect.call_method1("signature", (executor.bind(py),)))
    {
        Ok(signature) => signature,
        Err(err)
            if err.is_instance_of::<pyo3::exceptions::PyTypeError>(py)
                || err.is_instance_of::<pyo3::exceptions::PyValueError>(py) =>
        {
            return executor.call(py, (script_path, params), Some(kwargs));
        }
        Err(err) => return Err(err),
    };

    if signature_accepts(&signature, script_path, params, Some(kwargs))? {
        return executor.call(py, (script_path, params), Some(kwargs));
    }

    for keys in [
        &[
            "action_name",
            "skill_name",
            "thread_affinity",
            "execution",
            "timeout_hint_secs",
            "job_id",
            "cancel_token",
        ][..],
        &[
            "action_name",
            "skill_name",
            "thread_affinity",
            "execution",
            "timeout_hint_secs",
        ][..],
    ] {
        let legacy_kwargs = PyDict::new(py);
        for key in keys {
            if let Some(value) = kwargs.get_item(*key)? {
                legacy_kwargs.set_item(*key, value)?;
            }
        }
        if signature_accepts(&signature, script_path, params, Some(&legacy_kwargs))? {
            return executor.call(py, (script_path, params), Some(&legacy_kwargs));
        }
    }

    if signature_accepts(&signature, script_path, params, None)? {
        return executor.call1(py, (script_path, params));
    }

    // Preserve Python's native error for unsupported signatures. The bind
    // probes above never execute user code, and the executor is called once.
    executor.call(py, (script_path, params), Some(kwargs))
}

#[cfg(all(test, feature = "python-bindings"))]
mod python_executor_compat_tests {
    use std::sync::Once;

    use pyo3::ffi::c_str;

    use super::*;

    static PYTHON_INIT: Once = Once::new();

    fn executor_kwargs<'py>(py: Python<'py>) -> Bound<'py, PyDict> {
        let kwargs = PyDict::new(py);
        for key in [
            "action_name",
            "skill_name",
            "thread_affinity",
            "execution",
            "timeout_hint_secs",
            "job_strategy",
            "job_id",
            "cancel_token",
        ] {
            kwargs.set_item(key, py.None()).unwrap();
        }
        kwargs
    }

    #[test]
    fn supports_all_executor_generations_without_reexecuting_type_errors() {
        PYTHON_INIT.call_once(Python::initialize);
        Python::attach(|py| {
            let params = PyDict::new(py);
            let kwargs = executor_kwargs(py);
            for (source, expected) in [
                (
                    c_str!(
                        "lambda path, params, *, action_name, skill_name, thread_affinity, execution, timeout_hint_secs, job_id, cancel_token: 'full'"
                    ),
                    "full",
                ),
                (
                    c_str!(
                        "lambda path, params, *, action_name, skill_name, thread_affinity, execution, timeout_hint_secs: 'legacy'"
                    ),
                    "legacy",
                ),
                (c_str!("lambda path, params: 'positional'"), "positional"),
            ] {
                let executor = py.eval(source, None, None).unwrap().unbind();
                let result =
                    call_python_executor(py, &executor, "skill.py", params.as_any(), &kwargs)
                        .unwrap();
                assert_eq!(result.bind(py).extract::<String>().unwrap(), expected);
            }

            let globals = PyDict::new(py);
            py.run(
                c_str!(
                    r#"
calls = []
def executor(path, params, **kwargs):
    calls.append(1)
    raise TypeError("internal executor error")
"#
                ),
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let executor = globals
                .get_item("executor")
                .unwrap()
                .expect("executor")
                .unbind();
            let err = call_python_executor(py, &executor, "skill.py", params.as_any(), &kwargs)
                .expect_err("internal TypeError must escape");
            assert!(err.to_string().contains("internal executor error"));
            assert_eq!(
                globals
                    .get_item("calls")
                    .unwrap()
                    .expect("calls")
                    .len()
                    .unwrap(),
                1
            );
        });
    }
}

/// A pluggable script executor that runs a skill script inside the **current**
/// process rather than spawning a child process.
///
/// DCC adapters (Maya, Blender, Houdini…) should register one of these via
/// [`SkillCatalog::with_in_process_executor`] so that skill scripts are
/// executed inside the host DCC's own Python interpreter instead of being
/// dispatched to a subprocess.
///
/// The closure receives:
/// - `script_path` — absolute path to the `.py` script to execute.
/// - `params`      — the tool's input parameters as a `serde_json::Value`.
/// - `context`     — action/execution metadata used by host dispatchers.
///
/// It must return `Ok(Value)` on success or `Err(String)` on failure.
pub type ScriptExecutorFn = dyn Fn(String, serde_json::Value, ScriptExecutionContext) -> Result<serde_json::Value, String>
    + Send
    + Sync;

/// Execute a skill script **in-process** using PyO3.
///
/// This is the preferred execution path when dcc-mcp-core is embedded inside
/// a DCC application (Maya, Blender, Houdini, …).  The script is loaded via
/// `importlib.util` inside the *current* Python interpreter — the one already
/// running inside the DCC — so all host modules (`maya.cmds`, `bpy`, `hou`, …)
/// are available without spawning any external process.
///
/// The script receives the input parameters via a `__mcp_params__` global dict
/// so it can access them with `params = globals().get("__mcp_params__", {})`.
/// The script is expected to set a `__mcp_result__` module-level variable to a
/// JSON-serialisable dict before returning.
///
/// # Fallback
/// If the `python-bindings` Cargo feature is not enabled (i.e. PyO3 is not
/// available) this function is not compiled and the catalog falls back to the
/// subprocess path automatically.
#[cfg(feature = "python-bindings")]
#[allow(dead_code)] // Available for DCC adapters that invoke it directly
pub(crate) fn execute_script_in_process(
    script_path: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use dcc_mcp_pybridge::py_json::{json_value_to_pyobject, py_any_to_json_value};
    use pyo3::prelude::*;
    use pyo3::types::PyDict;

    Python::try_attach(|py| {
        // Build a glue script that loads the target via importlib.util,
        // injects __mcp_params__, executes the module, and captures
        // __mcp_result__ — all in a single `eval`-friendly expression.
        //
        // We cannot use `PyModule::from_code` here because its signature
        // requires `&CStr` literals which cannot hold runtime strings in
        // PyO3 0.28.  Using `py.run(CStr)` has the same limitation.
        // Instead we delegate fully to Python's own importlib so that the
        // script has a proper `__spec__` and the DCC's import hooks fire.
        let params_obj =
            json_value_to_pyobject(py, &params).map_err(|e| format!("params → Python: {e}"))?;

        let glue = PyDict::new(py);
        glue.set_item("_script_path", script_path)
            .map_err(|e| format!("PyO3 glue dict: {e}"))?;
        glue.set_item("_params", params_obj)
            .map_err(|e| format!("PyO3 glue dict: {e}"))?;

        // Execute via Python eval — the code string is built at runtime so
        // there is no need for `c_str!` macros.
        let run_code = r#"
import importlib.util as _ilu, types as _types
_spec = _ilu.spec_from_file_location("__mcp_skill__", _script_path)
_mod = _ilu.module_from_spec(_spec)
_mod.__mcp_params__ = _params
_spec.loader.exec_module(_mod)
getattr(_mod, "__mcp_result__", {"success": True, "message": ""})
"#;

        // `py.eval_bound` accepts a `&str` in PyO3 0.28
        let result_obj = py
            .eval(
                pyo3::ffi::c_str!(
                    r#"
import importlib.util as _ilu
_spec = _ilu.spec_from_file_location("__mcp_skill__", _script_path)
_mod = _ilu.module_from_spec(_spec)
_mod.__mcp_params__ = _params
_spec.loader.exec_module(_mod)
getattr(_mod, "__mcp_result__", {"success": True, "message": ""})
"#
                ),
                None,
                Some(&glue),
            )
            .map_err(|e| format!("in-process script '{script_path}' failed: {e}"))?;

        let _ = run_code; // silence unused warning
        py_any_to_json_value(&result_obj).map_err(|e| format!("result → JSON: {e}"))
    })
    .ok_or_else(|| {
        format!(
            "Python interpreter is not initialized or the GIL is not held; \
             cannot execute '{script_path}' in-process. \
             Hint: ensure Python is initialized and you are calling this \
             from the main Python thread, or register an in-process executor \
             via SkillCatalog::with_in_process_executor."
        )
    })
    .and_then(|r| r)
}

/// Resolve which script file backs a tool declaration.
///
/// Priority:
/// 1. `tool_decl.source_file` — explicit path set in ToolDeclaration
/// 2. A script whose stem matches the tool name in the skill's scripts list
/// 3. The only script in the skill (if exactly one exists)
pub fn resolve_tool_script(
    tool_decl: &ToolDeclaration,
    scripts: &[String],
    skill_path: &std::path::Path,
) -> Option<String> {
    // 1. Explicit source_file on the tool declaration
    if !tool_decl.source_file.is_empty() {
        let p = std::path::Path::new(&tool_decl.source_file);
        // If relative, resolve against the skill root directory so that
        // the subprocess always receives an absolute path regardless of CWD.
        if p.is_relative() {
            let abs = skill_path.join(p);
            return Some(abs.to_string_lossy().into_owned());
        }
        return Some(tool_decl.source_file.clone());
    }

    // Extract bare tool name (after __ if present)
    let tool_name = if tool_decl.name.contains("__") {
        tool_decl.name.split("__").last().unwrap_or(&tool_decl.name)
    } else {
        &tool_decl.name
    };
    let tool_name_lower = tool_name.to_lowercase().replace('-', "_");

    // 2. Script whose stem matches the tool name
    for script in scripts {
        let stem = std::path::Path::new(script)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
            .replace('-', "_");
        if stem == tool_name_lower {
            // Resolve against skill_path if relative
            let p = std::path::Path::new(script);
            if p.is_relative() {
                let abs = skill_path.join(p);
                return Some(abs.to_string_lossy().into_owned());
            }
            return Some(script.clone());
        }
    }

    // 3. Single-script skill — the one script backs all tools
    if scripts.len() == 1 {
        let p = std::path::Path::new(&scripts[0]);
        if p.is_relative() {
            let abs = skill_path.join(p);
            return Some(abs.to_string_lossy().into_owned());
        }
        return Some(scripts[0].clone());
    }

    None
}

/// Execute a skill script as a subprocess.
///
/// Parameters are passed in **two complementary ways** so that scripts can use
/// whichever convention they prefer:
///
/// 1. **stdin (preferred)** — the full params JSON object is written to the
///    child's stdin.  Scripts read it with `json.load(sys.stdin)`.
///
/// 2. **CLI flags (argparse-compatible)** — each top-level string/number/bool
///    key in `params` is also appended as `--<key> <value>` so that scripts
///    that use `argparse` work without any modification.
///
/// The script is expected to write a JSON result to stdout and exit 0 on
/// success, or exit non-zero on failure (stderr is captured for the error
/// message).
///
/// Returns `Ok(Value)` on success, `Err(String)` on failure.
/// `dcc` values that require a DCC-specific Python interpreter (mayapy, blender --python,
/// hython, 3dsmaxpy…). When a skill declares one of these and neither
/// `DCC_MCP_PYTHON_EXECUTABLE` nor `DCC_MCP_PYTHON_INIT_SNIPPET` is exported, the
/// worker would silently fall back to the ambient `python` on PATH — where
/// `import maya.cmds` either fails outright or resolves to an unusable stub.
/// Returning a structured error in that case is far better than the previous
/// behaviour where commands like `cmds.polySphere(...)` raised
/// `AttributeError` mid-skill (see issue #231).
const DCC_NAMES_REQUIRING_HOST_PYTHON: &[&str] = &[
    "maya",
    "blender",
    "houdini",
    "3dsmax",
    "max",
    "nuke",
    "katana",
    "cinema4d",
    "c4d",
    "modo",
    "motionbuilder",
];

// GUI-binary detection moved to `crate::gui_executable` (issue #524) so
// every DCC plugin can reach the same lookup table via
// `dcc_mcp_skills::is_gui_executable`.

/// Maximum byte length for a string parameter to be expanded as a `--key value`
/// CLI flag. Strings beyond this threshold still reach the script via the
/// stdin JSON payload but are omitted from `argv` so they can not exceed the
/// platform command-line limit (Windows `CreateProcess` caps the full command
/// line at 32 768 chars). 8 KiB is a conservative ceiling that leaves headroom
/// for the script path, other flags, and the interpreter wrapper.
const MAX_CLI_FLAG_VALUE_BYTES: usize = 8 * 1024;

/// Return `true` when a command-line `program` is resolvable on PATH.
///
/// Used by the `.ps1` dispatch arm to prefer PowerShell 7 (`pwsh`) when it
/// is installed and fall back to the Windows-builtin `powershell` otherwise.
fn which_program(program: &str) -> bool {
    let path_var = match std::env::var_os("PATH") {
        Some(v) => v,
        None => return false,
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(|s| s.to_string())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in &exts {
            let candidate = dir.join(format!("{program}{ext}"));
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}

#[cfg(any(feature = "python-bindings", test))]
pub(super) fn is_python_cli_executable(path: &std::path::Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    stem.starts_with("python")
        || stem.starts_with("pypy")
        || matches!(stem.as_str(), "mayapy" | "hython" | "c4dpy" | "3dsmaxpy")
}

#[cfg(feature = "python-bindings")]
fn attached_python_executable() -> Option<String> {
    use pyo3::prelude::*;

    Python::try_attach(|py| {
        let executable = py
            .import("sys")
            .ok()?
            .getattr("executable")
            .ok()?
            .extract::<String>()
            .ok()?;
        let path = std::path::Path::new(&executable);
        (path.is_file() && is_python_cli_executable(path)).then_some(executable)
    })
    .flatten()
}

#[cfg(not(feature = "python-bindings"))]
fn attached_python_executable() -> Option<String> {
    None
}

/// Default timeout for subprocess skill scripts when neither `timeout_hint_secs`
/// nor `DCC_MCP_SCRIPT_TIMEOUT_SECS` is configured.
pub(crate) const DEFAULT_SCRIPT_TIMEOUT_SECS: u64 = 120;

/// Upper bound applied to subprocess script timeouts (1 hour).
pub(crate) const MAX_SCRIPT_TIMEOUT_SECS: u64 = 3600;

/// Default maximum number of concurrent subprocess skill executions.
pub(crate) const DEFAULT_MAX_CONCURRENT_SCRIPTS: usize = 16;

/// Bounded counting semaphore gating concurrent subprocess script spawns.
pub(crate) struct SubprocessSemaphore {
    limit: usize,
    active: Mutex<usize>,
    cvar: Condvar,
}

impl SubprocessSemaphore {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            active: Mutex::new(0),
            cvar: Condvar::new(),
        }
    }

    pub(crate) fn from_env() -> Self {
        let limit = std::env::var("DCC_MCP_MAX_CONCURRENT_SCRIPTS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_MAX_CONCURRENT_SCRIPTS);
        Self::new(limit)
    }

    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    pub(crate) fn acquire_until(&self, deadline: Instant) -> Option<SemaphorePermit<'_>> {
        let mut active = self.active.lock();
        loop {
            if *active < self.limit {
                *active += 1;
                return Some(SemaphorePermit { sem: self });
            }
            if Instant::now() >= deadline {
                return None;
            }
            let wait_res = self.cvar.wait_until(&mut active, deadline);
            if *active < self.limit {
                *active += 1;
                return Some(SemaphorePermit { sem: self });
            }
            if wait_res.timed_out() {
                return None;
            }
        }
    }
}

pub(crate) struct SemaphorePermit<'a> {
    sem: &'a SubprocessSemaphore,
}

impl Drop for SemaphorePermit<'_> {
    fn drop(&mut self) {
        let mut active = self.sem.active.lock();
        *active = active.saturating_sub(1);
        self.sem.cvar.notify_one();
    }
}

static SUBPROCESS_SEMAPHORE: OnceLock<SubprocessSemaphore> = OnceLock::new();

fn global_subprocess_semaphore() -> &'static SubprocessSemaphore {
    SUBPROCESS_SEMAPHORE.get_or_init(SubprocessSemaphore::from_env)
}

pub(crate) fn resolve_script_timeout(timeout_hint_secs: Option<u32>) -> Duration {
    if let Some(secs) = timeout_hint_secs.filter(|&s| s > 0) {
        return Duration::from_secs(u64::from(secs).min(MAX_SCRIPT_TIMEOUT_SECS));
    }
    if let Some(secs) = std::env::var("DCC_MCP_SCRIPT_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
    {
        return Duration::from_secs(secs.min(MAX_SCRIPT_TIMEOUT_SECS));
    }
    Duration::from_secs(DEFAULT_SCRIPT_TIMEOUT_SECS)
}

#[cfg(windows)]
struct ScriptJobHandle {
    _handle: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
fn assign_kill_on_close_job(child: &std::process::Child) -> std::io::Result<ScriptJobHandle> {
    use std::mem::size_of;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let configured = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    let process = child.as_raw_handle();
    let assigned =
        configured != 0 && unsafe { AssignProcessToJobObject(job, process as HANDLE) } != 0;
    if !assigned {
        let error = std::io::Error::last_os_error();
        unsafe { CloseHandle(job) };
        return Err(error);
    }
    Ok(ScriptJobHandle {
        _handle: unsafe { OwnedHandle::from_raw_handle(job as _) },
    })
}

fn kill_process_tree(
    child: &mut std::process::Child,
    #[cfg(windows)] job: Option<ScriptJobHandle>,
) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    #[cfg(windows)]
    drop(job);
    let _ = child.wait();
}

pub(crate) fn execute_script(
    script_path: &str,
    params: serde_json::Value,
    skill_dcc: Option<&str>,
) -> Result<serde_json::Value, String> {
    execute_script_with_timeout(script_path, params, skill_dcc, None)
}

pub(crate) fn execute_script_with_timeout(
    script_path: &str,
    params: serde_json::Value,
    skill_dcc: Option<&str>,
    timeout_hint_secs: Option<u32>,
) -> Result<serde_json::Value, String> {
    let timeout = resolve_script_timeout(timeout_hint_secs);
    execute_script_with_options(
        script_path,
        params,
        skill_dcc,
        timeout,
        global_subprocess_semaphore(),
    )
}

pub(crate) fn execute_script_with_options(
    script_path: &str,
    mut params: serde_json::Value,
    skill_dcc: Option<&str>,
    timeout: Duration,
    semaphore: &SubprocessSemaphore,
) -> Result<serde_json::Value, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    if let Some(object) = params.as_object_mut() {
        object.retain(|key, _| !key.starts_with('_'));
    }
    let params_json = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());

    let path = std::path::Path::new(script_path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    // Resolve the Python interpreter:
    // 1. DCC_MCP_PYTHON_EXECUTABLE env var (explicit override, e.g. mayapy)
    // 2. The Python interpreter already attached through PyO3. This preserves
    //    virtual-environment package visibility even when that environment is
    //    not first on PATH.
    // 3. Fall back to the `python` command on PATH for pure-Rust callers.
    let python_exe_override = std::env::var("DCC_MCP_PYTHON_EXECUTABLE").ok();
    let attached_python_exe = python_exe_override
        .is_none()
        .then(attached_python_executable)
        .flatten();
    let python_exe = python_exe_override
        .clone()
        .or_else(|| attached_python_exe.clone())
        .unwrap_or_else(|| "python".to_string());

    // Optional: prepend a Python init snippet before running the skill script.
    // DCC_MCP_PYTHON_INIT_SNIPPET can contain a one-liner (semicolon separated)
    // to run before the script, e.g. "import maya.standalone; maya.standalone.initialize(name='python')"
    let init_snippet = std::env::var("DCC_MCP_PYTHON_INIT_SNIPPET").ok();

    // Fail-loud when a skill targeting a DCC host Python is about to be launched
    // through the ambient `python` on PATH (issue #231). A skill can opt out of
    // the check by setting `DCC_MCP_ALLOW_AMBIENT_PYTHON=1` (intended for test
    // harnesses and the stub-based `python` DCC).
    if (ext == "py" || ext == "pyw")
        && python_exe_override.is_none()
        && attached_python_exe.is_none()
        && init_snippet.is_none()
        && std::env::var("DCC_MCP_ALLOW_AMBIENT_PYTHON")
            .ok()
            .as_deref()
            != Some("1")
        && let Some(dcc) = skill_dcc
    {
        let dcc_lc = dcc.to_ascii_lowercase();
        if DCC_NAMES_REQUIRING_HOST_PYTHON.contains(&dcc_lc.as_str()) {
            let msg = format!(
                "Skill for DCC '{dcc}' cannot run with the ambient Python on PATH: \
                     `import {dcc_lc}.cmds` (or the equivalent) is either missing or a stub. \
                     Export DCC_MCP_PYTHON_EXECUTABLE to the DCC's host interpreter \
                     (e.g. mayapy, hython, 'blender --python') and DCC_MCP_PYTHON_INIT_SNIPPET \
                     to the per-DCC bootstrap code before starting the MCP server. \
                     Set DCC_MCP_ALLOW_AMBIENT_PYTHON=1 only for tests / stubs. \
                     See issue #231 for the contract."
            );
            tracing::error!(target: "dcc_mcp_skills::execute", %dcc, "{}", msg);
            return Err(msg);
        }
    }

    // Guard against accidentally pointing DCC_MCP_PYTHON_EXECUTABLE at a
    // GUI executable (e.g. maya.exe, Maya, blender.exe).  Spawning a GUI
    // as a Python interpreter will open a second DCC window instead of
    // running the skill script. Detection lives in
    // `crate::gui_executable` (issue #524) so other DCC plugins reach the
    // same lookup table.
    if let Some(ref exe) = python_exe_override
        && let Some(hint) = crate::gui_executable::is_gui_executable(std::path::Path::new(exe))
    {
        let suggestion = match hint.recommended_replacement.as_ref() {
            Some(p) => format!("Use the command-line interpreter at '{}'.", p.display()),
            None => "Use the command-line interpreter (e.g. mayapy, blender --python, hython) \
                         or leave DCC_MCP_PYTHON_EXECUTABLE unset to use the in-process executor."
                .to_string(),
        };
        let msg = format!(
            "DCC_MCP_PYTHON_EXECUTABLE points to a {} GUI executable '{}'. \
                 This will spawn a new DCC window instead of running the skill script. {}",
            hint.dcc_kind, exe, suggestion,
        );
        tracing::error!(target: "dcc_mcp_skills::execute", exe, dcc_kind = hint.dcc_kind, "{}", msg);
        return Err(msg);
    }

    // Build CLI args that argparse-based scripts can consume.
    // Only scalar values (string, number, bool) are expanded; objects/arrays
    // are left for the stdin JSON path. String values longer than
    // [`MAX_CLI_FLAG_VALUE_BYTES`] are also dropped from the CLI flags so
    // they can not blow past the platform's command-line limit (Windows
    // CreateProcess caps at 32 768 chars; *nix ARG_MAX is much larger but
    // still finite). Large values still reach the script via the stdin
    // JSON payload, so no information is lost.
    let mut cli_extra: Vec<String> = Vec::new();
    if let Some(obj) = params.as_object() {
        for (key, val) in obj {
            let flag = format!("--{}", key.replace('_', "-"));
            match val {
                serde_json::Value::String(s) => {
                    if s.len() > MAX_CLI_FLAG_VALUE_BYTES {
                        tracing::debug!(
                            target: "dcc_mcp_skills::execute",
                            key = %key,
                            value_bytes = s.len(),
                            limit_bytes = MAX_CLI_FLAG_VALUE_BYTES,
                            "skipping CLI flag expansion for oversized string param; \
                             value still delivered via stdin JSON"
                        );
                        continue;
                    }
                    cli_extra.push(flag);
                    cli_extra.push(s.clone());
                }
                serde_json::Value::Number(n) => {
                    cli_extra.push(flag);
                    cli_extra.push(n.to_string());
                }
                serde_json::Value::Bool(b) => {
                    // Boolean flags: --flag true / --flag false
                    cli_extra.push(flag);
                    cli_extra.push(b.to_string());
                }
                // Skip null / object / array — too complex for CLI args
                _ => {}
            }
        }
    }

    // Choose interpreter based on extension, appending the CLI extra args
    let (program, mut args): (String, Vec<String>) = match ext.as_str() {
        "py" => {
            if let Some(ref snippet) = init_snippet {
                // Wrap: python -c "exec(open(...).read())" with init prepended
                let wrapper = format!(
                    "exec(compile(open(r'{path}','r').read(), r'{path}', 'exec'), {{'__file__': r'{path}', '__name__': '__main__'}})",
                    path = script_path
                );
                let code = format!("{}; {}", snippet, wrapper);
                (python_exe, vec!["-c".to_string(), code])
            } else {
                (python_exe, vec![script_path.to_string()])
            }
        }
        "sh" | "bash" => ("bash".to_string(), vec![script_path.to_string()]),
        "bat" | "cmd" => (
            "cmd".to_string(),
            vec!["/C".to_string(), script_path.to_string()],
        ),
        "ps1" => (
            // pwsh (PowerShell 7+) is preferred when available; fall back to
            // the legacy `powershell` shipped with Windows. The launcher resolves
            // via PATH so both names work on the systems that have them.
            if which_program("pwsh") {
                "pwsh".to_string()
            } else {
                "powershell".to_string()
            },
            vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                script_path.to_string(),
            ],
        ),
        "mel" | "lua" | "hscript" | "maxscript" => (python_exe, vec![script_path.to_string()]),
        _ => (python_exe, vec![script_path.to_string()]),
    };
    // Append CLI flags after the script path (or after the -c "..." snippet)
    args.extend(cli_extra);

    let deadline = Instant::now() + timeout;
    let _permit = semaphore.acquire_until(deadline).ok_or_else(|| {
        format!(
            "Subprocess concurrency limit ({}) saturated while waiting to run '{script_path}'",
            semaphore.limit()
        )
    })?;

    let mut command = Command::new(&program);
    command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    // Force UTF-8 on Python child processes regardless of the host locale.
    // Windows defaults Python's stdio to the legacy ANSI code page (e.g.
    // cp1252), which silently corrupts non-ASCII params we ship as UTF-8
    // through stdin and any non-ASCII the script prints to stdout. Setting
    // both env vars below pins the child to UTF-8 on every platform; for
    // non-Python interpreters (bash, cmd, powershell) the variables are
    // simply ignored. PYTHONUTF8=1 also covers the open() / Path text I/O
    // the script itself does, which is the much more common bug surface.
    let interpreter_lower = std::path::Path::new(&program)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if interpreter_lower.starts_with("python") || interpreter_lower.starts_with("py") {
        command.env("PYTHONIOENCODING", "utf-8");
        command.env("PYTHONUTF8", "1");
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Failed to spawn '{script_path}': {e}"))?;

    #[cfg(windows)]
    let job = match assign_kill_on_close_job(&child) {
        Ok(job) => Some(job),
        Err(err) => {
            if matches!(child.try_wait(), Ok(Some(_))) {
                None
            } else {
                tracing::debug!(
                    target: "dcc_mcp_skills::execute",
                    error = %err,
                    "unable to assign script subprocess to kill-on-close job object"
                );
                None
            }
        }
    };

    // Spawn 3 detached OS threads to stream stdin and drain stdout/stderr
    // concurrently so large payloads never deadlock pipes and hung grandchildren
    // cannot block timeout return. Reader threads report completion through
    // channels so the main loop can enforce the deadline while collecting
    // output (a background descendant can hold a pipe open after the direct
    // child exits, which would otherwise make `JoinHandle::join` hang).
    let stdin_handle = child.stdin.take();
    let stdout_handle = child.stdout.take();
    let stderr_handle = child.stderr.take();

    let stdin_bytes = params_json.into_bytes();
    let _stdin_thread = stdin_handle.and_then(|mut stdin| {
        std::thread::Builder::new()
            .name("dcc-script-stdin".into())
            .spawn(move || {
                let _ = stdin.write_all(&stdin_bytes);
                // Dropping stdin closes the write end, sending EOF to the child.
            })
            .ok()
    });

    let mut stdout_rx: Option<std::sync::mpsc::Receiver<Vec<u8>>> = None;
    if let Some(mut stdout) = stdout_handle {
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name("dcc-script-stdout".into())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = stdout.read_to_end(&mut buf);
                let _ = tx.send(buf);
            }) {
            Ok(_) => stdout_rx = Some(rx),
            Err(e) => {
                // The child is already running: terminate and reap it before
                // returning, otherwise a sleeping script survives this call
                // after its semaphore permit is released.
                kill_process_tree(
                    &mut child,
                    #[cfg(windows)]
                    job,
                );
                return Err(format!(
                    "Failed to spawn stdout reader for '{script_path}': {e}"
                ));
            }
        }
    }

    let mut stderr_rx: Option<std::sync::mpsc::Receiver<Vec<u8>>> = None;
    if let Some(mut stderr) = stderr_handle {
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name("dcc-script-stderr".into())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                let _ = tx.send(buf);
            }) {
            Ok(_) => stderr_rx = Some(rx),
            Err(e) => {
                kill_process_tree(
                    &mut child,
                    #[cfg(windows)]
                    job,
                );
                return Err(format!(
                    "Failed to spawn stderr reader for '{script_path}': {e}"
                ));
            }
        }
    }

    let mut sleep_ms = 1u64;
    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();
    let mut stdout_done = stdout_rx.is_none();
    let mut stderr_done = stderr_rx.is_none();
    let status = loop {
        // Keep the deadline active until both the child has exited and all
        // output has been collected. A descendant that inherits the pipes can
        // otherwise keep the readers (and this call's semaphore permit) alive
        // indefinitely after the direct child exits.
        if Instant::now() >= deadline {
            kill_process_tree(
                &mut child,
                #[cfg(windows)]
                job,
            );
            return Err(format!(
                "Script '{script_path}' timed out after {:.1}s and was terminated",
                timeout.as_secs_f64()
            ));
        }

        if !stdout_done && let Some(rx) = stdout_rx.as_ref() {
            match rx.try_recv() {
                Ok(buf) => {
                    stdout_bytes = buf;
                    stdout_done = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => stdout_done = true,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if !stderr_done && let Some(rx) = stderr_rx.as_ref() {
            match rx.try_recv() {
                Ok(buf) => {
                    stderr_bytes = buf;
                    stderr_done = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => stderr_done = true,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        match child.try_wait() {
            Ok(Some(status)) if stdout_done && stderr_done => break status,
            Ok(Some(_)) | Ok(None) => {}
            Err(e) => {
                kill_process_tree(
                    &mut child,
                    #[cfg(windows)]
                    job,
                );
                return Err(format!("Script '{script_path}' execution failed: {e}"));
            }
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(sleep_ms)));
        sleep_ms = (sleep_ms * 2).min(25);
    };

    #[cfg(windows)]
    drop(job);

    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);

    if !status.success() {
        let code = status.code().unwrap_or(-1);
        let detail = if stderr.is_empty() {
            stdout.trim().to_string()
        } else {
            stderr.trim().to_string()
        };
        return Err(format!(
            "Script '{script_path}' exited with code {code}: {detail}"
        ));
    }

    // Try to parse stdout as JSON; fall back to plain text result
    let result_str = stdout.trim();
    if result_str.is_empty() {
        return Ok(serde_json::json!({"success": true, "message": ""}));
    }

    match serde_json::from_str::<serde_json::Value>(result_str) {
        Ok(v) => Ok(v),
        Err(_) => {
            // Plain text output — wrap it
            Ok(serde_json::json!({"success": true, "message": result_str}))
        }
    }
}
