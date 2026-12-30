/* SPDX-License-Identifier: MIT */
/* Minimal out-of-tree C++17 consumer verifying the packaged dcc-mcp-ffi SDK. */

#include "dcc_mcp_abi.h"

#include <atomic>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <string>

namespace {

struct ScopedBuffer {
  DccMcpBuffer raw{};
  ~ScopedBuffer() { dcc_mcp_buffer_free_v1(&raw); }
  std::string str() const {
    if (!raw.data || raw.len == 0) {
      return {};
    }
    return std::string(reinterpret_cast<const char *>(raw.data), raw.len);
  }
};

struct CallbackState {
  std::atomic<int> calls{0};
  std::atomic<int> *destroyed_count = nullptr;
};

void DestroyCallbackState(void *user_data) {
  auto *state = static_cast<CallbackState *>(user_data);
  if (state) {
    if (state->destroyed_count) {
      state->destroyed_count->fetch_add(1, std::memory_order_seq_cst);
    }
    delete state;
  }
}

DccMcpStatus PingToolCallback(void *user_data,
                              const uint8_t * /*params_json*/,
                              size_t /*params_len*/,
                              DccMcpBuffer *out_result_json,
                              DccMcpBuffer * /*out_error*/) {
  auto *state = static_cast<CallbackState *>(user_data);
  if (state) {
    state->calls.fetch_add(1, std::memory_order_seq_cst);
  }
  const std::string reply = R"({"ok":true,"lang":"cpp","called":true})";
  return dcc_mcp_buffer_from_bytes_v1(
      reinterpret_cast<const uint8_t *>(reply.data()), reply.size(), out_result_json);
}

std::string EscapeJson(const std::string &input) {
  std::string out;
  out.reserve(input.size() + 8);
  for (char ch : input) {
    if (ch == '\\' || ch == '"') {
      out.push_back('\\');
    }
    out.push_back(ch);
  }
  return out;
}

}  // namespace

int main(int argc, char **argv) {
  const std::string registry_dir = (argc > 1) ? argv[1] : "";

  DccMcpAbiVersion ver{};
  if (dcc_mcp_abi_version_v1(&ver) != DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: dcc_mcp_abi_version_v1 failed\n";
    return 1;
  }
  if (ver.struct_size != static_cast<uint32_t>(sizeof(DccMcpAbiVersion)) ||
      ver.major != DCC_MCP_ABI_MAJOR || ver.minor != DCC_MCP_ABI_MINOR) {
    std::cerr << "FAIL: ABI version mismatch\n";
    return 1;
  }
  if (!dcc_mcp_abi_is_compatible_v1(DCC_MCP_ABI_MAJOR, DCC_MCP_ABI_MINOR) ||
      dcc_mcp_abi_is_compatible_v1(static_cast<uint16_t>(DCC_MCP_ABI_MAJOR + 1), 0) ||
      dcc_mcp_abi_is_compatible_v1(DCC_MCP_ABI_MAJOR, static_cast<uint16_t>(DCC_MCP_ABI_MINOR + 1)) ||
      dcc_mcp_abi_is_compatible_v1(0, 0)) {
    std::cerr << "FAIL: ABI compatibility predicate check failed\n";
    return 1;
  }

  std::string opts = registry_dir.empty()
                         ? R"({"dcc_type":"custom_cpp_host"})"
                         : (R"({"dcc_type":"custom_cpp_host","registry_dir":")" +
                            EscapeJson(registry_dir) + R"("})");

  DccMcpRuntimeHandle *rt = nullptr;
  ScopedBuffer err;
  if (dcc_mcp_runtime_create_v1(reinterpret_cast<const uint8_t *>(opts.data()),
                                opts.size(),
                                &rt,
                                &err.raw) != DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: dcc_mcp_runtime_create_v1: " << err.str() << "\n";
    return 1;
  }

  std::atomic<int> destroyed_count{0};
  auto *state = new CallbackState{};
  state->destroyed_count = &destroyed_count;

  const std::string spec =
      R"({"name":"custom_cpp__ping","description":"Minimal C++ consumer smoke tool"})";
  if (dcc_mcp_runtime_register_tool_v1(rt,
                                       reinterpret_cast<const uint8_t *>(spec.data()),
                                       spec.size(),
                                       DCC_MCP_AFFINITY_MAIN,
                                       &PingToolCallback,
                                       &DestroyCallbackState,
                                       state,
                                       &err.raw) != DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: dcc_mcp_runtime_register_tool_v1: " << err.str() << "\n";
    DestroyCallbackState(state);
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }

  const std::string tool_name = "custom_cpp__ping";
  const std::string params = "{}";
  ScopedBuffer result;
  if (dcc_mcp_runtime_dispatch_json_v1(rt,
                                       reinterpret_cast<const uint8_t *>(tool_name.data()),
                                       tool_name.size(),
                                       reinterpret_cast<const uint8_t *>(params.data()),
                                       params.size(),
                                       true,
                                       &result.raw,
                                       &err.raw) != DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: dcc_mcp_runtime_dispatch_json_v1: " << err.str() << "\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }

  const std::string result_text = result.str();
  if (result_text.find(R"("lang":"cpp")") == std::string::npos) {
    std::cerr << "FAIL: unexpected result JSON: " << result_text << "\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }

  // Confirm off-main-thread dispatch is rejected when DCC_MCP_AFFINITY_MAIN is registered.
  ScopedBuffer reject_result;
  ScopedBuffer reject_err;
  if (dcc_mcp_runtime_dispatch_json_v1(rt,
                                       reinterpret_cast<const uint8_t *>(tool_name.data()),
                                       tool_name.size(),
                                       reinterpret_cast<const uint8_t *>(params.data()),
                                       params.size(),
                                       false,
                                       &reject_result.raw,
                                       &reject_err.raw) == DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: expected THREAD_AFFINITY_VIOLATION on off-main-thread dispatch\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }
  const std::string reject_err_text = reject_err.str();
  if (reject_err_text.find("THREAD_AFFINITY_VIOLATION") == std::string::npos) {
    std::cerr << "FAIL: expected THREAD_AFFINITY_VIOLATION error, got: " << reject_err_text << "\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }

  const int actual_calls = state->calls.load(std::memory_order_seq_cst);
  if (actual_calls != 1) {
    std::cerr << "FAIL: expected callback to be invoked exactly once, got " << actual_calls << "\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }

  if (dcc_mcp_runtime_shutdown_v1(rt, &err.raw) != DCC_MCP_STATUS_OK) {
    std::cerr << "FAIL: dcc_mcp_runtime_shutdown_v1: " << err.str() << "\n";
    dcc_mcp_runtime_destroy_v1(&rt);
    return 1;
  }
  dcc_mcp_runtime_destroy_v1(&rt);
  dcc_mcp_runtime_destroy_v1(&rt);

  if (rt != nullptr || destroyed_count.load(std::memory_order_seq_cst) != 1) {
    std::cerr << "FAIL: runtime destroy or destructor check failed\n";
    return 1;
  }

  std::cout << "CPP_CONSUMER_OK abi=" << ver.major << "." << ver.minor << "." << ver.patch
            << " calls=" << actual_calls
            << " destroyed=" << destroyed_count.load(std::memory_order_seq_cst) << "\n";
  return 0;
}
