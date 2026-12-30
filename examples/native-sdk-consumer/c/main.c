/* SPDX-License-Identifier: MIT */
/* Minimal out-of-tree C consumer verifying the packaged dcc-mcp-ffi SDK. */

#include "dcc_mcp_abi.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct ConsumerContext {
  int calls;
  int destroyed;
} ConsumerContext;

static int g_destroyed_count = 0;

static void destroy_context(void *user_data) {
  ConsumerContext *ctx = (ConsumerContext *)user_data;
  if (ctx != NULL) {
    ctx->destroyed = 1;
    g_destroyed_count += 1;
    free(ctx);
  }
}

static DccMcpStatus echo_tool_callback(void *user_data,
                                       const uint8_t *params_json,
                                       size_t params_len,
                                       DccMcpBuffer *out_result_json,
                                       DccMcpBuffer *out_error) {
  ConsumerContext *ctx = (ConsumerContext *)user_data;
  (void)params_json;
  (void)params_len;
  (void)out_error;
  if (ctx != NULL) {
    ctx->calls += 1;
  }
  const char *reply = "{\"ok\":true,\"lang\":\"c\",\"called\":true}";
  return dcc_mcp_buffer_from_bytes_v1((const uint8_t *)reply, strlen(reply), out_result_json);
}

static int fail(const char *msg, DccMcpBuffer *err_buf) {
  if (err_buf != NULL && err_buf->data != NULL && err_buf->len > 0) {
    fprintf(stderr, "FAIL: %s: %.*s\n", msg, (int)err_buf->len, (const char *)err_buf->data);
  } else {
    fprintf(stderr, "FAIL: %s\n", msg);
  }
  return 1;
}

static int escape_json_string(const char *src, char *dst, size_t dst_cap) {
  size_t out = 0;
  for (size_t i = 0; src[i] != '\0'; ++i) {
    char ch = src[i];
    if (ch == '\\' || ch == '"') {
      if (out + 2 >= dst_cap) {
        return -1;
      }
      dst[out++] = '\\';
      dst[out++] = ch;
    } else {
      if (out + 1 >= dst_cap) {
        return -1;
      }
      dst[out++] = ch;
    }
  }
  dst[out] = '\0';
  return (int)out;
}

static int buffer_contains(const DccMcpBuffer *buf, const char *needle) {
  size_t nlen = strlen(needle);
  if (buf == NULL || buf->data == NULL || buf->len < nlen) {
    return 0;
  }
  for (size_t i = 0; i + nlen <= buf->len; ++i) {
    if (memcmp(buf->data + i, needle, nlen) == 0) {
      return 1;
    }
  }
  return 0;
}

int main(int argc, char **argv) {
  const char *registry_dir = (argc > 1) ? argv[1] : "";
  DccMcpAbiVersion ver;
  memset(&ver, 0, sizeof(ver));

  if (dcc_mcp_abi_version_v1(&ver) != DCC_MCP_STATUS_OK) {
    return fail("dcc_mcp_abi_version_v1 failed", NULL);
  }
  if (ver.struct_size != (uint32_t)sizeof(DccMcpAbiVersion) ||
      ver.major != DCC_MCP_ABI_MAJOR ||
      ver.minor != DCC_MCP_ABI_MINOR) {
    return fail("ABI version mismatch against header constants", NULL);
  }
  if (!dcc_mcp_abi_is_compatible_v1(DCC_MCP_ABI_MAJOR, DCC_MCP_ABI_MINOR)) {
    return fail("ABI rejected its own major.minor", NULL);
  }
  if (dcc_mcp_abi_is_compatible_v1((uint16_t)(DCC_MCP_ABI_MAJOR + 1), 0) ||
      dcc_mcp_abi_is_compatible_v1(DCC_MCP_ABI_MAJOR, (uint16_t)(DCC_MCP_ABI_MINOR + 1)) ||
      dcc_mcp_abi_is_compatible_v1(0, 0)) {
    return fail("ABI failed to reject incompatible version", NULL);
  }

  /* Verify buffer allocation and idempotent free across DLL/CRT boundary. */
  const char *sample = "dcc-mcp-ffi-c-smoke";
  DccMcpBuffer buf;
  memset(&buf, 0, sizeof(buf));
  if (dcc_mcp_buffer_from_bytes_v1((const uint8_t *)sample, strlen(sample), &buf) != DCC_MCP_STATUS_OK) {
    return fail("dcc_mcp_buffer_from_bytes_v1 failed", NULL);
  }
  if (buf.len != strlen(sample) || memcmp(buf.data, sample, buf.len) != 0) {
    dcc_mcp_buffer_free_v1(&buf);
    return fail("buffer content mismatch", NULL);
  }
  dcc_mcp_buffer_free_v1(&buf);
  dcc_mcp_buffer_free_v1(&buf);

  /* Create an embedded runtime, register one callback, run one normal call, and destroy. */
  char escaped_dir[768];
  char opts[1024];
  int opts_len;
  if (registry_dir[0] != '\0') {
    if (escape_json_string(registry_dir, escaped_dir, sizeof(escaped_dir)) < 0) {
      return fail("registry_dir buffer overflow", NULL);
    }
    opts_len = snprintf(opts, sizeof(opts),
                        "{\"dcc_type\":\"custom_c_host\",\"registry_dir\":\"%s\"}",
                        escaped_dir);
  } else {
    opts_len = snprintf(opts, sizeof(opts), "{\"dcc_type\":\"custom_c_host\"}");
  }
  if (opts_len <= 0 || (size_t)opts_len >= sizeof(opts)) {
    return fail("options JSON buffer overflow", NULL);
  }

  DccMcpRuntimeHandle *rt = NULL;
  DccMcpBuffer err;
  memset(&err, 0, sizeof(err));
  if (dcc_mcp_runtime_create_v1((const uint8_t *)opts, (size_t)opts_len, &rt, &err) != DCC_MCP_STATUS_OK) {
    int rc = fail("dcc_mcp_runtime_create_v1 failed", &err);
    dcc_mcp_buffer_free_v1(&err);
    return rc;
  }

  ConsumerContext *ctx = (ConsumerContext *)calloc(1, sizeof(ConsumerContext));
  if (ctx == NULL) {
    dcc_mcp_runtime_destroy_v1(&rt);
    return fail("calloc failed", NULL);
  }

  const char *spec =
      "{\"name\":\"custom_c__ping\",\"description\":\"Minimal C consumer smoke tool\"}";
  if (dcc_mcp_runtime_register_tool_v1(rt,
                                       (const uint8_t *)spec,
                                       strlen(spec),
                                       DCC_MCP_AFFINITY_MAIN,
                                       echo_tool_callback,
                                       destroy_context,
                                       ctx,
                                       &err) != DCC_MCP_STATUS_OK) {
    int rc = fail("dcc_mcp_runtime_register_tool_v1 failed", &err);
    destroy_context(ctx);
    dcc_mcp_buffer_free_v1(&err);
    dcc_mcp_runtime_destroy_v1(&rt);
    return rc;
  }

  const char *tool_name = "custom_c__ping";
  const char *params = "{}";
  DccMcpBuffer result;
  memset(&result, 0, sizeof(result));
  if (dcc_mcp_runtime_dispatch_json_v1(rt,
                                       (const uint8_t *)tool_name,
                                       strlen(tool_name),
                                       (const uint8_t *)params,
                                       strlen(params),
                                       true,
                                       &result,
                                       &err) != DCC_MCP_STATUS_OK) {
    int rc = fail("dcc_mcp_runtime_dispatch_json_v1 failed", &err);
    dcc_mcp_buffer_free_v1(&err);
    dcc_mcp_runtime_destroy_v1(&rt);
    return rc;
  }

  if (!buffer_contains(&result, "\"lang\":\"c\"")) {
    dcc_mcp_buffer_free_v1(&result);
    dcc_mcp_runtime_destroy_v1(&rt);
    return fail("unexpected tool result JSON", NULL);
  }
  dcc_mcp_buffer_free_v1(&result);

  int actual_calls = ctx->calls;
  if (actual_calls != 1) {
    dcc_mcp_runtime_destroy_v1(&rt);
    return fail("expected callback to be invoked exactly once", NULL);
  }

  if (dcc_mcp_runtime_shutdown_v1(rt, &err) != DCC_MCP_STATUS_OK) {
    int rc = fail("dcc_mcp_runtime_shutdown_v1 failed", &err);
    dcc_mcp_buffer_free_v1(&err);
    dcc_mcp_runtime_destroy_v1(&rt);
    return rc;
  }
  dcc_mcp_runtime_destroy_v1(&rt);
  dcc_mcp_runtime_destroy_v1(&rt);
  dcc_mcp_buffer_free_v1(&err);

  if (rt != NULL || g_destroyed_count != 1) {
    return fail("runtime destroy or user_data destructor check failed", NULL);
  }

  printf("C_CONSUMER_OK abi=%u.%u.%u calls=%d destroyed=%d\n",
         ver.major,
         ver.minor,
         ver.patch,
         actual_calls,
         g_destroyed_count);
  return 0;
}
