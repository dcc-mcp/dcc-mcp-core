"""Contract tests for adapter-published vendor MCP bridge metadata."""

from __future__ import annotations

from dcc_mcp_core.native_mcp_bridge import native_mcp_bridge_needs_config
from dcc_mcp_core.native_mcp_bridge import native_mcp_bridge_status


def _maya_row(**overrides):
    metadata = {
        "native_mcp_bridge": "serving",
        "native_mcp_bridge_url": "http://127.0.0.1:27210/mcp",
        "native_mcp_bridge_tool_level": "read_only",
        "native_mcp_bridge_token_mode": "per_open",
        "native_mcp_bridge_probed_at_unix": "1767225600",
        "native_mcp_assistant": "enabled",
    }
    metadata.update(overrides)
    return metadata


def test_serving_bridge_is_normalised():
    status = native_mcp_bridge_status(_maya_row())
    assert status == {
        "state": "serving",
        "url": "http://127.0.0.1:27210/mcp",
        "serving": True,
        "tool_level": "read_only",
        "token_mode": "per_open",
        "probed_at_unix": 1767225600,
        "assistant": "enabled",
    }


def test_serving_without_url_is_not_serving():
    status = native_mcp_bridge_status(_maya_row(native_mcp_bridge_url=""))
    assert status["state"] == "serving"
    assert status["url"] is None
    assert status["serving"] is False


def test_rows_without_bridge_keys_return_none():
    assert native_mcp_bridge_status(None) is None
    assert native_mcp_bridge_status({}) is None
    assert native_mcp_bridge_status({"scene": "shot.ma"}) is None


def test_unknown_values_are_preserved_not_coerced():
    status = native_mcp_bridge_status(
        _maya_row(native_mcp_bridge="future_state", native_mcp_bridge_tool_level="read_only_plus")
    )
    assert status["state"] == "future_state"
    assert status["tool_level"] == "read_only_plus"
    # A future state is never treated as serving.
    assert status["serving"] is False


def test_needs_config_only_for_unconfigured_serving_bridge():
    row = _maya_row()
    assert native_mcp_bridge_needs_config(row) is True
    assert (
        native_mcp_bridge_needs_config(
            row, ["http://127.0.0.1:27210/mcp/"]
        )
        is False
    )
    assert (
        native_mcp_bridge_needs_config(
            _maya_row(native_mcp_bridge="stopped", native_mcp_bridge_url=None)
        )
        is False
    )

