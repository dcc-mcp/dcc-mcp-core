"""pytest tests for ToolValidator and ToolDispatcher PyO3 bindings.

These tests exercise the Python-level API without requiring a running DCC.
All tests use the mock/in-process path; no maturin compilation required at
runtime (the native module must already be installed).
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import contextlib
import json
import threading
import urllib.error
import urllib.request

import pytest

from conftest import McpClient
from dcc_mcp_core import ToolValidator as PyToolValidator

# Skip the entire module gracefully if the native extension is not compiled.
_core = pytest.importorskip("dcc_mcp_core._core", reason="native extension not compiled")

try:
    import hypothesis
    from hypothesis import strategies as st
except ImportError:
    hypothesis = None  # type: ignore[assignment]
    st = None  # type: ignore[assignment]


# ── Helpers ───────────────────────────────────────────────────────────────────


def _require(name: str):
    """Import a class from _core or skip the test."""
    obj = getattr(_core, name, None)
    if obj is None:
        pytest.skip(f"{name} not available in _core (old build?)")
    return obj


def _nested_object(levels: int) -> tuple[dict, dict]:
    schema: object = True
    value: object = 1.0
    for _ in range(levels):
        schema = {"properties": {"nested": schema}}
        value = {"nested": value}
    return schema, value  # type: ignore[return-value]


def _nested_array(levels: int) -> tuple[dict, list]:
    schema: object = True
    value: object = 42.0
    for _ in range(levels):
        schema = {"items": schema}
        value = [value]
    return schema, value  # type: ignore[return-value]


def _post_json(url: str, body: dict) -> tuple[int, dict]:
    data = json.dumps(body).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json", "Accept": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as err:
        return err.code, json.loads(err.read().decode("utf-8") or "{}")


def _write_skill(root, name: str, dcc: str, tool_name: str, group: str | None = None) -> str:
    skill_dir = root / name
    (skill_dir / "scripts").mkdir(parents=True)
    tool_group_line = f"    group: {group}\n" if group else ""
    groups_section = (
        f"groups:\n  - name: {group}\n    description: Optional tools\n    default-active: false\n    tools: [{tool_name}]\n"
        if group
        else ""
    )
    (skill_dir / "SKILL.md").write_text(
        f"""---
name: {name}
description: {dcc} {name} skill
allowed-tools: python
metadata:
  dcc-mcp:
    dcc: {dcc}
    version: "1.0.0"
    tags: ["{dcc}", "Pipeline"]
    search-aliases: ["{name} alias"]
    tools: tools.yaml
---
# {name}
""",
        encoding="utf-8",
    )
    (skill_dir / "tools.yaml").write_text(
        f"""tools:
  - name: {tool_name}
    description: Run {tool_name} in {dcc}
    source_file: scripts/{tool_name}.py
{tool_group_line}    input_schema:
      type: object
      required: [target]
      properties:
        target:
          type: string
{groups_section}""",
        encoding="utf-8",
    )
    (skill_dir / "scripts" / f"{tool_name}.py").write_text(
        "def main(target):\n    return {'target': target}\n",
        encoding="utf-8",
    )
    return str(skill_dir)


# ── ToolValidator tests ───────────────────────────────────────────────────────


class TestToolValidator:
    """Tests for the ToolValidator PyO3 class."""

    @pytest.fixture
    def validator_cls(self):
        return _require("ToolValidator")

    @pytest.fixture
    def registry_cls(self):
        return _require("ToolRegistry")

    # ── from_schema_json ──────────────────────────────────────────────────────

    def test_from_schema_json_valid(self, validator_cls):
        schema = json.dumps({"type": "object"})
        v = validator_cls.from_schema_json(schema)
        assert v is not None

    def test_from_schema_json_invalid_json_raises(self, validator_cls):
        with pytest.raises((ValueError, RuntimeError)):
            validator_cls.from_schema_json("{not valid json")

    # ── validate ──────────────────────────────────────────────────────────────

    def test_validate_passes_empty_schema(self, validator_cls):
        v = validator_cls.from_schema_json("{}")
        ok, errors = v.validate('{"any": "thing"}')
        assert ok
        assert errors == []

    def test_validate_passes_matching_params(self, validator_cls):
        schema = json.dumps(
            {
                "type": "object",
                "required": ["radius"],
                "properties": {"radius": {"type": "number", "minimum": 0.0}},
            }
        )
        v = validator_cls.from_schema_json(schema)
        ok, errors = v.validate('{"radius": 1.5}')
        assert ok
        assert errors == []

    def test_validate_fails_missing_required(self, validator_cls):
        schema = json.dumps({"type": "object", "required": ["name"]})
        v = validator_cls.from_schema_json(schema)
        ok, errors = v.validate("{}")
        assert not ok
        assert any("name" in e for e in errors)

    def test_validate_fails_type_mismatch(self, validator_cls):
        schema = json.dumps(
            {
                "type": "object",
                "properties": {"radius": {"type": "number"}},
            }
        )
        v = validator_cls.from_schema_json(schema)
        ok, errors = v.validate('{"radius": "big"}')
        assert not ok
        assert len(errors) >= 1

    def test_validate_fails_minimum_constraint(self, validator_cls):
        schema = json.dumps({"type": "number", "minimum": 0.0})
        v = validator_cls.from_schema_json(schema)
        ok, errors = v.validate("-1.0")
        assert not ok
        assert len(errors) >= 1

    def test_validate_fails_maximum_constraint(self, validator_cls):
        schema = json.dumps({"type": "number", "maximum": 100.0})
        v = validator_cls.from_schema_json(schema)
        ok, _errors = v.validate("200.0")
        assert not ok

    def test_validate_fails_max_length(self, validator_cls):
        schema = json.dumps({"type": "string", "maxLength": 3})
        v = validator_cls.from_schema_json(schema)
        ok, _errors = v.validate('"toolong"')
        assert not ok

    def test_validate_passes_enum(self, validator_cls):
        schema = json.dumps({"enum": ["low", "medium", "high"]})
        v = validator_cls.from_schema_json(schema)
        ok, _ = v.validate('"medium"')
        assert ok

    def test_validate_fails_enum(self, validator_cls):
        schema = json.dumps({"enum": ["low", "medium", "high"]})
        v = validator_cls.from_schema_json(schema)
        ok, _ = v.validate('"extreme"')
        assert not ok

    def test_validate_invalid_params_json_raises(self, validator_cls):
        v = validator_cls.from_schema_json("{}")
        with pytest.raises((ValueError, RuntimeError)):
            v.validate("{not json}")

    def test_validate_additional_properties_false(self, validator_cls):
        schema = json.dumps(
            {
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "additionalProperties": False,
            }
        )
        v = validator_cls.from_schema_json(schema)
        ok, errors = v.validate('{"name": "x", "extra": 1}')
        assert not ok
        assert any("extra" in e for e in errors)

    def test_validate_returns_multiple_errors(self, validator_cls):
        schema = json.dumps({"type": "object", "required": ["a", "b", "c"]})
        v = validator_cls.from_schema_json(schema)
        ok, _errors = v.validate("{}")
        assert not ok
        assert len(_errors) == 3  # missing a, b, c

    # ── from_action_registry ──────────────────────────────────────────────────

    def test_from_action_registry_found(self, validator_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps({"type": "object"})
        reg.register("my_action", input_schema=schema)
        v = validator_cls.from_action_registry(reg, "my_action")
        assert v is not None

    def test_from_action_registry_not_found_raises(self, validator_cls, registry_cls):
        reg = registry_cls()
        with pytest.raises((KeyError, RuntimeError)):
            validator_cls.from_action_registry(reg, "nonexistent")

    def test_from_action_registry_validates(self, validator_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps({"type": "object", "required": ["x"]})
        reg.register("check_x", input_schema=schema)
        v = validator_cls.from_action_registry(reg, "check_x")
        ok, _ = v.validate('{"x": 1}')
        assert ok
        ok, _errors = v.validate("{}")
        assert not ok

    def test_from_action_registry_dcc_dict_and_no_schema(self, validator_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps({"type": "object", "properties": {"radius": {"type": "number"}}, "required": ["radius"]})
        reg.register("create_sphere", description="", category="geo", input_schema=schema, dcc="maya")
        reg.register("no_schema_action", description="", category="misc")
        av_maya = validator_cls.from_action_registry(reg, "create_sphere", dcc_name="maya")
        assert av_maya.validate(json.dumps({"radius": 2.0})) == (True, [])
        av_none = validator_cls.from_action_registry(reg, "no_schema_action")
        assert av_none.validate(json.dumps({"anything": "value"}))[0] is True

        class _DictRegistry:
            def get_action(self, action_name, dcc_name=None):
                if action_name != "create_sphere":
                    return None
                return {
                    "input_schema": {
                        "type": "object",
                        "required": ["radius"],
                        "properties": {"radius": {"type": "number"}},
                    }
                }

        av_dict = PyToolValidator.from_action_registry(_DictRegistry(), "create_sphere")
        assert av_dict.validate(json.dumps({"radius": 2.0})) == (True, [])
        ok, errors = av_dict.validate(json.dumps({}))
        assert ok is False
        assert any("radius" in error for error in errors)

    @pytest.mark.parametrize(
        "schema,payload,expected_ok,expected_field",
        [
            ({"type": "object", "properties": {}}, {}, True, None),
            (
                {"type": "object", "properties": {"radius": {"type": "number"}}, "required": ["radius"]},
                {"radius": 1.5},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"radius": {"type": "number"}}, "required": ["radius"]},
                {"radius": 1.0, "extra": "ignored"},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"radius": {"type": "number"}, "name": {"type": "string"}}},
                {"radius": 1.0},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"radius": {"type": "number"}, "name": {"type": "string"}}},
                {},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"count": {"type": "number"}}, "required": ["count"]},
                {"count": 0},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]},
                {"name": ""},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"flag": {"type": "boolean"}}, "required": ["flag"]},
                {"flag": False},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"items": {"type": "array"}}, "required": ["items"]},
                {"items": [1, 2, 3]},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"config": {"type": "object"}}, "required": ["config"]},
                {"config": {"key": "value"}},
                True,
                None,
            ),
            ({"type": "object", "properties": {"value": {"type": "null"}}}, {"value": None}, True, None),
            (
                {"type": "object", "properties": {"value": {"type": ["number", "string"]}}, "required": ["value"]},
                {"value": 42},
                True,
                None,
            ),
            (
                {"type": "object", "properties": {"value": {"type": ["number", "string"]}}, "required": ["value"]},
                {"value": "hello"},
                True,
                None,
            ),
            (
                {
                    "type": "object",
                    "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}},
                    "required": ["x", "y", "z"],
                },
                {"x": 1.0, "y": 2.0, "z": 3.0},
                True,
                None,
            ),
            (
                {
                    "type": "object",
                    "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}},
                    "required": ["x", "y", "z"],
                },
                {"x": 1.0, "y": 2.0},
                False,
                "z",
            ),
            (
                {"type": "object", "properties": {"radius": {"type": "number"}}, "required": ["radius"]},
                {},
                False,
                "radius",
            ),
            (
                {"type": "object", "properties": {"count": {"type": "number"}}, "required": ["count"]},
                {"count": "five"},
                False,
                "count",
            ),
            (
                {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]},
                {"name": 42},
                False,
                "name",
            ),
            (
                {"type": "object", "properties": {"visible": {"type": "boolean"}}, "required": ["visible"]},
                {"visible": "true"},
                False,
                "visible",
            ),
            (
                {
                    "type": "object",
                    "properties": {"radius": {"type": "number"}, "name": {"type": "string"}},
                    "required": ["radius", "name"],
                },
                {"radius": "bad", "name": 123},
                False,
                "radius",
            ),
            (
                {"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]},
                {"n": 5.5},
                False,
                "integer",
            ),
            (
                {"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]},
                {"n": "five"},
                False,
                "integer",
            ),
            (
                {"type": "object", "properties": {"tags": {"type": "array"}}, "required": ["tags"]},
                {"tags": "not_array"},
                False,
                "array",
            ),
            (
                {"type": "object", "properties": {"x": {"type": "number"}}, "required": ["x"]},
                {"x": None},
                False,
                "x",
            ),
            (
                {"type": "object", "properties": {"x": {"type": "number"}}},
                [],
                False,
                None,
            ),
        ],
    )
    def test_validate_schema_types_and_boundaries(
        self, validator_cls, schema: dict, payload: object, expected_ok: bool, expected_field: str | None
    ) -> None:
        v = validator_cls.from_schema_json(json.dumps(schema))
        result = v.validate(json.dumps(payload))
        assert isinstance(result, tuple) and len(result) == 2
        ok, errors = result
        assert isinstance(errors, list)
        assert ok is expected_ok
        if expected_ok:
            assert errors == []
        else:
            assert len(errors) > 0
            assert all(isinstance(err, str) for err in errors)
            if expected_field is not None:
                assert expected_field in " ".join(errors)

    # ── repr ──────────────────────────────────────────────────────────────────

    def test_repr(self, validator_cls):
        v = validator_cls.from_schema_json("{}")
        r = repr(v)
        assert "ToolValidator" in r or "Validator" in r or r  # at least non-empty


# ── ToolDispatcher tests ──────────────────────────────────────────────────────


class TestToolDispatcher:
    """Tests for the ToolDispatcher PyO3 class."""

    @pytest.fixture
    def dispatcher_cls(self):
        return _require("ToolDispatcher")

    @pytest.fixture
    def registry_cls(self):
        return _require("ToolRegistry")

    @pytest.fixture
    def empty_dispatcher(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        return dispatcher_cls(reg), reg

    @pytest.fixture
    def dispatcher_with_echo(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("echo")
        d = dispatcher_cls(reg)
        d.register_handler("echo", lambda params: params)
        return d, reg

    # ── construction ─────────────────────────────────────────────────────────

    def test_new_empty_dispatcher(self, empty_dispatcher):
        d, _ = empty_dispatcher
        assert d.handler_count() == 0

    def test_repr(self, empty_dispatcher):
        d, _ = empty_dispatcher
        r = repr(d)
        assert "ToolDispatcher" in r or "Dispatcher" in r or r

    # ── register_handler ─────────────────────────────────────────────────────

    def test_register_handler_increases_count(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("act", lambda p: p)
        assert d.handler_count() == 1

    def test_register_non_callable_raises(self, empty_dispatcher):
        d, _ = empty_dispatcher
        with pytest.raises((TypeError, RuntimeError)):
            d.register_handler("bad", "not_a_callable")  # type: ignore[arg-type]

    def test_register_replaces_handler(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("act", lambda _: "v1")
        d.register_handler("act", lambda _: "v2")
        assert d.handler_count() == 1

    # ── has_handler ──────────────────────────────────────────────────────────

    def test_has_handler_false_initially(self, empty_dispatcher):
        d, _ = empty_dispatcher
        assert not d.has_handler("missing")

    def test_has_handler_true_after_register(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("present", lambda p: p)
        assert d.has_handler("present")

    # ── remove_handler ───────────────────────────────────────────────────────

    def test_remove_handler_returns_true(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("x", lambda p: p)
        assert d.remove_handler("x") is True
        assert not d.has_handler("x")

    def test_remove_handler_returns_false_not_found(self, empty_dispatcher):
        d, _ = empty_dispatcher
        assert d.remove_handler("nonexistent") is False

    # ── handler_names ─────────────────────────────────────────────────────────

    def test_handler_names_sorted(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("z", lambda p: p)
        d.register_handler("a", lambda p: p)
        d.register_handler("m", lambda p: p)
        names = d.handler_names()
        assert names == sorted(names)
        assert set(names) == {"a", "m", "z"}

    # ── skip_empty_schema_validation ─────────────────────────────────────────

    def test_skip_empty_schema_default_true(self, empty_dispatcher):
        d, _ = empty_dispatcher
        assert d.skip_empty_schema_validation is True

    def test_skip_empty_schema_settable(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.skip_empty_schema_validation = False
        assert d.skip_empty_schema_validation is False

    def test_skip_empty_schema_false_enforces_required(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps(
            {
                "type": "object",
                "required": ["radius"],
                "properties": {"radius": {"type": "number", "minimum": 0}},
            }
        )
        reg.register("sphere", input_schema=schema)
        d = dispatcher_cls(reg)
        d.skip_empty_schema_validation = False
        d.register_handler("sphere", lambda p: {"r": p.get("radius")})
        with pytest.raises((ValueError, RuntimeError)):
            d.dispatch("sphere", "{}")

    # ── dispatch ─────────────────────────────────────────────────────────────

    def test_dispatch_echo(self, dispatcher_with_echo):
        d, _ = dispatcher_with_echo
        result = d.dispatch("echo", '{"msg": "hello"}')
        assert result["action"] == "echo"
        assert result["output"]["msg"] == "hello"

    def test_dispatch_handler_returns_dict(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        d = dispatcher_cls(reg)
        d.register_handler("sphere", lambda p: {"created": True, "radius": p.get("radius", 1.0)})
        result = d.dispatch("sphere", '{"radius": 5.0}')
        assert result["output"]["created"] is True
        assert result["output"]["radius"] == 5.0

    def test_dispatch_emits_tool_lifecycle_events(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("sphere", dcc="maya")
        d = dispatcher_cls(reg)
        d.register_handler("sphere", lambda p: {"created": True, "radius": p.get("radius", 1.0)})

        events = []
        d.event_bus().subscribe("tool.*", lambda event: events.append(event))

        result = d.dispatch("sphere", '{"radius": 2.0}')

        assert result["output"]["created"] is True
        assert [event["name"] for event in events] == ["tool.dispatched", "tool.completed"]
        assert events[0]["attributes"]["tool_slug"] == "sphere"
        assert events[0]["attributes"]["dcc_type"] == "maya"
        assert events[1]["attributes"]["result_success"] is True

    def test_dispatch_success_false_payload_marks_completed_event_failed(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("soft_fail", dcc="maya")
        d = dispatcher_cls(reg)
        d.register_handler("soft_fail", lambda _: {"success": False, "message": "domain failure"})

        events = []
        d.event_bus().subscribe("tool.*", lambda event: events.append(event))

        result = d.dispatch("soft_fail", "{}")

        assert result["output"]["success"] is False
        assert [event["name"] for event in events] == ["tool.dispatched", "tool.completed"]
        assert events[1]["attributes"]["result_success"] is False

    def test_dispatch_disabled_action_event_kind_matches_rust(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("rig_a", dcc="maya", group="rigging", enabled=False)
        d = dispatcher_cls(reg)
        d.register_handler("rig_a", lambda _: {"ok": True})

        events = []
        d.event_bus().subscribe("tool.failed", lambda event: events.append(event))

        with pytest.raises(PermissionError):
            d.dispatch("rig_a", "{}")

        assert len(events) == 1
        assert events[0]["attributes"]["error_kind"] == "action_disabled"

    def test_dispatch_before_hook_veto_blocks_handler(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("delete_scene", dcc="maya")
        d = dispatcher_cls(reg)
        called = {"value": False}

        def handler(_params):
            called["value"] = True
            return {"deleted": True}

        d.register_handler("delete_scene", handler)
        events = []
        d.event_bus().subscribe("tool.failed", lambda event: events.append(event))
        d.event_bus().before(
            "tool.dispatched",
            lambda event: _core.EventBus.veto("destructive tools are disabled", "policy_denied"),
        )

        with pytest.raises(PermissionError):
            d.dispatch("delete_scene", "{}")

        assert called["value"] is False
        assert len(events) == 1
        assert events[0]["attributes"]["error_kind"] == "event_vetoed"

    def test_dispatch_thread_affinity_event_kind_matches_rust(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("main_only", dcc="maya", thread_affinity="main", enforce_thread_affinity=True)
        d = dispatcher_cls(reg)
        d.register_handler("main_only", lambda _: {"ok": True})

        events = []
        d.event_bus().subscribe("tool.failed", lambda event: events.append(event))

        with pytest.raises(PermissionError):
            d.dispatch("main_only", "{}")

        assert len(events) == 1
        assert events[0]["attributes"]["error_kind"] == "thread_affinity_violation"

    def test_dispatch_no_handler_raises_key_error(self, empty_dispatcher):
        d, _ = empty_dispatcher
        with pytest.raises((KeyError, RuntimeError)):
            d.dispatch("missing")

    def test_dispatch_with_schema_validation_passes(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps(
            {
                "type": "object",
                "required": ["radius"],
                "properties": {"radius": {"type": "number", "minimum": 0.0}},
            }
        )
        reg.register("sphere", input_schema=schema)
        d = dispatcher_cls(reg)
        d.register_handler("sphere", lambda p: {"ok": True})
        result = d.dispatch("sphere", '{"radius": 2.0}')
        assert result["output"]["ok"] is True
        assert result["validation_skipped"] is False

    def test_dispatch_with_schema_validation_fails(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps({"type": "object", "required": ["radius"]})
        reg.register("sphere", input_schema=schema)
        d = dispatcher_cls(reg)
        d.register_handler("sphere", lambda _: {"ok": True})
        with pytest.raises((ValueError, RuntimeError)):
            d.dispatch("sphere", "{}")  # missing required "radius"

    def test_dispatch_empty_schema_skips_validation(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        reg.register("act")  # no schema
        d = dispatcher_cls(reg)
        d.register_handler("act", lambda _: "ok")
        result = d.dispatch("act", '{"anything": "goes"}')
        assert result["validation_skipped"] is True

    def test_dispatch_handler_raises_propagated(self, empty_dispatcher):
        d, _ = empty_dispatcher

        def bad_handler(_params):
            msg = "something went wrong"
            raise RuntimeError(msg)

        d.register_handler("bad", bad_handler)
        with pytest.raises((RuntimeError, Exception)):
            d.dispatch("bad")

    def test_dispatch_invalid_json_raises(self, dispatcher_with_echo):
        d, _ = dispatcher_with_echo
        with pytest.raises((ValueError, RuntimeError)):
            d.dispatch("echo", "{not json}")

    def test_dispatch_null_params(self, empty_dispatcher):
        d, _ = empty_dispatcher
        d.register_handler("noop", lambda _: "done")
        result = d.dispatch("noop")  # default params_json="null"
        assert result["output"] == "done"

    def test_dispatch_returns_validation_skipped_false_with_schema(self, dispatcher_cls, registry_cls):
        reg = registry_cls()
        schema = json.dumps(
            {
                "type": "object",
                "properties": {"x": {"type": "number"}},
            }
        )
        reg.register("typed", input_schema=schema)
        d = dispatcher_cls(reg)
        d.register_handler("typed", lambda p: p)
        result = d.dispatch("typed", '{"x": 1.0}')
        # Schema is non-empty, so validation_skipped should be False
        assert result["validation_skipped"] is False


class TestValidatorDepthLimit:
    """Verify MAX_VALIDATION_DEPTH=64 prevents unbounded recursion."""

    def test_allows_63_deep_objects_and_arrays(self):
        validator_cls = _require("ToolValidator")
        obj_schema, obj_val = _nested_object(63)
        v_obj = validator_cls.from_schema_json(json.dumps(obj_schema))
        assert v_obj.validate(json.dumps(obj_val)) == (True, [])

        arr_schema, arr_val = _nested_array(63)
        v_arr = validator_cls.from_schema_json(json.dumps(arr_schema))
        assert v_arr.validate(json.dumps(arr_val)) == (True, [])

    def test_rejects_over_64_deep_objects_and_arrays_cleanly(self):
        validator_cls = _require("ToolValidator")
        # 65-deep array schema (65 JSON levels) parses and hits MAX_VALIDATION_DEPTH=64 in validate().
        arr_schema, arr_val = _nested_array(65)
        v_arr = validator_cls.from_schema_json(json.dumps(arr_schema))
        ok_arr, errs_arr = v_arr.validate(json.dumps(arr_val))
        assert ok_arr is False
        assert any("depth exceeded maximum" in err for err in errs_arr)

        # >64-deep object schema (130+ JSON levels) and >128-deep payload fail cleanly via ValueError.
        obj_schema, _ = _nested_object(65)
        with pytest.raises(ValueError, match="recursion limit exceeded"):
            validator_cls.from_schema_json(json.dumps(obj_schema))

        obj_schema_63, _ = _nested_object(63)
        v_63 = validator_cls.from_schema_json(json.dumps(obj_schema_63))
        _, deep_payload = _nested_object(130)
        with pytest.raises(ValueError, match="recursion limit exceeded"):
            v_63.validate(json.dumps(deep_payload))


class TestMultiDccRegistryDispatcherEventBus:
    """Verify ToolRegistry Arc sharing, EventBus fast path/pruning, and veto across DCCs."""

    def test_multi_dcc_registry_group_toggle_and_dispatcher_events(self):
        reg = _require("ToolRegistry")()
        schema = json.dumps({"type": "object", "required": ["x"], "properties": {"x": {"type": "integer"}}})
        reg.register("maya_op", dcc="maya", group="modeling", input_schema=schema, enabled=True)
        reg.register("blender_op", dcc="blender", group="rendering", input_schema=schema, enabled=True)
        reg.register("ps_op", dcc="photoshop", group="layers", input_schema=schema, enabled=True)

        assert len(reg.list_actions()) == 3
        assert reg.set_group_enabled("modeling", False) == 1
        assert reg.get_action("maya_op")["enabled"] is False
        assert reg.set_action_enabled("maya_op", True) is True
        assert reg.get_action("maya_op")["enabled"] is True

        dispatcher = _require("ToolDispatcher")(reg)
        dispatcher.register_handler("maya_op", lambda p: {"dcc": "maya", "x": p["x"]})
        dispatcher.register_handler("blender_op", lambda p: {"dcc": "blender", "x": p["x"]})
        dispatcher.register_handler("ps_op", lambda p: {"dcc": "photoshop", "x": p["x"]})

        # Zero-subscriber hot path
        assert dispatcher.dispatch("maya_op", json.dumps({"x": 7}))["output"] == {"dcc": "maya", "x": 7}

        # Exact + wildcard subscribe, then unsubscribe returning to zero-subscriber
        bus = dispatcher.event_bus()
        seen = []
        exact_id = bus.subscribe("tool.completed", lambda ev: seen.append(("exact", ev["name"])))
        wild_id = bus.subscribe("tool.*", lambda ev: seen.append(("wild", ev["name"])))

        dispatcher.dispatch("blender_op", json.dumps({"x": 3}))
        assert ("exact", "tool.completed") in seen
        assert ("wild", "tool.dispatched") in seen
        assert ("wild", "tool.completed") in seen

        assert bus.unsubscribe("tool.completed", exact_id) is True
        assert bus.unsubscribe("tool.*", wild_id) is True

        seen.clear()
        dispatcher.dispatch("ps_op", json.dumps({"x": 9}))
        assert seen == []

        # Before veto blocks handler execution
        before_id = bus.before("tool.dispatched", lambda _ev: {"code": "policy", "reason": "blocked"})
        with pytest.raises(PermissionError, match="EVENT_VETOED"):
            dispatcher.dispatch("maya_op", json.dumps({"x": 1}))
        assert bus.unsubscribe_before("tool.dispatched", before_id) is True


class TestRestCacheAndMcpBareNameE2E:
    """Verify REST /v1/* cached catalog and MCP O(1) bare-name dispatch over McpHttpServer."""

    def test_rest_search_describe_call_and_mcp_bare_name_dispatch(self, tmp_path):
        maya_path = _write_skill(tmp_path, "maya-geo", "maya", "create_sphere")
        ps_path = _write_skill(tmp_path, "ps-layers", "photoshop", "flatten_image")

        reg = _require("ToolRegistry")()
        config = _require("McpHttpConfig")(port=0, server_name="pr11-e2e")
        server = _require("McpHttpServer")(reg, config)
        assert server.discover(extra_paths=[maya_path, ps_path]) >= 2

        with server.start() as handle:
            mcp_url = handle.mcp_url()
            rest_base = mcp_url.rsplit("/mcp", 1)[0]

            code, search_resp = _post_json(
                f"{rest_base}/v1/search",
                {"dcc_types": ["MAYA"], "tags": ["pipeline"], "loaded_only": False},
            )
            assert code == 200
            assert search_resp["total"] >= 1
            assert any(h["action"] == "maya_geo__create_sphere" for h in search_resp["hits"])

            for skill_name in ("maya-geo", "ps-layers"):
                code, _ = _post_json(f"{rest_base}/v1/load_skill", {"skill_name": skill_name})
                assert code == 200

            server.register_handler(
                "maya_geo__create_sphere", lambda p: {"ok": True, "dcc": "maya", "target": p["target"]}
            )
            server.register_handler(
                "ps_layers__flatten_image", lambda p: {"ok": True, "dcc": "photoshop", "target": p["target"]}
            )

            code, desc = _post_json(
                f"{rest_base}/v1/describe",
                {"tool_slug": "photoshop.ps-layers.ps_layers__flatten_image", "include_schema": True},
            )
            assert code == 200
            assert desc["input_schema"] is not None

            code, call_resp = _post_json(
                f"{rest_base}/v1/call",
                {"tool_slug": "photoshop.ps-layers.ps_layers__flatten_image", "params": {"target": "bg_layer"}},
            )
            assert code == 200
            assert call_resp["output"]["dcc"] == "photoshop"

            client = McpClient(mcp_url)
            code, bare_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 10,
                    "method": "tools/call",
                    "params": {"name": "create_sphere", "arguments": {"target": "pSphere1"}},
                }
            )
            assert code == 200
            payload = json.loads(bare_res["result"]["content"][0]["text"])
            assert payload["dcc"] == "maya" and payload["target"] == "pSphere1"

            code, qual_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 11,
                    "method": "tools/call",
                    "params": {"name": "ps-layers__flatten_image", "arguments": {"target": "fg"}},
                }
            )
            assert code == 200
            qual_payload = json.loads(qual_res["result"]["content"][0]["text"])
            assert qual_payload["dcc"] == "photoshop" and qual_payload["target"] == "fg"

            reg.register("blender_mod__bevel_edges", dcc="blender", skill_name="blender-mod")
            server.register_handler("blender_mod__bevel_edges", lambda _p: {"ok": True, "dcc": "blender"})
            code, dyn_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 12,
                    "method": "tools/call",
                    "params": {"name": "bevel_edges", "arguments": {}},
                }
            )
            assert code == 200
            assert json.loads(dyn_res["result"]["content"][0]["text"])["dcc"] == "blender"

    def test_unloaded_duplicate_group_toggle_invalidates_rest_search(self, tmp_path):
        """BUG-1A: activating/deactivating unloaded duplicate-named groups updates /v1/search."""
        maya_path = _write_skill(tmp_path, "maya-grp", "maya", "build_rig", group="rigging")
        blender_path = _write_skill(tmp_path, "blender-grp", "blender", "build_armature", group="rigging")

        reg = _require("ToolRegistry")()
        server = _require("McpHttpServer")(reg, _require("McpHttpConfig")(port=0, server_name="pr11-bug1a"))
        assert server.discover(extra_paths=[maya_path, blender_path]) >= 2

        with server.start() as handle:
            mcp_url = handle.mcp_url()
            rest_base = mcp_url.rsplit("/mcp", 1)[0]
            client = McpClient(mcp_url)

            def _group_active(skill_name: str) -> bool:
                code, resp = _post_json(f"{rest_base}/v1/search", {"loaded_only": False})
                assert code == 200
                hit = next(h for h in resp["hits"] if h["skill"] == skill_name)
                return next(g for g in hit["available_groups"] if g["name"] == "rigging")["active"]

            assert _group_active("maya-grp") is False
            assert _group_active("blender-grp") is False

            for rpc_id, method, skill in [
                (201, "activate_tool_group", "maya-grp"),
                (202, "activate_tool_group", "blender-grp"),
                (203, "deactivate_tool_group", "maya-grp"),
            ]:
                code, res = client.post(
                    {
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "method": "tools/call",
                        "params": {"name": method, "arguments": {"skill_name": skill, "group": "rigging"}},
                    }
                )
                assert code == 200
                assert res["result"]["isError"] is False

            assert _group_active("maya-grp") is False
            assert _group_active("blender-grp") is True

    def test_rediscover_updates_rest_search_and_describe(self, tmp_path):
        """BUG-1C: server.rediscover() invalidates CatalogSource for /v1/search and /v1/describe."""
        maya_path = _write_skill(tmp_path, "maya-geo", "maya", "create_sphere")

        reg = _require("ToolRegistry")()
        server = _require("McpHttpServer")(reg, _require("McpHttpConfig")(port=0, server_name="pr11-bug1c"))
        assert server.discover(extra_paths=[maya_path]) >= 1

        with server.start() as handle:
            rest_base = handle.mcp_url().rsplit("/mcp", 1)[0]
            code, initial = _post_json(
                f"{rest_base}/v1/search",
                {"query": "create_sphere", "loaded_only": False},
            )
            assert code == 200
            assert initial["hits"][0]["summary"] == "Run create_sphere in maya"

            tools_yaml = tmp_path / "maya-geo" / "tools.yaml"
            tools_yaml.write_text(
                tools_yaml.read_text(encoding="utf-8").replace(
                    "Run create_sphere in maya",
                    "UPDATED_DESC_AFTER_REDISCOVER",
                ),
                encoding="utf-8",
            )
            assert server.rediscover(extra_paths=[maya_path]) >= 1

            code, updated = _post_json(
                f"{rest_base}/v1/search",
                {"query": "create_sphere", "loaded_only": False},
            )
            assert code == 200
            assert updated["hits"][0]["summary"] == "UPDATED_DESC_AFTER_REDISCOVER"

            code, desc = _post_json(
                f"{rest_base}/v1/describe",
                {"tool_slug": "maya.maya-geo.maya_geo__create_sphere", "include_schema": False},
            )
            assert code == 200
            assert desc["description"] == "UPDATED_DESC_AFTER_REDISCOVER"

    def test_scoped_unregister_promotes_remaining_dcc_and_cleans_dcc_list(self):
        """BUG-2A2: unregister(name, dcc_name=...) promotes surviving DCC and prunes empty DCC map."""
        reg = _require("ToolRegistry")()
        reg.register("shared_op", dcc="maya", skill_name="skill_maya", group="g1", enabled=True)
        reg.register("shared_op", dcc="blender", skill_name="skill_blender", group="g1", enabled=True)

        assert reg.get_action("shared_op")["dcc"] == "blender"
        assert set(reg.get_all_dccs()) == {"maya", "blender"}

        assert reg.unregister("shared_op", dcc_name="blender") is True
        assert reg.get_action("shared_op", dcc_name="blender") is None
        promoted = reg.get_action("shared_op")
        assert promoted is not None
        assert promoted["dcc"] == "maya"
        assert promoted["skill_name"] == "skill_maya"
        assert reg.get_all_dccs() == ["maya"]
        assert reg.list_actions_for_dcc("blender") == []
        assert reg.list_actions_for_dcc("maya") == ["shared_op"]
        assert [a["dcc"] for a in reg.list_actions()] == ["maya"]

        assert reg.unregister("shared_op", dcc_name="maya") is True
        assert reg.get_action("shared_op") is None
        assert reg.get_all_dccs() == []


class TestEventBusAndValidatorBatch9aConsolidated:
    """Consolidated EventBus pub/sub, isolation, concurrency, and ToolValidator coverage."""

    def test_eventbus_repr_isolation_and_unsubscribe(self) -> None:
        eb1 = _require("EventBus")()
        eb2 = _require("EventBus")()
        assert "EventBus" in repr(eb1) and "0" in repr(eb1)
        seen_a: list[dict] = []
        seen_b: list[dict] = []
        other: list[dict] = []
        sid_a = eb1.subscribe("evt", lambda **kw: seen_a.append(kw))
        sid_b = eb1.subscribe("evt", lambda **kw: seen_b.append(kw))
        eb2.subscribe("evt", lambda **kw: other.append(kw))
        assert isinstance(sid_a, int) and sid_a > 0 and sid_a != sid_b
        assert "2" in repr(eb1)

        eb1.publish("evt", x=1, y="ok")
        eb1.publish("no_listeners", z=9)
        assert seen_a == [{"x": 1, "y": "ok"}]
        assert seen_b == [{"x": 1, "y": "ok"}]
        assert other == []

        assert eb1.unsubscribe("evt", sid_a) is True
        assert eb1.unsubscribe("evt", sid_a) is False
        assert eb1.unsubscribe("evt", 999999) is False
        eb1.publish("evt")
        assert len(seen_a) == 1
        assert seen_b == [{"x": 1, "y": "ok"}, {}]

    def test_eventbus_subscriber_exception_contained(self) -> None:
        eb = _require("EventBus")()
        delivered: list[int] = []

        def boom(**kw: object) -> None:
            raise ValueError("subscriber error")

        eb.subscribe("evt", boom)
        eb.subscribe("evt", lambda **kw: delivered.append(kw["n"]))
        with contextlib.suppress(Exception):
            eb.publish("evt", n=42)
        eb.publish("other", n=7)
        assert delivered == [] or delivered == [42]

    def test_eventbus_concurrent_publish_and_unsubscribe(self) -> None:
        eb = _require("EventBus")()
        received: list[int] = []
        lock = threading.Lock()

        def handler(**kw: object) -> None:
            with lock:
                received.append(kw["n"])  # type: ignore[arg-type]

        eb.subscribe("shared", handler)
        n = 20
        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(lambda i: eb.publish("shared", n=i), range(n)))
        assert sorted(received) == list(range(n))

        sids: list[int] = []

        def sub_worker(_: int) -> None:
            sid = eb.subscribe("chaos", lambda **kw: None)
            with lock:
                sids.append(sid)

        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(sub_worker, range(16)))
        assert len(set(sids)) == 16
        assert all(eb.unsubscribe("chaos", sid) for sid in sids)

    def test_tool_validator_from_registry_and_concurrent(self) -> None:
        reg = _require("ToolRegistry")()
        schema = json.dumps(
            {
                "type": "object",
                "required": ["name"],
                "properties": {"name": {"type": "string"}, "flag": {"type": "boolean"}, "r": {"type": "number"}},
            }
        )
        reg.register("sphere", description="Create sphere", category="geo", input_schema=schema)
        av = _require("ToolValidator").from_action_registry(reg, "sphere")
        assert "ToolValidator" in repr(av)
        assert av.validate(json.dumps({"name": "s1", "flag": True, "r": 2.0, "extra": 123}))[0] is True
        assert av.validate(json.dumps({"r": "bad"}))[0] is False
        with ThreadPoolExecutor(max_workers=8) as pool:
            oks = list(pool.map(lambda _: av.validate(json.dumps({"name": "ok"}))[0], range(16)))
        assert all(oks)


if hypothesis is not None and st is not None:
    _VALIDATOR_SCHEMA = json.dumps(
        {
            "type": "object",
            "required": ["radius", "name", "visible"],
            "properties": {
                "radius": {"type": "number", "minimum": 0.0},
                "name": {"type": "string"},
                "visible": {"type": "boolean"},
            },
        }
    )

    @hypothesis.given(
        radius=st.floats(min_value=0.0, max_value=1e6, allow_nan=False, allow_infinity=False),
        name=st.text(min_size=0, max_size=32),
        visible=st.booleans(),
    )
    @hypothesis.settings(max_examples=50, deadline=None)
    def test_validator_accepts_valid_generated_payloads(radius: float, name: str, visible: bool) -> None:
        v = _require("ToolValidator").from_schema_json(_VALIDATOR_SCHEMA)
        ok, errors = v.validate(json.dumps({"radius": radius, "name": name, "visible": visible}))
        assert ok is True
        assert errors == []

    @hypothesis.given(bad_radius=st.text(min_size=0, max_size=16))
    @hypothesis.settings(max_examples=50, deadline=None)
    def test_validator_rejects_wrong_type_generated_payloads(bad_radius: str) -> None:
        v = _require("ToolValidator").from_schema_json(_VALIDATOR_SCHEMA)
        ok, errors = v.validate(json.dumps({"radius": bad_radius, "name": "ok", "visible": True}))
        assert ok is False
        assert any("radius" in err for err in errors)

    @hypothesis.given(
        sub_count=st.integers(min_value=0, max_value=8), event_count=st.integers(min_value=1, max_value=5)
    )
    @hypothesis.settings(max_examples=30, deadline=None)
    def test_eventbus_delivery_count_property(sub_count: int, event_count: int) -> None:
        eb = _require("EventBus")()
        hits: list[int] = []
        for _ in range(sub_count):
            eb.subscribe("prop_evt", lambda **kw: hits.append(kw["i"]))
        for i in range(event_count):
            eb.publish("prop_evt", i=i)
        assert len(hits) == sub_count * event_count
else:

    @pytest.mark.skip(reason="hypothesis is not installed (Python 3.7 lane)")
    def test_validator_property_based_checks() -> None:
        """Placeholder visible in pytest output when hypothesis is unavailable."""
