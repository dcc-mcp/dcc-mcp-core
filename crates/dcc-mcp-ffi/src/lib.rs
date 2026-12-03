//! Stable C ABI v1 for `dcc-mcp-core`.
//!
//! Exposes `dcc_mcp_ffi` (`cdylib` + `rlib`) paired with `include/dcc_mcp_abi.h`
//! so C, C++, and C# hosts (Unreal Engine plugins, Maya OpenMaya C++ plugins,
//! 3ds Max C++ SDK plugins, Houdini HDK, ZBrush DLLs, and native orchestrators)
//! can run MCP Streamable HTTP + REST servers, main-thread tool callbacks, and
//! control-plane queries **in-process** without spawning sidecar/CLI processes.

pub mod control_plane;
pub mod runtime;
pub mod types;

pub use control_plane::{
    DccMcpControlPlaneHandle, dcc_mcp_control_plane_call_json_v1, dcc_mcp_control_plane_create_v1,
    dcc_mcp_control_plane_describe_json_v1, dcc_mcp_control_plane_destroy_v1,
    dcc_mcp_control_plane_list_instances_json_v1, dcc_mcp_control_plane_search_json_v1,
};
pub use runtime::{
    DccMcpRuntimeHandle, DccMcpToolCallbackV1, DccMcpUserDataDestroyV1, dcc_mcp_runtime_create_v1,
    dcc_mcp_runtime_destroy_v1, dcc_mcp_runtime_discover_skills_v1,
    dcc_mcp_runtime_dispatch_json_v1, dcc_mcp_runtime_pump_main_thread_v1,
    dcc_mcp_runtime_register_tool_v1, dcc_mcp_runtime_shutdown_v1, dcc_mcp_runtime_start_v1,
    dcc_mcp_runtime_update_scene_v1,
};
pub use types::{
    DCC_MCP_ABI_MAJOR, DCC_MCP_ABI_MINOR, DCC_MCP_ABI_PATCH, DccMcpAbiVersion, DccMcpBuffer,
    DccMcpStatus, DccMcpThreadAffinity, dcc_mcp_abi_is_compatible_v1, dcc_mcp_abi_version_v1,
    dcc_mcp_buffer_free_v1, dcc_mcp_buffer_from_bytes_v1,
};

#[cfg(test)]
mod tests;
