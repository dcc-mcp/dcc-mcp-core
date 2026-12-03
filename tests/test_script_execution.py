"""Tests for standard script execution capture/envelopes (#603)."""

from __future__ import annotations

from pathlib import Path
import sys

import pytest

import dcc_mcp_core
from dcc_mcp_core.dcc_api_executor import DccApiExecutor
from dcc_mcp_core.script_execution import FileBackedScriptExecutionParams
from dcc_mcp_core.script_execution import ScriptExecutionCapture
from dcc_mcp_core.script_execution import ScriptExecutionContext
from dcc_mcp_core.script_execution import ScriptExecutionParams
from dcc_mcp_core.script_execution import ScriptExecutionResult
from dcc_mcp_core.script_execution import allow_script_materialization_root
from dcc_mcp_core.script_execution import execute_with_context
from dcc_mcp_core.script_execution import get_script_namespace
from dcc_mcp_core.script_execution import normalize_file_backed_script_execution_params
from dcc_mcp_core.script_execution import normalize_script_execution_params
from dcc_mcp_core.script_execution import register_dcc_namespace
from dcc_mcp_core.script_execution import reset_default_script_execution_context_for_tests
from dcc_mcp_core.script_execution import validate_script_file_path


@pytest.mark.parametrize("module", ["typing", "typing_extensions"])
@pytest.mark.parametrize("dcc_type", ["3dsmax", "maya"])
@pytest.mark.parametrize("qualified", [False, True])
@pytest.mark.parametrize(
    ("annotation", "argument", "schema_type"),
    [
        ("Annotated[int, 'units']", 7, "integer"),
        ("Literal['fbx', 'usd']", "fbx", "string"),
        ("List[int]", [1, 2], "array"),
    ],
)
def test_materialized_annotations_execute_without_backport(
    tmp_path: Path, module: str, dcc_type: str, qualified: bool, annotation: str, argument, schema_type: str
) -> None:
    symbol = annotation.split("[", 1)[0]
    imports = f"import {module}" if qualified else f"from {module} import {symbol}"
    annotation = f"{module}.{annotation}" if qualified else annotation
    source = f"{imports}\ndef main(value: {annotation}):\n    return value\n"
    backport_before = sys.modules.get("typing_extensions")
    prepared = normalize_file_backed_script_execution_params(
        {"code": source, "params": {"value": argument}},
        dcc_type=dcc_type,
        instance_id="annotation-contract",
        session_id="offline",
        materialization_root=tmp_path,
    )
    assert prepared.parameters_schema["properties"]["value"]["type"] == schema_type
    assert Path(prepared.file_path).read_text(encoding="utf-8") == source
    executor = DccApiExecutor(dcc_type, dispatcher=None, script_materialization_root=tmp_path)

    result = executor.execute_params({"file_path": prepared.file_path, "params": {"value": argument}})

    assert result["success"], result
    assert result["output"] == argument
    assert result["context"]["materialized_script"]["reused"] is True
    assert sys.modules.get("typing_extensions") is backport_before


@pytest.mark.parametrize("module", ["typing", "typing_extensions"])
@pytest.mark.parametrize(
    ("body", "error"),
    [
        ("return Annotated(int)", "not callable"),
        ("return Annotated[int, 'units']", "indices"),
        ("return Annotated.__class__", "reflective"),
        ("return getattr(Annotated, '__class__')", "getattr"),
        ("import os\n    return value", "sandbox import"),
        ("from typing_extensions import get_type_hints\n    return value", "cannot import name"),
    ],
)
def test_materialized_annotated_script_keeps_sandbox_restrictions(
    tmp_path: Path, module: str, body: str, error: str
) -> None:
    source = f"from {module} import Annotated\ndef main(value: Annotated[int, 'units']):\n    {body}\n"
    prepared = normalize_file_backed_script_execution_params(
        {"code": source, "params": {"value": 7}},
        dcc_type="3dsmax",
        instance_id="annotation-contract",
        session_id="offline",
        materialization_root=tmp_path,
    )
    executor = DccApiExecutor("3dsmax", dispatcher=None, script_materialization_root=tmp_path)

    result = executor.execute_params({"file_path": prepared.file_path, "params": {"value": 7}})

    assert result["success"] is False
    assert error in result["error"]


def test_script_execution_helpers_are_exported() -> None:
    assert dcc_mcp_core.ScriptExecutionCapture is ScriptExecutionCapture
    assert dcc_mcp_core.FileBackedScriptExecutionParams is FileBackedScriptExecutionParams
    assert dcc_mcp_core.ScriptExecutionParams is ScriptExecutionParams
    assert dcc_mcp_core.ScriptExecutionResult is ScriptExecutionResult
    assert dcc_mcp_core.allow_script_materialization_root is allow_script_materialization_root
    assert dcc_mcp_core.normalize_file_backed_script_execution_params is normalize_file_backed_script_execution_params
    assert dcc_mcp_core.normalize_script_execution_params is normalize_script_execution_params
    assert dcc_mcp_core.validate_script_file_path is validate_script_file_path
    assert "ScriptExecutionCapture" in dcc_mcp_core.__all__
    assert "FileBackedScriptExecutionParams" in dcc_mcp_core.__all__
    assert "ScriptExecutionParams" in dcc_mcp_core.__all__
    assert "ScriptExecutionResult" in dcc_mcp_core.__all__
    assert dcc_mcp_core.ScriptExecutionContext is ScriptExecutionContext
    assert callable(dcc_mcp_core.get_default_script_execution_context)
    assert callable(dcc_mcp_core.reset_default_script_execution_context_for_tests)
    assert "allow_script_materialization_root" in dcc_mcp_core.__all__
    assert "normalize_file_backed_script_execution_params" in dcc_mcp_core.__all__
    assert "normalize_script_execution_params" in dcc_mcp_core.__all__
    assert "validate_script_file_path" in dcc_mcp_core.__all__


def test_script_execution_contexts_are_isolated() -> None:
    maya = ScriptExecutionContext()
    blender = ScriptExecutionContext()

    assert execute_with_context("value = 20; result = value + 1", context=maya) == 21
    assert execute_with_context("result = 'blender'", context=blender) == "blender"
    assert execute_with_context("result = value + 2", context=maya) == 22
    assert "value" not in get_script_namespace(context=blender)


def test_dcc_namespaces_are_injected_per_context() -> None:
    maya = ScriptExecutionContext()
    photoshop = ScriptExecutionContext()
    register_dcc_namespace({"host_name": "maya"}, context=maya)
    register_dcc_namespace({"host_name": "photoshop"}, context=photoshop)

    assert execute_with_context("result = host_name", context=maya) == "maya"
    assert execute_with_context("result = host_name", context=photoshop) == "photoshop"


def test_default_script_context_has_a_reset_seam() -> None:
    reset_default_script_execution_context_for_tests()
    execute_with_context("value = 7")
    assert get_script_namespace()["value"] == 7

    reset_default_script_execution_context_for_tests()

    assert get_script_namespace() == {}


def test_normalize_script_execution_params_accepts_code() -> None:
    assert normalize_script_execution_params({"code": "print(1)"}).code == "print(1)"


def test_normalize_script_execution_params_timeout_secs() -> None:
    p = normalize_script_execution_params({"code": "pass", "timeout_secs": 7})
    assert p.timeout_secs == 7

    default = normalize_script_execution_params({"code": "pass"}, default_timeout_secs=30)
    assert default.timeout_secs == 30


def test_normalize_script_execution_params_validates_input() -> None:
    with pytest.raises(ValueError, match="Missing required 'code'"):
        normalize_script_execution_params({})
    with pytest.raises(TypeError, match="code must be a string"):
        normalize_script_execution_params({"code": 123})
    with pytest.raises(ValueError, match="greater than zero"):
        normalize_script_execution_params({"code": "pass", "timeout_secs": 0})


def test_file_backed_normalizer_auto_materializes_inline_code(tmp_path: Path) -> None:
    params = normalize_file_backed_script_execution_params(
        {"code": "result = 21 * 2", "timeout_secs": 5},
        dcc_type="maya",
        instance_id="inst-1",
        session_id="sess-1",
        materialization_root=tmp_path,
        tool_call_id="call-1",
        correlation_id="corr-1",
    )

    assert params.is_file_backed is True
    assert params.file_path is not None
    assert Path(params.file_path).is_file()
    assert params.timeout_secs == 5
    assert params.source == "materialized"
    assert params.materialized_script is not None
    assert params.materialized_context()["sha256"] == params.materialized_script.sha256
    assert execute_with_context(params.code, filename=params.file_path) == 42


def test_file_backed_normalizer_require_rejects_inline_code(tmp_path: Path) -> None:
    with pytest.raises(ValueError, match="policy=require"):
        normalize_file_backed_script_execution_params(
            {"code": "pass"},
            dcc_type="maya",
            instance_id="inst-1",
            session_id="sess-1",
            materialization_root=tmp_path,
            policy="require",
        )


def test_file_backed_normalizer_accepts_trusted_file_path(tmp_path: Path) -> None:
    script = tmp_path / "tool.py"
    script.write_text("result = 'from-file'", encoding="utf-8")

    params = normalize_file_backed_script_execution_params(
        {"file_path": str(script)},
        dcc_type="photoshop",
        instance_id="ps-1",
        session_id="sess-1",
        materialization_root=tmp_path / "materialized",
        trusted_roots=(tmp_path,),
        policy="require",
    )

    assert params.file_path == str(script.resolve())
    assert params.code == "result = 'from-file'"
    metadata = params.materialized_context()
    assert metadata["path"] == str(script.resolve())
    assert metadata["file_ref"]["digest"] == f"sha256:{params.sha256}"
    assert execute_with_context(params.code, filename=params.file_path) == "from-file"


def test_file_backed_normalizer_preserves_structured_params_and_materialized_provenance(tmp_path: Path) -> None:
    descriptor = dcc_mcp_core.materialize_script(
        "def main(scale: float) -> float:\n    return scale * 2\n",
        dcc_type="maya",
        instance_id="maya-1",
        session_id="session-1",
        root=tmp_path,
        reuse=True,
        reuse_key="scale-tool",
    )

    params = normalize_file_backed_script_execution_params(
        {"file_path": descriptor.file_path, "params": {"scale": 2.5}},
        dcc_type="maya",
        instance_id="maya-1",
        session_id="session-1",
        materialization_root=tmp_path,
        policy="require",
    )

    assert params.params == {"scale": 2.5}
    assert params.params_provided is True
    assert params.materialized_script is not None
    assert params.materialized_context()["reused"] is True
    assert params.materialized_context()["reuse_key"] == "scale-tool"
    assert params.materialized_context()["parameters_schema"]["required"] == ["scale"]

    with pytest.raises(ValueError, match="sha256 does not match"):
        normalize_file_backed_script_execution_params(
            {
                "file_path": descriptor.file_path,
                "params": {"scale": 2.5},
                "sha256": "0" * 64,
            },
            dcc_type="maya",
            instance_id="maya-1",
            session_id="session-1",
            materialization_root=tmp_path,
            policy="require",
        )


def test_file_backed_normalizer_rejects_untrusted_file_path(tmp_path: Path) -> None:
    script = tmp_path / "outside.py"
    script.write_text("result = 'nope'", encoding="utf-8")

    with pytest.raises(ValueError, match="outside trusted roots"):
        normalize_file_backed_script_execution_params(
            {"file_path": str(script)},
            dcc_type="custom",
            instance_id="inst",
            session_id="sess",
            materialization_root=tmp_path / "materialized",
        )


def test_allow_script_materialization_root_extends_sandbox_allowlist(tmp_path: Path) -> None:
    policy = dcc_mcp_core.SandboxPolicy()
    trusted = tmp_path / "trusted"
    trusted.mkdir()
    root = tmp_path / "materialized"
    policy.allow_paths([str(trusted)])

    allowed_root = allow_script_materialization_root(policy, root=root)
    ctx = dcc_mcp_core.SandboxContext(policy)

    assert allowed_root == root.resolve()
    assert ctx.is_path_allowed(str(root / "custom" / "script.py")) is True
    assert ctx.is_path_allowed(str(tmp_path / "outside.py")) is False


def test_allow_script_materialization_root_preserves_unrestricted_sandbox(tmp_path: Path) -> None:
    policy = dcc_mcp_core.SandboxPolicy()
    root = tmp_path / "materialized"

    allowed_root = allow_script_materialization_root(policy, root=root)
    ctx = dcc_mcp_core.SandboxContext(policy)

    assert allowed_root == root.resolve()
    assert ctx.is_path_allowed(str(root / "custom" / "script.py")) is True
    assert ctx.is_path_allowed(str(tmp_path / "outside.py")) is True


def test_capture_collects_stdout_and_stderr() -> None:
    with ScriptExecutionCapture() as cap:
        print("hello stdout")
        print("hello stderr", file=sys.stderr)

    assert cap.stdout == "hello stdout\n"
    assert cap.stderr == "hello stderr\n"


def test_capture_tee_forwards_to_original_streams(capsys) -> None:
    with ScriptExecutionCapture(tee=True) as cap:
        print("visible stdout")
        print("visible stderr", file=sys.stderr)

    captured = capsys.readouterr()
    assert cap.stdout == "visible stdout\n"
    assert cap.stderr == "visible stderr\n"
    assert captured.out == "visible stdout\n"
    assert captured.err == "visible stderr\n"


def test_result_from_value_returns_standard_success_envelope() -> None:
    result = ScriptExecutionResult.from_value(
        {"created": "pCube1"},
        stdout="out",
        stderr="err",
    )

    assert result == {
        "success": True,
        "message": "Script executed successfully",
        "context": {
            "result": {"created": "pCube1"},
            "stdout": "out",
            "stderr": "err",
        },
    }


def test_result_from_value_attaches_materialized_script_context(tmp_path: Path) -> None:
    params = normalize_file_backed_script_execution_params(
        {"code": "result = 7"},
        dcc_type="blender",
        instance_id="blend-1",
        session_id="sess-1",
        materialization_root=tmp_path,
    )

    result = ScriptExecutionResult.from_value(
        7,
        materialized_script=params,
    )

    metadata = result["context"]["materialized_script"]
    assert metadata["path"] == params.file_path
    assert metadata["file_ref"]["digest"] == f"sha256:{params.sha256}"
    assert metadata["bytes"] == params.bytes
    assert metadata["reused"] is False


def test_strict_json_reports_non_serializable_values() -> None:
    result = ScriptExecutionResult.from_value({"bad": object()}, strict_json=True)

    assert result["success"] is False
    assert result["error"] == "non_serializable_result"
    assert "not JSON serializable" in result["message"]
    assert result["context"]["stdout"] == ""
    assert result["context"]["stderr"] == ""


def test_non_strict_json_uses_repr_fallback() -> None:
    class HostObject:
        def __repr__(self) -> str:
            return "<HostObject pCube1>"

    result = ScriptExecutionResult.from_value(
        {"node": HostObject(), "items": {1, 2}},
        strict_json=False,
    )

    assert result["success"] is True
    assert result["context"]["result"]["node"] == "<HostObject pCube1>"
    assert sorted(result["context"]["result"]["items"]) == [1, 2]


def test_from_exception_includes_traceback_and_captured_output() -> None:
    try:
        raise RuntimeError("boom")
    except RuntimeError as exc:
        result = ScriptExecutionResult.from_exception(exc, stdout="out", stderr="err")

    assert result["success"] is False
    assert result["error"] == "script_execution_error"
    assert result["context"]["stdout"] == "out"
    assert result["context"]["stderr"] == "err"
    assert result["_meta"]["dcc.error"]["type"] == "RuntimeError"
    assert result["_meta"]["dcc.error"]["message"] == "boom"
    assert "Traceback" in result["_meta"]["dcc.error"]["traceback"]
    assert result["context"]["exception_type"] == "RuntimeError"
    assert result["context"]["exception_message"] == "boom"
    assert "Traceback" in result["context"]["traceback"]


# ── issue #856 regression: output_capture pause/resume ────────────────────────


class _FakeOutputCapture:
    """Minimal test double for OutputCapture (the Rust PyO3 object)."""

    def __init__(self) -> None:
        self.paused = False
        self.pause_calls: list[bool] = []

    def set_paused(self, value: bool) -> None:
        self.paused = value
        self.pause_calls.append(value)


def test_capture_pauses_output_capture_on_enter_resumes_on_exit() -> None:
    """ScriptExecutionCapture must pause output_capture on enter and resume on exit."""
    oc = _FakeOutputCapture()
    with ScriptExecutionCapture(output_capture=oc):
        assert oc.paused is True, "must be paused during script body"

    assert oc.paused is False, "must be resumed after exit"
    assert oc.pause_calls == [True, False]


def test_capture_resumes_output_capture_on_exception() -> None:
    """output_capture must be resumed even when the script body raises."""
    oc = _FakeOutputCapture()
    try:
        with ScriptExecutionCapture(output_capture=oc):
            raise RuntimeError("script error")
    except RuntimeError:
        pass

    assert oc.paused is False, "must resume on exception exit"
    assert oc.pause_calls == [True, False]


def test_capture_without_output_capture_works_normally() -> None:
    """Passing no output_capture must leave existing behaviour unchanged."""
    with ScriptExecutionCapture() as cap:
        print("hello")

    assert cap.stdout == "hello\n"


def test_capture_tolerates_set_paused_raising() -> None:
    """A broken output_capture must not abort the script body."""

    class _BrokenCapture:
        def set_paused(self, _value: bool) -> None:
            raise RuntimeError("broken")

    with ScriptExecutionCapture(output_capture=_BrokenCapture()) as cap:
        print("still works")

    assert cap.stdout == "still works\n"


def test_script_execution_context_lru_eviction_and_dunder_filtering() -> None:
    from dcc_mcp_core.dcc_api_executor import DccApiExecutor
    from dcc_mcp_core.script_execution import ScriptExecutionContext

    ctx = ScriptExecutionContext(max_namespace_entries=3)
    ctx.update_script_namespace({"a": 1, "b": 2, "c": 3, "__secret__": 99})
    assert "__secret__" not in ctx.script_namespace()
    assert list(ctx.script_namespace().keys()) == ["a", "b", "c"]

    # Touch "a" via execute() -> becomes MRU; inserting "d" evicts "b".
    ctx.execute("a = 10\nd = 4\n__builtins_leak__ = 123")
    ns = ctx.script_namespace()
    assert "__builtins_leak__" not in ns
    assert list(ns.keys()) == ["c", "a", "d"]
    assert ns["a"] == 10

    # DccApiExecutor reports surviving variables post-eviction.
    bounded_ctx = ScriptExecutionContext(max_namespace_entries=2)
    executor = DccApiExecutor("maya", persistent_namespace=True, script_execution_context=bounded_ctx)
    assert executor.execute_params({"code": "x = 1\ny = 2"})["context"]["persistent_namespace"]["variables"] == [
        "x",
        "y",
    ]
    res = executor.execute_params({"code": "z = 3"})
    assert res["context"]["persistent_namespace"]["variables"] == ["y", "z"]


def test_script_execution_context_multithread_bounded_stress() -> None:
    import threading

    from dcc_mcp_core.script_execution import ScriptExecutionContext

    maya_ctx = ScriptExecutionContext(max_namespace_entries=16)
    blender_ctx = ScriptExecutionContext(max_namespace_entries=16)
    errors: list[BaseException] = []

    def _worker(ctx: ScriptExecutionContext, prefix: str, tid: int) -> None:
        try:
            for step in range(40):
                key = f"{prefix}_{tid}_{step}"
                ctx.update_script_namespace({key: step, "__skip__": step})
                ctx.execute(f"v_{tid}_{step % 5} = {step}")
                _, shared = ctx.run_with_shared_namespace(lambda ns, k=key, s=step: ns.__setitem__(k, s + 1))
                assert len(shared) <= 16
                assert "__skip__" not in ctx.script_namespace()
                assert len(ctx.script_namespace()) <= 16
        except BaseException as exc:
            errors.append(exc)

    threads = [threading.Thread(target=_worker, args=(maya_ctx, "maya", i)) for i in range(4)] + [
        threading.Thread(target=_worker, args=(blender_ctx, "blender", i)) for i in range(4)
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout=5.0)
    assert errors == []
    assert len(maya_ctx.script_namespace()) <= 16
    assert len(blender_ctx.script_namespace()) <= 16
