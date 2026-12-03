//! C ABI host runtime wrappers around [`dcc_mcp_sdk::runtime::EmbeddedDccRuntime`].

use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use dcc_mcp_sdk::models::ThreadAffinity;
use dcc_mcp_sdk::runtime::{
    EmbeddedDccConfig, EmbeddedDccRuntime, StartedDccRuntime, ToolRegistrationSpec,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::types::{
    DccMcpBuffer, DccMcpStatus, DccMcpThreadAffinity, guard_ffi, read_utf8_slice, reset_out_buffer,
    write_error,
};

pub type DccMcpToolCallbackV1 = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        params_json: *const u8,
        params_len: usize,
        out_result_json: *mut DccMcpBuffer,
        out_error: *mut DccMcpBuffer,
    ) -> DccMcpStatus,
>;

pub type DccMcpUserDataDestroyV1 = Option<unsafe extern "C" fn(user_data: *mut c_void)>;

struct ForeignUserData {
    ptr: *mut c_void,
    destroy: DccMcpUserDataDestroyV1,
}

// Safety: C/C++ hosts explicitly opt into thread affinity (`ANY` vs `MAIN`) when
// registering `user_data`; `MAIN` callbacks only run inside `pump_main_thread`.
unsafe impl Send for ForeignUserData {}
unsafe impl Sync for ForeignUserData {}

impl Drop for ForeignUserData {
    fn drop(&mut self) {
        if let Some(destroy) = self.destroy
            && !self.ptr.is_null()
        {
            unsafe {
                destroy(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

pub struct DccMcpRuntimeHandle {
    tokio_rt: tokio::runtime::Runtime,
    runtime: EmbeddedDccRuntime,
    started: Mutex<Option<StartedDccRuntime>>,
}

#[derive(Debug, Default, Deserialize)]
struct SceneUpdatePayload {
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

/// Create an in-process DCC runtime handle from UTF-8 JSON (`EmbeddedDccConfig`).
///
/// # Safety
///
/// `out_handle` must be non-null; `options_json` must point to `options_len` valid bytes when `options_len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_create_v1(
    options_json: *const u8,
    options_len: usize,
    out_handle: *mut *mut DccMcpRuntimeHandle,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }
    if out_handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "out_handle must not be null",
            )
        };
    }
    unsafe {
        *out_handle = ptr::null_mut();
    }

    guard_ffi(out_error, || {
        let raw = match unsafe {
            read_utf8_slice(options_json, options_len, "options_json", out_error)
        } {
            Ok(s) => s,
            Err(status) => return status,
        };
        if raw.trim().is_empty() {
            return unsafe {
                write_error(
                    out_error,
                    DccMcpStatus::InvalidArgument,
                    "options_json must provide at least {\"dcc_type\": \"...\"}",
                )
            };
        }
        let config: EmbeddedDccConfig = match serde_json::from_str(raw) {
            Ok(c) => c,
            Err(err) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::JsonError,
                        format!("invalid EmbeddedDccConfig JSON: {err}"),
                    )
                };
            }
        };
        let runtime = match EmbeddedDccRuntime::new(config) {
            Ok(r) => r,
            Err(err) => {
                return unsafe {
                    write_error(out_error, DccMcpStatus::InvalidArgument, err.to_string())
                };
            }
        };
        let tokio_rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("dcc-mcp-ffi")
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::RuntimeError,
                        format!("failed to initialize Tokio runtime: {err}"),
                    )
                };
            }
        };

        let boxed = Box::new(DccMcpRuntimeHandle {
            tokio_rt,
            runtime,
            started: Mutex::new(None),
        });
        unsafe {
            *out_handle = Box::into_raw(boxed);
        }
        DccMcpStatus::Ok
    })
}

/// Register a native C/C++ tool callback with explicit thread affinity.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer; `callback` must be non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_register_tool_v1(
    handle: *mut DccMcpRuntimeHandle,
    spec_json: *const u8,
    spec_len: usize,
    affinity: i32,
    callback: DccMcpToolCallbackV1,
    destroy_user_data: DccMcpUserDataDestroyV1,
    user_data: *mut c_void,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }

    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }
    let Some(cb) = callback else {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "callback must not be null",
            )
        };
    };

    guard_ffi(out_error, || {
        let mapped_affinity = match affinity {
            x if x == DccMcpThreadAffinity::Any as i32 => ThreadAffinity::Any,
            x if x == DccMcpThreadAffinity::Main as i32 => ThreadAffinity::Main,
            other => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::InvalidArgument,
                        format!("unknown DccMcpThreadAffinity value: {other}"),
                    )
                };
            }
        };

        let spec_str = match unsafe { read_utf8_slice(spec_json, spec_len, "spec_json", out_error) }
        {
            Ok(s) => s,
            Err(status) => return status,
        };
        let mut spec: ToolRegistrationSpec = match serde_json::from_str(spec_str) {
            Ok(s) => s,
            Err(err) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::JsonError,
                        format!("invalid ToolRegistrationSpec JSON: {err}"),
                    )
                };
            }
        };
        if let Err(err) = dcc_mcp_sdk::naming::validate_tool_name(&spec.name) {
            return unsafe {
                write_error(out_error, DccMcpStatus::InvalidArgument, err.to_string())
            };
        }
        spec.thread_affinity = mapped_affinity;
        if matches!(mapped_affinity, ThreadAffinity::Main) {
            spec.enforce_thread_affinity = Some(true);
        }

        let rt_ref = unsafe { &*handle };
        let ud_for_closure = Arc::new(ForeignUserData {
            ptr: user_data,
            destroy: destroy_user_data,
        });
        let reg_res = rt_ref.runtime.register_tool(spec, move |params: Value| {
            let serialized = serde_json::to_vec(&params).unwrap_or_else(|_| b"{}".to_vec());
            let mut result_buf = DccMcpBuffer::empty();
            let mut err_buf = DccMcpBuffer::empty();
            let status = unsafe {
                cb(
                    ud_for_closure.ptr,
                    serialized.as_ptr(),
                    serialized.len(),
                    &mut result_buf,
                    &mut err_buf,
                )
            };
            let result_bytes = unsafe { result_buf.take_vec() };
            let err_bytes = unsafe { err_buf.take_vec() };

            if status == DccMcpStatus::Ok {
                if result_bytes.is_empty() {
                    Ok(json!({ "ok": true }))
                } else {
                    serde_json::from_slice::<Value>(&result_bytes)
                        .map_err(|e| format!("C callback returned invalid JSON: {e}"))
                }
            } else {
                let detail = String::from_utf8_lossy(&err_bytes).trim().to_string();
                if detail.is_empty() {
                    Err(format!("C callback failed with status {:?}", status))
                } else {
                    Err(detail)
                }
            }
        });

        match reg_res {
            Ok(()) => DccMcpStatus::Ok,
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::InvalidArgument, err.to_string())
            },
        }
    })
}

/// Discover declarative `SKILL.md` packages for this runtime's DCC type.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_discover_skills_v1(
    handle: *mut DccMcpRuntimeHandle,
    out_count: *mut usize,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }
    guard_ffi(out_error, || {
        let rt_ref = unsafe { &*handle };
        let count = rt_ref.runtime.discover_skills();
        if !out_count.is_null() {
            unsafe {
                *out_count = count;
            }
        }
        DccMcpStatus::Ok
    })
}

/// Start the embedded MCP Streamable HTTP + REST listener and return `RuntimeEndpointInfo` JSON.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_start_v1(
    handle: *mut DccMcpRuntimeHandle,
    out_endpoint_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_endpoint_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let rt_ref = unsafe { &*handle };
        let mut guard = rt_ref.started.lock();
        if let Some(existing) = guard.as_ref() {
            if !out_endpoint_json.is_null()
                && let Ok(bytes) = serde_json::to_vec(existing.info())
            {
                unsafe {
                    *out_endpoint_json = DccMcpBuffer::from_vec(bytes);
                }
            }
            return DccMcpStatus::Ok;
        }

        let started_res = rt_ref.tokio_rt.block_on(rt_ref.runtime.start());
        match started_res {
            Ok(started) => {
                if !out_endpoint_json.is_null()
                    && let Ok(bytes) = serde_json::to_vec(started.info())
                {
                    unsafe {
                        *out_endpoint_json = DccMcpBuffer::from_vec(bytes);
                    }
                }
                *guard = Some(started);
                DccMcpStatus::Ok
            }
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Non-blocking pump for `DCC_MCP_AFFINITY_MAIN` tool callbacks.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer and MUST be invoked
/// on the host application's main / UI / game thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_pump_main_thread_v1(
    handle: *mut DccMcpRuntimeHandle,
    max_jobs: usize,
    out_jobs_executed: *mut usize,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let rt_ref = unsafe { &*handle };
        let limit = if max_jobs == 0 { 16 } else { max_jobs };
        let outcome = rt_ref.runtime.pump_main_thread(limit);
        if !out_jobs_executed.is_null() {
            unsafe {
                *out_jobs_executed = outcome.jobs_executed;
            }
        }
        DccMcpStatus::Ok
    })
}

/// Dispatch a registered tool directly in-process and return the JSON result.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_dispatch_json_v1(
    handle: *mut DccMcpRuntimeHandle,
    tool_name: *const u8,
    name_len: usize,
    params_json: *const u8,
    params_len: usize,
    on_main_thread: bool,
    out_result_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_result_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let name = match unsafe { read_utf8_slice(tool_name, name_len, "tool_name", out_error) } {
            Ok(s) if !s.trim().is_empty() => s,
            Ok(_) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::InvalidArgument,
                        "tool_name must not be empty",
                    )
                };
            }
            Err(status) => return status,
        };
        let raw_params =
            match unsafe { read_utf8_slice(params_json, params_len, "params_json", out_error) } {
                Ok(s) => s,
                Err(status) => return status,
            };
        let params: Value = if raw_params.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(raw_params) {
                Ok(v) => v,
                Err(err) => {
                    return unsafe {
                        write_error(
                            out_error,
                            DccMcpStatus::JsonError,
                            format!("invalid params_json: {err}"),
                        )
                    };
                }
            }
        };

        let rt_ref = unsafe { &*handle };
        let res = if on_main_thread {
            rt_ref.runtime.dispatch_on_main_thread(name, params)
        } else {
            rt_ref.runtime.dispatch_inline(name, params)
        };
        match res {
            Ok(dispatch_result) => {
                if !out_result_json.is_null() {
                    let envelope = json!({
                        "action": dispatch_result.action,
                        "output": dispatch_result.output,
                        "validation_skipped": dispatch_result.validation_skipped,
                    });
                    if let Ok(bytes) = serde_json::to_vec(&envelope) {
                        unsafe {
                            *out_result_json = DccMcpBuffer::from_vec(bytes);
                        }
                    }
                }
                DccMcpStatus::Ok
            }
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Update live scene/version/display metadata from UTF-8 JSON.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_update_scene_v1(
    handle: *mut DccMcpRuntimeHandle,
    scene_json: *const u8,
    scene_len: usize,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let raw = match unsafe { read_utf8_slice(scene_json, scene_len, "scene_json", out_error) } {
            Ok(s) => s,
            Err(status) => return status,
        };
        let payload: SceneUpdatePayload = match serde_json::from_str(raw) {
            Ok(p) => p,
            Err(err) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::JsonError,
                        format!("invalid scene_json: {err}"),
                    )
                };
            }
        };
        let rt_ref = unsafe { &*handle };
        rt_ref
            .runtime
            .update_live_scene(payload.scene, payload.version, payload.display_name);
        DccMcpStatus::Ok
    })
}

/// Gracefully stop the HTTP listener and deregister from `FileRegistry`.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpRuntimeHandle`] pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_shutdown_v1(
    handle: *mut DccMcpRuntimeHandle,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_error);
    }
    if handle.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let rt_ref = unsafe { &*handle };
        let started = rt_ref.started.lock().take();
        if let Some(s) = started {
            rt_ref.tokio_rt.block_on(s.shutdown());
        }
        DccMcpStatus::Ok
    })
}

/// Destroy a runtime handle and clear `*handle = NULL`. Idempotent.
///
/// # Safety
///
/// `handle` may be null or point to a pointer previously returned by `dcc_mcp_runtime_create_v1`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_runtime_destroy_v1(handle: *mut *mut DccMcpRuntimeHandle) {
    if handle.is_null() {
        return;
    }
    let ptr = unsafe { *handle };
    if ptr.is_null() {
        return;
    }
    unsafe {
        *handle = ptr::null_mut();
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let boxed = unsafe { Box::from_raw(ptr) };
        let started = boxed.started.lock().take();
        if let Some(s) = started {
            boxed.tokio_rt.block_on(s.shutdown());
        }
        drop(boxed);
    }));
}
