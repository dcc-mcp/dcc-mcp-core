"""Cross-producer contract tests for issue #2183."""

from __future__ import annotations

import json
from typing import Any

import pytest

from dcc_mcp_core import SerializeFormat
from dcc_mcp_core import deserialize_result
from dcc_mcp_core import error_result
from dcc_mcp_core import from_exception
from dcc_mcp_core import serialize_result
from dcc_mcp_core import success_result
from dcc_mcp_core import validate_action_result
from dcc_mcp_core._server.inprocess_executor import exception_to_error_envelope
from dcc_mcp_core._server.inprocess_executor import sandbox_denied_envelope
from dcc_mcp_core.result_envelope import ToolResultEnvelope
from dcc_mcp_core.script_execution import ScriptExecutionResult
from dcc_mcp_core.skill import skill_entry
from dcc_mcp_core.skill import skill_error
from dcc_mcp_core.skill import skill_error_with_trace
from dcc_mcp_core.skill import skill_exception
from dcc_mcp_core.skill import skill_success
from dcc_mcp_core.skill import skill_warning
from dcc_mcp_core.skills_helper import skill_error_from_exception

_CANONICAL_KEYS = {"success", "message", "error", "prompt", "context", "postcondition", "_meta"}


def _assert_canonical(payload: dict[str, Any]) -> None:
    assert set(payload) <= _CANONICAL_KEYS
    assert isinstance(payload["success"], bool)
    if "message" in payload:
        assert isinstance(payload["message"], str)
    if payload.get("error") is not None:
        assert isinstance(payload["error"], str)
    if payload.get("prompt") is not None:
        assert isinstance(payload["prompt"], str)
    if "context" in payload:
        assert isinstance(payload["context"], dict)
    if "postcondition" in payload:
        assert isinstance(payload["postcondition"], dict)
    if "_meta" in payload:
        assert isinstance(payload["_meta"], dict)
    normalized = ToolResultEnvelope.from_dict(payload).to_dict(prune_empty=False)
    for key, value in payload.items():
        assert normalized[key] == value
    assert ToolResultEnvelope.from_dict(normalized).to_dict(prune_empty=False) == normalized


def _captured_exception() -> RuntimeError:
    try:
        raise RuntimeError("host stopped")
    except RuntimeError as exc:
        return exc


def test_all_python_result_producers_share_one_envelope_schema() -> None:
    exc = _captured_exception()

    @skill_entry
    def missing_host(**_: Any) -> dict[str, Any]:
        raise ImportError("No module named 'zbrush'", name="zbrush")

    @skill_entry
    def interrupted(**_: Any) -> dict[str, Any]:
        raise KeyboardInterrupt("artist cancelled")

    payloads = [
        ToolResultEnvelope.ok("done", object_name="cube").to_dict(),
        ToolResultEnvelope.fail("failed", error="invalid_input").to_dict(),
        skill_success("done", object_name="cube"),
        skill_error("failed", "invalid_input"),
        skill_error_with_trace("failed", "execution_error", tb="Traceback: host stopped"),
        skill_warning("done with warning", warning="slow"),
        skill_exception(exc),
        skill_error_from_exception(exc, operation="inspect_scene"),
        from_exception("RuntimeError: host stopped").to_dict(),
        ScriptExecutionResult.from_exception(exc),
        exception_to_error_envelope(exc),
        sandbox_denied_envelope(PermissionError("blocked"), action_name="execute_python"),
        missing_host(),
        interrupted(),
    ]

    for payload in payloads:
        _assert_canonical(payload)


def test_unverified_skill_success_survives_canonical_and_native_round_trip() -> None:
    payload = skill_success("Texture assignment dispatched", verified=False)

    assert payload["postcondition"] == {"verified": False}
    assert "verified" not in payload["context"]
    assert ToolResultEnvelope.from_dict(payload).to_dict()["postcondition"] == {"verified": False}

    runtime_result = validate_action_result(payload)
    assert runtime_result.to_dict()["postcondition"] == {"verified": False}
    assert json.loads(serialize_result(runtime_result, SerializeFormat.Json))["postcondition"] == {"verified": False}


def test_native_result_rejects_non_boolean_verification_evidence() -> None:
    with pytest.raises(TypeError, match=r"verified.*bool"):
        validate_action_result(
            {
                "success": True,
                "message": "done",
                "postcondition": {"verified": "unknown"},
            }
        )


def test_native_factories_preserve_the_original_edit_error_and_validate_rollback() -> None:
    result = error_result("Pose edit failed", "edit_failed", rollback_outcome="residual", rolled_back=False)
    wire = validate_action_result(result.to_dict()).to_dict()
    assert wire["error"] == "edit_failed"
    assert wire["context"] == {"rollback_outcome": "residual", "rolled_back": False}
    with pytest.raises(ValueError, match="requires a failed operation"):
        success_result("Updated", rollback_outcome="restored")
    with pytest.raises(ValueError, match="mutation_applied"):
        error_result("Pose edit failed", "edit_failed", rollback_outcome="indeterminate", mutation_applied=False)


@pytest.mark.parametrize(
    ("payload", "format"),
    [
        (
            json.dumps(
                {
                    "success": True,
                    "message": "done",
                    "postcondition": {"verified": "yes"},
                }
            ),
            SerializeFormat.Json,
        ),
        (
            bytes.fromhex(
                "83a773756363657373c3a76d657373616765a4646f6e65ad706f7374636f6e646974696f6e81a87665726966696564a3796573"
            ),
            SerializeFormat.MsgPack,
        ),
    ],
)
def test_native_deserialize_rejects_non_boolean_verification_evidence(
    payload: str | bytes,
    format: SerializeFormat,
) -> None:
    with pytest.raises(ValueError, match=r"postcondition\.verified.*boolean"):
        deserialize_result(payload, format)


def test_inprocess_exception_uses_string_code_and_structured_meta() -> None:
    payload = exception_to_error_envelope(_captured_exception())

    assert payload["error"] == "RuntimeError"
    assert payload["_meta"]["dcc.error"]["type"] == "RuntimeError"
    assert payload["_meta"]["dcc.error"]["message"] == "host stopped"
    assert "Traceback" in payload["_meta"]["dcc.error"]["traceback"]


def test_exception_producers_keep_diagnostics_in_namespaced_meta() -> None:
    exc = _captured_exception()
    payloads = [
        skill_exception(exc),
        skill_error_from_exception(exc),
        from_exception("RuntimeError: host stopped").to_dict(),
        ScriptExecutionResult.from_exception(exc),
    ]

    for payload in payloads:
        assert isinstance(payload["error"], str)
        assert payload["_meta"]["dcc.error"]["type"] == "RuntimeError"
        assert payload["_meta"]["dcc.error"]["message"] == "host stopped"
        assert payload["_meta"]["dcc.error"]["traceback"]


@pytest.mark.parametrize(
    ("unit", "count", "expected_prefix_count"),
    [("错", 342, 333), ("🙂", 260, 250)],
)
def test_runtime_from_exception_truncates_utf8_on_character_boundary(
    unit: str,
    count: int,
    expected_prefix_count: int,
) -> None:
    payload = from_exception(unit * count).to_dict()
    traceback = payload["_meta"]["dcc.error"]["traceback"]

    assert traceback.startswith((unit * expected_prefix_count) + "...")
    assert "truncated, see trace_id" in traceback


@pytest.mark.parametrize(
    "message",
    [
        r"C:\scene.ma: access denied",
        "C:scene.ma: access denied",
        "https://example.invalid/file: failed",
        "dcc-mcp://host/tool: failed",
        "Could not open: file",
    ],
)
def test_runtime_from_exception_rejects_unstable_error_code_prefixes(message: str) -> None:
    payload = from_exception(message).to_dict()

    assert payload["error"] == "Exception"
    assert payload["_meta"]["dcc.error"]["message"] == message


def test_trace_helpers_merge_caller_meta_without_allowing_contract_override() -> None:
    caller_meta = {
        "vendor.trace": {"id": "trace-42"},
        "dcc.error": {"type": "Spoofed"},
        "dcc.raw_trace": {"underlying_call": "spoofed()"},
    }
    traced = skill_error_with_trace(
        "failed",
        "execution_error",
        underlying_call="maya.cmds.polyCube()",
        _meta=caller_meta,
    )
    caught = skill_exception(_captured_exception(), _meta=caller_meta)

    assert traced["_meta"]["vendor.trace"] == {"id": "trace-42"}
    assert traced["_meta"]["dcc.raw_trace"]["underlying_call"] == "maya.cmds.polyCube()"
    assert caught["_meta"]["vendor.trace"] == {"id": "trace-42"}
    assert caught["_meta"]["dcc.error"]["type"] == "RuntimeError"


def test_runtime_tool_result_preserves_meta_during_json_round_trip() -> None:
    payload = exception_to_error_envelope(_captured_exception())

    runtime_result = validate_action_result(payload)
    runtime_payload = runtime_result.to_dict()
    serialized_payload = json.loads(serialize_result(runtime_result, SerializeFormat.Json))

    assert runtime_payload["_meta"] == payload["_meta"]
    assert serialized_payload["_meta"] == payload["_meta"]
    assert "_meta" not in runtime_payload["context"]


@pytest.mark.parametrize(
    ("dcc_type", "asset_name"),
    [("maya", "hero_mesh"), ("photoshop", "beauty_comp")],
)
def test_envelope_context_is_host_agnostic(dcc_type: str, asset_name: str) -> None:
    payload = ToolResultEnvelope.ok(
        "Asset inspected",
        dcc_type=dcc_type,
        asset_name=asset_name,
    ).to_dict()

    _assert_canonical(payload)
    assert payload["context"] == {"dcc_type": dcc_type, "asset_name": asset_name}


# ---------------------------------------------------------------------------
# Consolidated serialize_result / skill helpers / ToolDeclaration contracts
# ---------------------------------------------------------------------------

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

from dcc_mcp_core import ToolDeclaration
from dcc_mcp_core import ToolResult


@pytest.mark.parametrize("fmt", [SerializeFormat.Json, SerializeFormat.MsgPack])
@pytest.mark.parametrize("is_error", [False, True])
def test_serialize_result_formats_roundtrip(fmt, is_error):
    arm = error_result("fail", "oops", prompt="fix it") if is_error else success_result("done", count=3, name="sphere")
    raw = serialize_result(arm, fmt)
    assert isinstance(raw, (str if fmt == SerializeFormat.Json else bytes))
    restored = deserialize_result(raw, fmt)
    assert isinstance(restored, ToolResult)
    assert restored.success is (not is_error)
    assert restored.message == arm.message
    assert restored.context == arm.context
    assert serialize_result(arm) == serialize_result(arm, SerializeFormat.Json)
    if not is_error and fmt == SerializeFormat.Json:
        assert json.loads(raw)["success"] is True
        assert json.loads(raw)["context"]["count"] == 3


def test_serialize_result_invalid_input_fails_closed():
    with pytest.raises((TypeError, ValueError, RuntimeError)):
        deserialize_result(12345)
    with pytest.raises((TypeError, ValueError, RuntimeError)):
        deserialize_result("{not-valid-json")
    with pytest.raises((TypeError, ValueError, RuntimeError)):
        deserialize_result(b"\xc1\x00", SerializeFormat.MsgPack)


def test_skill_helper_producers_and_decorator():
    ok = skill_success("created sphere", radius=2.5, prompt="next step")
    _assert_canonical(ok)
    assert ok["success"] is True
    assert ok["message"] == "created sphere"
    assert ok["context"] == {"radius": 2.5}
    assert ok["prompt"] == "next step"
    assert ok["error"] is None
    assert skill_success("ok")["context"] == {}

    err = skill_error("operation failed", "traceback", prompt="check path", possible_solutions=["fix A"])
    _assert_canonical(err)
    assert err["success"] is False
    assert err["error"] == "traceback"
    assert err["prompt"] == "check path"
    assert err["context"]["possible_solutions"] == ["fix A"]
    assert "possible_solutions" not in skill_error("fail", "err")["context"]

    warn = skill_warning("finished with warnings", warning="slow", elapsed_ms=2000, prompt="optimize")
    _assert_canonical(warn)
    assert warn["success"] is True
    assert warn["context"]["warning"] == "slow"
    assert warn["context"]["elapsed_ms"] == 2000
    assert warn["prompt"] == "optimize"

    try:
        raise ValueError("bad input")
    except ValueError as exc:
        caught = skill_exception(exc, message="caught an error", include_traceback=True, user="artist")
    _assert_canonical(caught)
    assert caught["success"] is False
    assert caught["error"] == "ValueError"
    assert caught["message"] == "caught an error"
    assert caught["context"]["user"] == "artist"
    assert "traceback" in caught["_meta"]["dcc.error"]

    @skill_entry
    def import_failure(**kwargs):
        raise ImportError("maya not available")

    @skill_entry
    def cancelled(**kwargs):
        raise KeyboardInterrupt("artist cancelled")

    @skill_entry
    def runtime_failure(**kwargs):
        raise RuntimeError("something went wrong")

    assert import_failure()["error"] == "import_error"
    assert import_failure()["_meta"]["dcc.error"]["type"] == "ImportError"
    assert cancelled()["error"] == "interrupted"
    assert cancelled()["_meta"]["dcc.error"] == {"type": "KeyboardInterrupt", "message": "artist cancelled"}
    assert runtime_failure()["success"] is False

    @skill_entry
    def ok_func(x=1, **kwargs):
        return skill_success("ok", x=x)

    assert ok_func(x=42)["context"]["x"] == 42


def test_tool_declaration_fields_and_mutation():
    td = ToolDeclaration(
        name="x",
        description="Create sphere",
        input_schema='{"type": "object", "required": ["radius"]}',
        source_file="scripts/x.py",
        read_only=True,
        destructive=False,
        idempotent=True,
    )
    assert td.name == "x"
    assert td.description == "Create sphere"
    assert json.loads(td.input_schema)["required"] == ["radius"]
    assert td.output_schema is None or td.output_schema == ""
    assert td.source_file == "scripts/x.py"
    assert (td.read_only, td.destructive, td.idempotent) == (True, False, True)
    td.name = "new_name"
    td.description = "updated"
    assert (td.name, td.description) == ("new_name", "updated")
    with pytest.raises((TypeError, ValueError)):
        ToolDeclaration(name=123, description="y", input_schema="{}", source_file="s.py")


if _HAS_HYPOTHESIS:

    @given(message=st.text(max_size=32), value=st.integers(-1000, 1000))
    def test_serialize_result_context_roundtrip_property(message: str, value: int) -> None:
        arm = success_result(message, value=value)
        for fmt in (SerializeFormat.Json, SerializeFormat.MsgPack):
            restored = deserialize_result(serialize_result(arm, fmt), fmt)
            assert restored.message == message
            assert restored.context["value"] == value
            assert restored.success is True

else:

    def test_serialize_result_context_roundtrip_property() -> None:
        pytest.skip("hypothesis not installed")
