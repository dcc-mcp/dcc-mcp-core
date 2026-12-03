//! C ABI control-plane wrappers around [`dcc_mcp_sdk::control_plane::DccControlPlane`].

use std::path::PathBuf;
use std::ptr;

use dcc_mcp_sdk::control_plane::{DccControlPlane, Endpoint, GatewayTarget, SearchRequest};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::types::{
    DccMcpBuffer, DccMcpStatus, guard_ffi, read_utf8_slice, reset_out_buffer, write_error,
};

pub struct DccMcpControlPlaneHandle {
    tokio_rt: tokio::runtime::Runtime,
    control_plane: DccControlPlane,
}

#[derive(Debug, Default, Deserialize)]
struct ControlPlaneOptions {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    registry_dir: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct FfiCallRequest {
    tool_slug: String,
    #[serde(default)]
    dcc_type: Option<String>,
    #[serde(default)]
    instance_id: Option<String>,
    #[serde(default = "default_empty_obj")]
    arguments: Value,
    #[serde(default)]
    meta: Option<Value>,
}

fn default_empty_obj() -> Value {
    json!({})
}

/// Create an in-process control-plane handle from empty or UTF-8 JSON options.
///
/// # Safety
///
/// `out_handle` must be non-null; `options_json` must point to `options_len` valid bytes when `options_len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_create_v1(
    options_json: *const u8,
    options_len: usize,
    out_handle: *mut *mut DccMcpControlPlaneHandle,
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
        let opts: ControlPlaneOptions = if raw.trim().is_empty() {
            ControlPlaneOptions::default()
        } else {
            match serde_json::from_str(raw) {
                Ok(o) => o,
                Err(err) => {
                    return unsafe {
                        write_error(
                            out_error,
                            DccMcpStatus::JsonError,
                            format!("invalid ControlPlaneOptions JSON: {err}"),
                        )
                    };
                }
            }
        };

        let registry_dir = match opts.registry_dir {
            Some(dir) => dir,
            None => match dcc_mcp_sdk::gateway_ensure::default_registry_dir() {
                Ok(dir) => dir,
                Err(err) => {
                    return unsafe {
                        write_error(
                            out_error,
                            DccMcpStatus::IoError,
                            format!("resolving default registry_dir: {err}"),
                        )
                    };
                }
            },
        };
        let mode = opts.mode.as_deref().unwrap_or(if opts.base_url.is_some() {
            "remote"
        } else {
            "local"
        });

        let control_plane = match mode {
            "local" => DccControlPlane::new(
                GatewayTarget::Local,
                Endpoint::new(
                    opts.base_url
                        .unwrap_or_else(|| "http://127.0.0.1:9765".to_string()),
                ),
                registry_dir,
            ),
            "remote" => {
                let Some(url) = opts.base_url.filter(|u| !u.trim().is_empty()) else {
                    return unsafe {
                        write_error(
                            out_error,
                            DccMcpStatus::InvalidArgument,
                            "remote control-plane mode requires non-empty base_url",
                        )
                    };
                };
                let endpoint = Endpoint::new(url);
                let name = opts.name.unwrap_or_else(|| "remote".to_string());
                DccControlPlane::new(
                    GatewayTarget::Remote {
                        name,
                        endpoint: endpoint.clone(),
                    },
                    endpoint,
                    registry_dir,
                )
            }
            other => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::InvalidArgument,
                        format!(
                            "unsupported control-plane mode '{other}'; expected 'local' or 'remote'"
                        ),
                    )
                };
            }
        };

        let tokio_rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("dcc-mcp-ffi-cp")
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

        let boxed = Box::new(DccMcpControlPlaneHandle {
            tokio_rt,
            control_plane,
        });
        unsafe {
            *out_handle = Box::into_raw(boxed);
        }
        DccMcpStatus::Ok
    })
}

/// Return live DCC instances as UTF-8 JSON.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpControlPlaneHandle`] pointer; `out_json` must be non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_list_instances_json_v1(
    handle: *mut DccMcpControlPlaneHandle,
    out_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() || out_json.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle and out_json must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let cp = unsafe { &*handle };
        match cp.tokio_rt.block_on(cp.control_plane.list_instances()) {
            Ok(value) => write_json_output(out_json, out_error, &value),
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Search tools/skills across local `FileRegistry` or remote gateway (`SearchRequest` JSON).
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpControlPlaneHandle`] pointer; `out_json` must be non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_search_json_v1(
    handle: *mut DccMcpControlPlaneHandle,
    request_json: *const u8,
    request_len: usize,
    out_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() || out_json.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle and out_json must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let raw = match unsafe {
            read_utf8_slice(request_json, request_len, "request_json", out_error)
        } {
            Ok(s) => s,
            Err(status) => return status,
        };
        let req: SearchRequest = if raw.trim().is_empty() {
            SearchRequest::default()
        } else {
            match serde_json::from_str(raw) {
                Ok(r) => r,
                Err(err) => {
                    return unsafe {
                        write_error(
                            out_error,
                            DccMcpStatus::JsonError,
                            format!("invalid SearchRequest JSON: {err}"),
                        )
                    };
                }
            }
        };

        let cp = unsafe { &*handle };
        match cp.tokio_rt.block_on(cp.control_plane.search(req)) {
            Ok(value) => write_json_output(out_json, out_error, &value),
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Describe one `tool_slug` as UTF-8 JSON.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpControlPlaneHandle`] pointer; `out_json` must be non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_describe_json_v1(
    handle: *mut DccMcpControlPlaneHandle,
    tool_slug: *const u8,
    slug_len: usize,
    out_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() || out_json.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle and out_json must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let slug = match unsafe { read_utf8_slice(tool_slug, slug_len, "tool_slug", out_error) } {
            Ok(s) if !s.trim().is_empty() => s.to_string(),
            Ok(_) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::InvalidArgument,
                        "tool_slug must not be empty",
                    )
                };
            }
            Err(status) => return status,
        };

        let cp = unsafe { &*handle };
        match cp.tokio_rt.block_on(cp.control_plane.describe(slug)) {
            Ok(value) => write_json_output(out_json, out_error, &value),
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Invoke a tool via `DccControlPlane`.
///
/// # Safety
///
/// `handle` must be a valid [`DccMcpControlPlaneHandle`] pointer; `out_json` must be non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_call_json_v1(
    handle: *mut DccMcpControlPlaneHandle,
    request_json: *const u8,
    request_len: usize,
    out_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    unsafe {
        reset_out_buffer(out_json);
        reset_out_buffer(out_error);
    }
    if handle.is_null() || out_json.is_null() {
        return unsafe {
            write_error(
                out_error,
                DccMcpStatus::NullPointer,
                "handle and out_json must not be null",
            )
        };
    }

    guard_ffi(out_error, || {
        let raw = match unsafe {
            read_utf8_slice(request_json, request_len, "request_json", out_error)
        } {
            Ok(s) => s,
            Err(status) => return status,
        };
        let req: FfiCallRequest = match serde_json::from_str(raw) {
            Ok(r) => r,
            Err(err) => {
                return unsafe {
                    write_error(
                        out_error,
                        DccMcpStatus::JsonError,
                        format!("invalid call request JSON: {err}"),
                    )
                };
            }
        };

        let cp = unsafe { &*handle };
        match cp.tokio_rt.block_on(cp.control_plane.call(
            req.tool_slug,
            req.dcc_type,
            req.instance_id,
            req.arguments,
            req.meta,
        )) {
            Ok(value) => write_json_output(out_json, out_error, &value),
            Err(err) => unsafe {
                write_error(out_error, DccMcpStatus::RuntimeError, err.to_string())
            },
        }
    })
}

/// Destroy a control-plane handle and clear `*handle = NULL`. Idempotent.
///
/// # Safety
///
/// `handle` may be null or point to a pointer previously returned by `dcc_mcp_control_plane_create_v1`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcc_mcp_control_plane_destroy_v1(
    handle: *mut *mut DccMcpControlPlaneHandle,
) {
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
        drop(unsafe { Box::from_raw(ptr) });
    }));
}

fn write_json_output(
    out_json: *mut DccMcpBuffer,
    out_error: *mut DccMcpBuffer,
    value: &Value,
) -> DccMcpStatus {
    match serde_json::to_vec(value) {
        Ok(bytes) => {
            unsafe {
                *out_json = DccMcpBuffer::from_vec(bytes);
            }
            DccMcpStatus::Ok
        }
        Err(err) => unsafe {
            write_error(
                out_error,
                DccMcpStatus::JsonError,
                format!("failed to serialize JSON output: {err}"),
            )
        },
    }
}
