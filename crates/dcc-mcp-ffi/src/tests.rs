use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    DCC_MCP_ABI_MAJOR, DCC_MCP_ABI_MINOR, DccMcpAbiVersion, DccMcpBuffer, DccMcpControlPlaneHandle,
    DccMcpRuntimeHandle, DccMcpStatus, DccMcpThreadAffinity, dcc_mcp_abi_is_compatible_v1,
    dcc_mcp_abi_version_v1, dcc_mcp_buffer_free_v1, dcc_mcp_buffer_from_bytes_v1,
    dcc_mcp_control_plane_call_json_v1, dcc_mcp_control_plane_create_v1,
    dcc_mcp_control_plane_describe_json_v1, dcc_mcp_control_plane_destroy_v1,
    dcc_mcp_control_plane_list_instances_json_v1, dcc_mcp_control_plane_search_json_v1,
    dcc_mcp_runtime_create_v1, dcc_mcp_runtime_destroy_v1, dcc_mcp_runtime_pump_main_thread_v1,
    dcc_mcp_runtime_register_tool_v1, dcc_mcp_runtime_shutdown_v1, dcc_mcp_runtime_start_v1,
};

#[test]
fn abi_header_constants_and_version_check_stay_in_sync() {
    let header = include_str!("../include/dcc_mcp_abi.h");
    assert!(header.contains("#define DCC_MCP_ABI_MAJOR 1"));
    assert!(header.contains("#define DCC_MCP_ABI_MINOR 0"));
    assert!(header.contains("dcc_mcp_runtime_pump_main_thread_v1"));
    assert!(header.contains("dcc_mcp_control_plane_call_json_v1"));

    let mut ver = DccMcpAbiVersion {
        struct_size: 0,
        major: 0,
        minor: 0,
        patch: 0,
        reserved: 0,
    };
    let status = unsafe { dcc_mcp_abi_version_v1(&mut ver) };
    assert_eq!(status, DccMcpStatus::Ok);
    assert_eq!(ver.major, DCC_MCP_ABI_MAJOR);
    assert_eq!(ver.minor, DCC_MCP_ABI_MINOR);
    assert_eq!(
        ver.struct_size as usize,
        std::mem::size_of::<DccMcpAbiVersion>()
    );
    assert!(dcc_mcp_abi_is_compatible_v1(1, 0));
    assert!(!dcc_mcp_abi_is_compatible_v1(2, 0));
}

#[test]
fn buffer_free_is_idempotent_and_null_safe() {
    unsafe {
        dcc_mcp_buffer_free_v1(ptr::null_mut());
    }
    let payload = br#"{"hello":"unreal"}"#;
    let mut buf = DccMcpBuffer::empty();
    let status = unsafe { dcc_mcp_buffer_from_bytes_v1(payload.as_ptr(), payload.len(), &mut buf) };
    assert_eq!(status, DccMcpStatus::Ok);
    assert_eq!(buf.len, payload.len());
    unsafe {
        dcc_mcp_buffer_free_v1(&mut buf);
        assert!(buf.data.is_null());
        assert_eq!(buf.len, 0);
        // Repeated free is harmless.
        dcc_mcp_buffer_free_v1(&mut buf);
    }
}

struct CallbackContext {
    expected_thread: std::thread::ThreadId,
    dcc_label: &'static str,
    destroyed: Arc<AtomicBool>,
}

unsafe extern "C" fn destroy_callback_ctx(user_data: *mut c_void) {
    if !user_data.is_null() {
        let boxed = unsafe { Box::from_raw(user_data.cast::<CallbackContext>()) };
        boxed.destroyed.store(true, Ordering::SeqCst);
    }
}

unsafe extern "C" fn host_main_thread_callback(
    user_data: *mut c_void,
    params_json: *const u8,
    params_len: usize,
    out_result_json: *mut DccMcpBuffer,
    _out_error: *mut DccMcpBuffer,
) -> DccMcpStatus {
    let ctx = unsafe { &*(user_data.cast::<CallbackContext>()) };
    let slice = unsafe { std::slice::from_raw_parts(params_json, params_len) };
    let params: Value = serde_json::from_slice(slice).unwrap_or_else(|_| json!({}));
    let reply = json!({
        "dcc": ctx.dcc_label,
        "on_expected_main_thread": std::thread::current().id() == ctx.expected_thread,
        "entity": params["entity"],
    });
    let bytes = serde_json::to_vec(&reply).unwrap();
    unsafe { dcc_mcp_buffer_from_bytes_v1(bytes.as_ptr(), bytes.len(), out_result_json) }
}

#[rstest]
#[case("unreal", "unreal_level__place_mesh", "SM_Chair")]
#[case("maya", "maya_dag__create_joint", "root_jnt")]
fn c_abi_end_to_end_unreal_and_maya_main_thread_round_trip(
    #[case] dcc_type: &'static str,
    #[case] tool_name: &str,
    #[case] entity_name: &str,
) {
    let reg_dir = tempfile::tempdir().unwrap();
    let opts = json!({
        "dcc_type": dcc_type,
        "registry_dir": reg_dir.path(),
        "dcc_version": "2026.1",
        "scene": "shot_010",
    })
    .to_string();

    let mut rt_handle: *mut DccMcpRuntimeHandle = ptr::null_mut();
    let mut err = DccMcpBuffer::empty();
    let st =
        unsafe { dcc_mcp_runtime_create_v1(opts.as_ptr(), opts.len(), &mut rt_handle, &mut err) };
    assert_eq!(st, DccMcpStatus::Ok);

    // Spawn a dedicated "DCC Main/Game Thread" pumping `dcc_mcp_runtime_pump_main_thread_v1`.
    let raw_addr = rt_handle as usize;
    let stop = Arc::new(AtomicUsize::new(0));
    let stop_pump = stop.clone();
    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let host_thread = std::thread::spawn(move || {
        tid_tx.send(std::thread::current().id()).unwrap();
        let ptr = raw_addr as *mut DccMcpRuntimeHandle;
        while stop_pump.load(Ordering::Acquire) == 0 {
            let mut executed = 0usize;
            let mut pump_err = DccMcpBuffer::empty();
            let s = unsafe {
                dcc_mcp_runtime_pump_main_thread_v1(ptr, 8, &mut executed, &mut pump_err)
            };
            assert_eq!(s, DccMcpStatus::Ok);
            unsafe { dcc_mcp_buffer_free_v1(&mut pump_err) };
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let expected_tid = tid_rx.recv().unwrap();

    let destroyed = Arc::new(AtomicBool::new(false));
    let ctx = Box::into_raw(Box::new(CallbackContext {
        expected_thread: expected_tid,
        dcc_label: dcc_type,
        destroyed: destroyed.clone(),
    }))
    .cast::<c_void>();

    let spec = json!({
        "name": tool_name,
        "description": "C++ plugin main-thread tool",
        "input_schema": {
            "type": "object",
            "required": ["entity"],
            "properties": { "entity": { "type": "string" } }
        }
    })
    .to_string();

    let st = unsafe {
        dcc_mcp_runtime_register_tool_v1(
            rt_handle,
            spec.as_ptr(),
            spec.len(),
            DccMcpThreadAffinity::Main as i32,
            Some(host_main_thread_callback),
            Some(destroy_callback_ctx),
            ctx,
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::Ok);

    let mut endpoint_buf = DccMcpBuffer::empty();
    let st = unsafe { dcc_mcp_runtime_start_v1(rt_handle, &mut endpoint_buf, &mut err) };
    assert_eq!(st, DccMcpStatus::Ok);
    let endpoint_info: Value =
        serde_json::from_str(unsafe { endpoint_buf.as_utf8_lossy_str().unwrap() }).unwrap();
    assert_eq!(endpoint_info["dcc_type"], dcc_type);
    assert_eq!(endpoint_info["registered_in_file_registry"], true);
    unsafe { dcc_mcp_buffer_free_v1(&mut endpoint_buf) };

    // Exercise C ABI Control Plane (zero subprocesses!) against the live C ABI Runtime.
    let cp_opts = json!({
        "mode": "local",
        "registry_dir": reg_dir.path(),
    })
    .to_string();
    let mut cp_handle: *mut DccMcpControlPlaneHandle = ptr::null_mut();
    let st = unsafe {
        dcc_mcp_control_plane_create_v1(cp_opts.as_ptr(), cp_opts.len(), &mut cp_handle, &mut err)
    };
    assert_eq!(st, DccMcpStatus::Ok);

    let mut list_buf = DccMcpBuffer::empty();
    let st =
        unsafe { dcc_mcp_control_plane_list_instances_json_v1(cp_handle, &mut list_buf, &mut err) };
    assert_eq!(st, DccMcpStatus::Ok);
    let list_val: Value =
        serde_json::from_str(unsafe { list_buf.as_utf8_lossy_str().unwrap() }).unwrap();
    assert_eq!(list_val["total"], 1);
    unsafe { dcc_mcp_buffer_free_v1(&mut list_buf) };

    let search_req = json!({ "dcc_type": dcc_type, "query": tool_name }).to_string();
    let mut search_buf = DccMcpBuffer::empty();
    let st = unsafe {
        dcc_mcp_control_plane_search_json_v1(
            cp_handle,
            search_req.as_ptr(),
            search_req.len(),
            &mut search_buf,
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::Ok);
    let search_val: Value =
        serde_json::from_str(unsafe { search_buf.as_utf8_lossy_str().unwrap() }).unwrap();
    let slug = search_val["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit["backend_tool"] == tool_name)
        .unwrap_or_else(|| panic!("expected hit for {tool_name} in {search_val}"))["slug"]
        .as_str()
        .unwrap()
        .to_string();
    unsafe { dcc_mcp_buffer_free_v1(&mut search_buf) };

    let mut desc_buf = DccMcpBuffer::empty();
    let st = unsafe {
        dcc_mcp_control_plane_describe_json_v1(
            cp_handle,
            slug.as_ptr(),
            slug.len(),
            &mut desc_buf,
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::Ok);
    unsafe { dcc_mcp_buffer_free_v1(&mut desc_buf) };

    let call_req = json!({
        "tool_slug": slug,
        "arguments": { "entity": entity_name },
    })
    .to_string();
    let mut call_buf = DccMcpBuffer::empty();
    let st = unsafe {
        dcc_mcp_control_plane_call_json_v1(
            cp_handle,
            call_req.as_ptr(),
            call_req.len(),
            &mut call_buf,
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::Ok);
    let call_val: Value =
        serde_json::from_str(unsafe { call_buf.as_utf8_lossy_str().unwrap() }).unwrap();
    assert_eq!(call_val["success"], true);
    let inner_text = call_val["result"]["content"][0]["text"].as_str().unwrap();
    let inner_val: Value = serde_json::from_str(inner_text).unwrap();
    assert_eq!(inner_val["on_expected_main_thread"], true);
    assert_eq!(inner_val["entity"], entity_name);
    unsafe { dcc_mcp_buffer_free_v1(&mut call_buf) };

    stop.store(1, Ordering::Release);
    host_thread.join().unwrap();

    unsafe {
        let _ = dcc_mcp_runtime_shutdown_v1(rt_handle, &mut err);
        dcc_mcp_runtime_destroy_v1(&mut rt_handle);
        assert!(rt_handle.is_null());
        // Idempotent second destroy:
        dcc_mcp_runtime_destroy_v1(&mut rt_handle);

        dcc_mcp_control_plane_destroy_v1(&mut cp_handle);
        assert!(cp_handle.is_null());
        dcc_mcp_buffer_free_v1(&mut err);
    }
    assert!(
        destroyed.load(Ordering::SeqCst),
        "user_data destructor must run when runtime is destroyed"
    );
}

#[test]
fn register_tool_retains_ownership_on_error_and_enforces_main_affinity() {
    use crate::runtime::dcc_mcp_runtime_dispatch_json_v1;

    let opts = r#"{"dcc_type":"unreal"}"#;
    let mut rt_handle: *mut DccMcpRuntimeHandle = ptr::null_mut();
    let mut err = DccMcpBuffer::empty();
    let st =
        unsafe { dcc_mcp_runtime_create_v1(opts.as_ptr(), opts.len(), &mut rt_handle, &mut err) };
    assert_eq!(st, DccMcpStatus::Ok);

    // 1. Malformed spec JSON must NOT run `destroy_user_data` (caller retains ownership).
    let destroyed_on_err = Arc::new(AtomicBool::new(false));
    let bad_ctx = Box::into_raw(Box::new(CallbackContext {
        expected_thread: std::thread::current().id(),
        dcc_label: "unreal",
        destroyed: destroyed_on_err.clone(),
    }));
    let bad_spec = b"{not-json";
    let st = unsafe {
        dcc_mcp_runtime_register_tool_v1(
            rt_handle,
            bad_spec.as_ptr(),
            bad_spec.len(),
            DccMcpThreadAffinity::Main as i32,
            Some(host_main_thread_callback),
            Some(destroy_callback_ctx),
            bad_ctx.cast::<c_void>(),
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::JsonError);
    unsafe { dcc_mcp_buffer_free_v1(&mut err) };
    assert!(
        !destroyed_on_err.load(Ordering::SeqCst),
        "failed registration must not invoke destroy_user_data"
    );
    // Clean up caller-retained context explicitly.
    unsafe { destroy_callback_ctx(bad_ctx.cast::<c_void>()) };
    assert!(destroyed_on_err.load(Ordering::SeqCst));

    // 2. Explicit `DCC_MCP_AFFINITY_MAIN` must enforce main-thread check even if JSON says `false`.
    let destroyed_ok = Arc::new(AtomicBool::new(false));
    let ok_ctx = Box::into_raw(Box::new(CallbackContext {
        expected_thread: std::thread::current().id(),
        dcc_label: "unreal",
        destroyed: destroyed_ok.clone(),
    }));
    let spec = json!({
        "name": "unreal_actor__guarded_spawn",
        "description": "Main-thread only actor spawn",
        "enforce_thread_affinity": false,
    })
    .to_string();
    let st = unsafe {
        dcc_mcp_runtime_register_tool_v1(
            rt_handle,
            spec.as_ptr(),
            spec.len(),
            DccMcpThreadAffinity::Main as i32,
            Some(host_main_thread_callback),
            Some(destroy_callback_ctx),
            ok_ctx.cast::<c_void>(),
            &mut err,
        )
    };
    assert_eq!(st, DccMcpStatus::Ok);

    let tool_name = "unreal_actor__guarded_spawn";
    let params = r#"{"entity":"Cube"}"#;
    let mut out_res = DccMcpBuffer::empty();
    let st = unsafe {
        dcc_mcp_runtime_dispatch_json_v1(
            rt_handle,
            tool_name.as_ptr(),
            tool_name.len(),
            params.as_ptr(),
            params.len(),
            false, // NOT on main thread -> must be rejected!
            &mut out_res,
            &mut err,
        )
    };
    assert_ne!(st, DccMcpStatus::Ok);
    let err_msg = unsafe { err.as_utf8_lossy_str().unwrap_or_default().to_string() };
    assert!(
        err_msg.contains("THREAD_AFFINITY_VIOLATION"),
        "expected THREAD_AFFINITY_VIOLATION, got: {err_msg}"
    );
    unsafe {
        dcc_mcp_buffer_free_v1(&mut out_res);
        dcc_mcp_buffer_free_v1(&mut err);
        dcc_mcp_runtime_destroy_v1(&mut rt_handle);
    }
    assert!(destroyed_ok.load(Ordering::SeqCst));
}
