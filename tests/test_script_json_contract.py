"""Shared script-result JSON contract, exercised at Core's public skill boundary.

The vectors in ``tests/fixtures/script-json-contract/vectors.json`` are the
single source of truth for the JSON result contract across Core and adapters.
This module runs the host-neutral vectors through the same public serialization
path every skill script uses (``skill_success`` + ``run_main`` stdout), so a
regression in the shared boundary is caught once here instead of five times in
downstream repositories.

Host-specific concerns (which expression yields a value, scene objects, thread
affinity) stay in the adapter repositories. Invalid-source handling is covered
here through the public exception path, not by parsing host script text.
"""

from __future__ import annotations

import contextlib
import io
import json
from pathlib import Path
import sys

import pytest

from dcc_mcp_core.skill import run_main
from dcc_mcp_core.skill import skill_success

_FIXTURE = Path(__file__).resolve().parent / "fixtures" / "script-json-contract" / "vectors.json"


def _vectors():
    data = json.loads(_FIXTURE.read_text(encoding="utf-8"))
    return {vector["id"]: vector for vector in data["vectors"]}


def _emit(payload, monkeypatch):
    """Return ``(exit_code, raw_stdout, parsed_stdout)`` for one public call.

    ``run_main`` is the same entry point a skill subprocess invokes; feeding it
    an empty stdin keeps the test focused on serialization.
    """
    return _run(lambda: payload, monkeypatch)


def _run(main_fn, monkeypatch):
    """Execute *main_fn* through the public ``run_main`` entry point."""
    monkeypatch.setattr(sys, "stdin", io.StringIO(""))
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        with pytest.raises(SystemExit) as exit_info:
            run_main(main_fn)
    raw = buffer.getvalue()
    return exit_info.value.code, raw, json.loads(raw)


@pytest.mark.parametrize("vector_id", ["unicode", "object_and_array", "booleans"])
def test_json_structured_result_round_trips(vector_id, monkeypatch):
    vector = _vectors()[vector_id]
    code, _raw, payload = _emit(skill_success("ok", result=vector["expectation"]["result"]), monkeypatch)
    assert code == 0
    assert payload["success"] is True
    assert payload["context"]["result"] == vector["expectation"]["result"]


def test_unicode_is_emitted_literally(monkeypatch):
    r"""Non-ASCII text is not escaped to \\uXXXX at the shared boundary."""
    vector = _vectors()["unicode"]
    _code, raw, _payload = _emit(skill_success("ok", result=vector["expectation"]["result"]), monkeypatch)
    assert "中文标签" in raw
    assert "\\u4e2d" not in raw


def test_top_level_null_is_a_success_not_an_error(monkeypatch):
    code, _raw, payload = _emit(skill_success("ok", result=None), monkeypatch)
    assert code == 0
    assert payload["success"] is True
    assert payload["context"]["result"] is None


def test_no_result_is_distinct_from_null(monkeypatch):
    """A host's empty NONE result stays empty; it is never a JSON null."""
    vector = _vectors()["no_result_distinguished"]
    expected = vector["expectation"]
    _code, _raw, payload = _emit(
        skill_success("ok", output=expected["output"], result=expected["result"]),
        monkeypatch,
    )
    assert payload["context"]["output"] == ""
    assert payload["context"]["result"] == ""
    assert payload["context"]["result"] is not None


def test_non_serializable_result_is_a_structured_error(monkeypatch):
    vector = _vectors()["non_serializable_structured_error"]
    code, _raw, payload = _emit(skill_success("ok", result=float("nan")), monkeypatch)
    assert code == 1
    assert payload["success"] is False
    assert payload["error"] == vector["expectation"]["error"]
    assert isinstance(payload["error"], str)


def test_invalid_source_through_public_exception_path_is_valid_json(monkeypatch):
    """A malformed host script surfaces as one parseable failure envelope."""
    vector = _vectors()["malformed_source_structured_error"]
    assert vector["expectation"]["success"] is False

    def broken_script():
        raise SyntaxError("invalid syntax")

    # Execute the callback itself, not a lambda that merely returns it: a
    # returned function normalizes to `invalid_result_envelope`, which hid a
    # regression in the public exception path.
    code, _raw, payload = _run(broken_script, monkeypatch)
    assert code == 1
    assert payload["success"] is False
    assert payload["error"] == "SyntaxError"
    assert payload["context"]["error_type"] == "SyntaxError"
    assert "invalid syntax" in payload["context"]["traceback"]


def test_legacy_value_text_is_not_double_serialized(monkeypatch):
    vector = _vectors()["value_legacy_compatibility"]
    code, _raw, payload = _emit(skill_success("ok", output=vector["expectation"]["output"]), monkeypatch)
    assert code == 0
    assert payload["context"]["output"] == "{'a': True}"


def test_top_level_scalar_is_a_json_string_not_a_repr(monkeypatch):
    vector = _vectors()["top_level_scalar_not_repr"]
    code, _raw, payload = _emit(skill_success("ok", result=vector["expectation"]["result"]), monkeypatch)
    assert code == 0
    assert payload["context"]["result"] == "ok"
    assert isinstance(payload["context"]["result"], str)
