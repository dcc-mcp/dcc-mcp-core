/* SPDX-License-Identifier: MIT */
/* Stable C ABI v1 for dcc-mcp-core (crates/dcc-mcp-ffi). */

#ifndef DCC_MCP_ABI_H
#define DCC_MCP_ABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#  if defined(DCC_MCP_FFI_BUILD)
#    define DCC_MCP_API __declspec(dllexport)
#  else
#    define DCC_MCP_API __declspec(dllimport)
#  endif
#else
#  define DCC_MCP_API __attribute__((visibility("default")))
#endif

#define DCC_MCP_ABI_MAJOR 1
#define DCC_MCP_ABI_MINOR 0
#define DCC_MCP_ABI_PATCH 0

/**
 * Stable status codes returned across the C ABI.
 */
enum DccMcpStatus
#if defined(__cplusplus) || (defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L)
  : int32_t
#endif
{
  DCC_MCP_STATUS_OK = 0,
  DCC_MCP_STATUS_INVALID_ARGUMENT = 1,
  DCC_MCP_STATUS_NULL_POINTER = 2,
  DCC_MCP_STATUS_UTF8_ERROR = 3,
  DCC_MCP_STATUS_JSON_ERROR = 4,
  DCC_MCP_STATUS_IO_ERROR = 5,
  DCC_MCP_STATUS_RUNTIME_ERROR = 6,
  DCC_MCP_STATUS_SHUTDOWN = 7,
  DCC_MCP_STATUS_OVERLOADED = 8,
  DCC_MCP_STATUS_PANIC = 9,
};
#if !defined(__cplusplus)
#  if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L
typedef enum DccMcpStatus DccMcpStatus;
#  else
typedef int32_t DccMcpStatus;
#  endif
#endif

/**
 * Thread affinity contract for native tool callbacks.
 */
enum DccMcpThreadAffinity
#if defined(__cplusplus) || (defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L)
  : int32_t
#endif
{
  /** May execute on any background worker thread. */
  DCC_MCP_AFFINITY_ANY = 0,
  /** Must execute only inside `dcc_mcp_runtime_pump_main_thread_v1` on the DCC main/game thread. */
  DCC_MCP_AFFINITY_MAIN = 1,
};
#if !defined(__cplusplus)
#  if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L
typedef enum DccMcpThreadAffinity DccMcpThreadAffinity;
#  else
typedef int32_t DccMcpThreadAffinity;
#  endif
#endif

/**
 * Opaque handle to an in-process DCC runtime (MCP Streamable HTTP + REST + main-thread queue).
 */
typedef struct DccMcpRuntimeHandle DccMcpRuntimeHandle;

/**
 * Opaque handle to an in-process DCC control plane (FileRegistry + Gateway REST client).
 */
typedef struct DccMcpControlPlaneHandle DccMcpControlPlaneHandle;

/**
 * Version descriptor for the `dcc-mcp-ffi` C ABI.
 */
typedef struct DccMcpAbiVersion {
  uint32_t struct_size;
  uint16_t major;
  uint16_t minor;
  uint16_t patch;
  uint16_t reserved;
} DccMcpAbiVersion;

/**
 * Rust-allocated byte buffer returned across the ABI.
 *
 * Always release with `dcc_mcp_buffer_free_v1`. Freeing an empty/zeroed buffer
 * is a safe no-op. Inside C/C++ tool callbacks, populate `out_result_json` or
 * `out_error` via `dcc_mcp_buffer_from_bytes_v1` so memory is allocated and
 * freed by the same allocator across DLL/CRT boundaries.
 */
typedef struct DccMcpBuffer {
  uint8_t *data;
  size_t len;
  size_t capacity;
} DccMcpBuffer;

/**
 * Synchronous tool execution callback registered by a C/C++ DCC plugin.
 *
 * When registered with `DCC_MCP_AFFINITY_MAIN`, this callback is guaranteed to
 * run exclusively on the thread calling `dcc_mcp_runtime_pump_main_thread_v1`
 * (e.g. Unreal `GameThread`, Maya `MTimerMessage`, 3ds Max UI timer).
 */
typedef DccMcpStatus (*DccMcpToolCallbackV1)(void *user_data,
                                             const uint8_t *params_json,
                                             size_t params_len,
                                             DccMcpBuffer *out_result_json,
                                             DccMcpBuffer *out_error);

/**
 * Optional destructor invoked when a registered tool or its runtime is destroyed.
 */
typedef void (*DccMcpUserDataDestroyV1)(void *user_data);

#ifdef __cplusplus
extern "C" {
#endif

/** Populate `out_version` with the runtime ABI version. */
DCC_MCP_API DccMcpStatus dcc_mcp_abi_version_v1(DccMcpAbiVersion *out_version);

/** Return whether this library is ABI-compatible with `major.minor`. */
DCC_MCP_API bool dcc_mcp_abi_is_compatible_v1(uint16_t major, uint16_t minor);

/** Allocate a `DccMcpBuffer` owned by the Rust allocator and copy `len` bytes from `bytes`. */
DCC_MCP_API DccMcpStatus dcc_mcp_buffer_from_bytes_v1(const uint8_t *bytes,
                                                      size_t len,
                                                      DccMcpBuffer *out_buffer);

/** Release and zero a `DccMcpBuffer`. Idempotent and NULL-safe. */
DCC_MCP_API void dcc_mcp_buffer_free_v1(DccMcpBuffer *buffer);

/* ── In-Process DCC Host Runtime (Unreal, Maya C++, 3ds Max, HDK, ZBrush) ── */

/**
 * Create an in-process DCC runtime from UTF-8 JSON (`EmbeddedDccConfig`).
 * Minimum required JSON: `{"dcc_type": "unreal"}` (or `"maya"`, `"3dsmax"`, `"zbrush"`, ...).
 */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_create_v1(const uint8_t *options_json,
                                                   size_t options_len,
                                                   DccMcpRuntimeHandle **out_handle,
                                                   DccMcpBuffer *out_error);

/**
 * Register a native C/C++ tool callback with explicit thread affinity.
 * `spec_json` is a UTF-8 JSON `ToolRegistrationSpec` (`{"name": "...", "description": "..."}`).
 * Ownership of `user_data` transfers to the runtime ONLY when `DCC_MCP_STATUS_OK` is returned;
 * if registration fails, `destroy_user_data` is not invoked and the caller retains ownership.
 */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_register_tool_v1(
    DccMcpRuntimeHandle *handle,
    const uint8_t *spec_json,
    size_t spec_len,
    DccMcpThreadAffinity affinity,
    DccMcpToolCallbackV1 callback,
    DccMcpUserDataDestroyV1 destroy_user_data,
    void *user_data,
    DccMcpBuffer *out_error);

/** Discover declarative `SKILL.md` packages for this runtime's DCC type. */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_discover_skills_v1(DccMcpRuntimeHandle *handle,
                                                            size_t *out_count,
                                                            DccMcpBuffer *out_error);

/** Start the embedded MCP Streamable HTTP + REST listener and return `RuntimeEndpointInfo` JSON. */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_start_v1(DccMcpRuntimeHandle *handle,
                                                  DccMcpBuffer *out_endpoint_json,
                                                  DccMcpBuffer *out_error);

/**
 * Non-blocking pump for `DCC_MCP_AFFINITY_MAIN` tool calls.
 * Invoke from the DCC's main/UI/game thread tick callback.
 */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_pump_main_thread_v1(DccMcpRuntimeHandle *handle,
                                                             size_t max_jobs,
                                                             size_t *out_jobs_executed,
                                                             DccMcpBuffer *out_error);

/** Dispatch a registered tool directly in-process and return the JSON result envelope. */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_dispatch_json_v1(DccMcpRuntimeHandle *handle,
                                                          const uint8_t *tool_name,
                                                          size_t name_len,
                                                          const uint8_t *params_json,
                                                          size_t params_len,
                                                          bool on_main_thread,
                                                          DccMcpBuffer *out_result_json,
                                                          DccMcpBuffer *out_error);

/** Update live `scene` / `version` / `display_name` metadata from UTF-8 JSON. */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_update_scene_v1(DccMcpRuntimeHandle *handle,
                                                         const uint8_t *scene_json,
                                                         size_t scene_len,
                                                         DccMcpBuffer *out_error);

/** Gracefully stop the HTTP listener and deregister from `FileRegistry`. */
DCC_MCP_API DccMcpStatus dcc_mcp_runtime_shutdown_v1(DccMcpRuntimeHandle *handle,
                                                     DccMcpBuffer *out_error);

/**
 * Destroy a runtime handle and clear `*handle = NULL`. Idempotent.
 * Callers must stop issuing new calls on `handle` (including `pump_main_thread`
 * and `dispatch_json`) and wait for any active in-flight FFI calls on `handle`
 * to return before destroying it.
 */
DCC_MCP_API void dcc_mcp_runtime_destroy_v1(DccMcpRuntimeHandle **handle);

/* ── In-Process Control Plane (Desktop / Native Orchestrators) ── */

/**
 * Create a control-plane client from empty/UTF-8 JSON:
 * `{"mode": "local", "registry_dir": "..."}` or `{"mode": "remote", "base_url": "http://127.0.0.1:9765"}`.
 */
DCC_MCP_API DccMcpStatus dcc_mcp_control_plane_create_v1(const uint8_t *options_json,
                                                         size_t options_len,
                                                         DccMcpControlPlaneHandle **out_handle,
                                                         DccMcpBuffer *out_error);

/** Return live DCC instances as UTF-8 JSON without spawning `dcc-mcp-cli`. */
DCC_MCP_API DccMcpStatus dcc_mcp_control_plane_list_instances_json_v1(
    DccMcpControlPlaneHandle *handle,
    DccMcpBuffer *out_json,
    DccMcpBuffer *out_error);

/** Search tools/skills across local `FileRegistry` or remote gateway (`SearchRequest` JSON). */
DCC_MCP_API DccMcpStatus dcc_mcp_control_plane_search_json_v1(DccMcpControlPlaneHandle *handle,
                                                              const uint8_t *request_json,
                                                              size_t request_len,
                                                              DccMcpBuffer *out_json,
                                                              DccMcpBuffer *out_error);

/** Describe one `tool_slug` as UTF-8 JSON. */
DCC_MCP_API DccMcpStatus dcc_mcp_control_plane_describe_json_v1(DccMcpControlPlaneHandle *handle,
                                                                const uint8_t *tool_slug,
                                                                size_t slug_len,
                                                                DccMcpBuffer *out_json,
                                                                DccMcpBuffer *out_error);

/** Invoke a tool via `DccControlPlane` (`{"tool_slug": "...", "arguments": {...}}`). */
DCC_MCP_API DccMcpStatus dcc_mcp_control_plane_call_json_v1(DccMcpControlPlaneHandle *handle,
                                                            const uint8_t *request_json,
                                                            size_t request_len,
                                                            DccMcpBuffer *out_json,
                                                            DccMcpBuffer *out_error);

/**
 * Destroy a control-plane handle and clear `*handle = NULL`. Idempotent.
 * Callers must stop issuing new calls on `handle` and wait for any active
 * in-flight FFI calls on `handle` to return before destroying it.
 */
DCC_MCP_API void dcc_mcp_control_plane_destroy_v1(DccMcpControlPlaneHandle **handle);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* DCC_MCP_ABI_H */
