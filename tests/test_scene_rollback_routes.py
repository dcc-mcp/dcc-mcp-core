"""Host-neutral rollback receipts through the adapter MCP server."""

from __future__ import annotations

import json

import pytest

from conftest import McpClient

pytest.importorskip("dcc_mcp_core._core")

from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry
from dcc_mcp_core.runtime import SceneRollbackOutcome
from dcc_mcp_core.skill import skill_error


@pytest.mark.parametrize(
    ("host", "tool", "baseline", "observed", "expected"),
    [
        ("maya", "set_joint_rotation", {"rx": 5, "rz": 10}, {"rx": 5, "rz": 10}, "restored"),
        ("photoshop", "edit_layer", {"opacity": 50, "visible": True}, {"opacity": 75}, "residual"),
        ("houdini", "set_parm_tuple", {"tx": 0, "ty": 0}, {"tx": 0}, "indeterminate"),
    ],
)
def test_adapter_mcp_preserves_failed_edit_and_readback(host, tool, baseline, observed, expected):
    def handler(_params):
        checks = [observed[key] == value if key in observed else None for key, value in baseline.items()]
        return skill_error("Edit failed", "edit_failed", rollback_outcome=SceneRollbackOutcome.from_readback(checks))

    registry = ToolRegistry()
    registry.register(tool, description="Apply a scoped edit", category="scene", dcc=host, version="1.0.0")
    server = McpHttpServer(registry, McpHttpConfig(port=0, server_name=host))
    server.register_handler(tool, handler)
    handle = server.start()
    try:
        status, reply = McpClient(handle.mcp_url()).post(
            {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {}}}
        )
        assert status == 200 and "error" not in reply, reply
        result = reply["result"]
        assert result.get("isError") is True, result
        payload = result.get("structuredContent") or json.loads(result["content"][0]["text"])
        assert payload["success"] is False and payload["error"] == "edit_failed"
        assert payload["context"]["rollback_outcome"] == expected
    finally:
        handle.shutdown()
