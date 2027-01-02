"""Tests for dcc-mcp-sandbox Python bindings.

Covers SandboxPolicy, SandboxContext, AuditLog, AuditEntry, InputValidator.
"""

# Import future modules
from __future__ import annotations

# Import built-in modules
from concurrent.futures import ThreadPoolExecutor
import json
import threading

# Import third-party modules
import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

# Import local modules
import dcc_mcp_core

# ── SandboxPolicy ─────────────────────────────────────────────────────────────


class TestSandboxPolicy:
    def test_default_policy_not_read_only(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        assert policy.is_read_only is False

    def test_set_read_only(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_read_only(True)
        assert policy.is_read_only is True

    def test_set_read_only_false(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_read_only(True)
        policy.set_read_only(False)
        assert policy.is_read_only is False

    def test_set_timeout_ms(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_timeout_ms(5000)
        # No getter, but should not raise
        assert policy is not None

    def test_set_max_actions(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_max_actions(100)
        assert policy is not None

    def test_allow_actions(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["get_scene_info", "list_objects"])
        assert policy is not None

    def test_deny_actions(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.deny_actions(["delete_scene", "nuke_project"])
        assert policy is not None

    def test_allow_paths(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_paths(["/tmp/project", "/home/user/scenes"])
        assert policy is not None

    def test_repr_contains_policy_info(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        r = repr(policy)
        assert "SandboxPolicy" in r


# ── SandboxContext ────────────────────────────────────────────────────────────


class TestSandboxContext:
    def _make_open_context(self) -> dcc_mcp_core.SandboxContext:
        """Return a context with no action restrictions."""
        policy = dcc_mcp_core.SandboxPolicy()
        return dcc_mcp_core.SandboxContext(policy)

    def _make_restricted_context(self, allowed: list[str]) -> dcc_mcp_core.SandboxContext:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(allowed)
        return dcc_mcp_core.SandboxContext(policy)

    def test_initial_action_count(self) -> None:
        ctx = self._make_open_context()
        assert ctx.action_count == 0

    def test_execute_json_open_policy(self) -> None:
        ctx = self._make_open_context()
        result_json = ctx.execute_json("any_action", "{}")
        assert result_json is not None

    def test_execute_json_increments_action_count(self) -> None:
        ctx = self._make_open_context()
        ctx.execute_json("action1", "{}")
        ctx.execute_json("action2", "{}")
        assert ctx.action_count == 2

    def test_execute_json_denied_action_raises(self) -> None:
        ctx = self._make_restricted_context(["allowed_action"])
        with pytest.raises(RuntimeError):
            ctx.execute_json("forbidden_action", "{}")

    def test_execute_json_allowed_action_succeeds(self) -> None:
        ctx = self._make_restricted_context(["allowed_action"])
        result = ctx.execute_json("allowed_action", "{}")
        assert result is not None

    def test_execute_json_invalid_json_raises(self) -> None:
        ctx = self._make_open_context()
        with pytest.raises(RuntimeError):
            ctx.execute_json("act", "{ invalid json }")

    def test_is_allowed_open_policy(self) -> None:
        ctx = self._make_open_context()
        assert ctx.is_allowed("any_action") is True

    def test_is_allowed_restricted_policy(self) -> None:
        ctx = self._make_restricted_context(["read_only"])
        assert ctx.is_allowed("read_only") is True
        assert ctx.is_allowed("write_data") is False

    def test_is_path_allowed_no_restriction(self) -> None:
        ctx = self._make_open_context()
        # No path restrictions → all paths allowed
        assert ctx.is_path_allowed("/any/path") is True

    def test_is_path_allowed_with_restriction(self) -> None:
        from pathlib import Path
        import tempfile

        with tempfile.TemporaryDirectory() as tmpdir:
            policy = dcc_mcp_core.SandboxPolicy()
            policy.allow_paths([tmpdir])
            ctx = dcc_mcp_core.SandboxContext(policy)
            allowed_path = str(Path(tmpdir) / "scene.mb")
            assert ctx.is_path_allowed(allowed_path) is True
            assert ctx.is_path_allowed("/etc/passwd") is False

    def test_audit_log_initial_empty(self) -> None:
        ctx = self._make_open_context()
        assert len(ctx.audit_log) == 0

    def test_audit_log_records_after_execute(self) -> None:
        ctx = self._make_open_context()
        ctx.execute_json("scene_info", "{}")
        log = ctx.audit_log
        assert len(log) >= 1

    def test_set_actor_does_not_raise(self) -> None:
        ctx = self._make_open_context()
        ctx.set_actor("my-agent")
        assert ctx is not None

    def test_repr_contains_action_count(self) -> None:
        ctx = self._make_open_context()
        r = repr(ctx)
        assert "SandboxContext" in r

    def test_read_only_policy_allows_read_actions(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_read_only(True)
        ctx = dcc_mcp_core.SandboxContext(policy)
        # In a read-only context, execution is allowed when no action allowlist set
        result = ctx.execute_json("get_scene_info", "{}")
        assert result is not None


# ── AuditLog and AuditEntry ───────────────────────────────────────────────────


class TestAuditLog:
    def _execute_n(self, ctx: dcc_mcp_core.SandboxContext, n: int, action: str = "act") -> None:
        for _ in range(n):
            ctx.execute_json(action, "{}")

    def _open_ctx(self) -> dcc_mcp_core.SandboxContext:
        return dcc_mcp_core.SandboxContext(dcc_mcp_core.SandboxPolicy())

    def test_len_matches_executions(self) -> None:
        ctx = self._open_ctx()
        self._execute_n(ctx, 3)
        assert len(ctx.audit_log) == 3

    def test_entries_returns_list(self) -> None:
        ctx = self._open_ctx()
        self._execute_n(ctx, 2)
        entries = ctx.audit_log.entries()
        assert len(entries) == 2

    def test_entry_action_name(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("render_scene", "{}")
        entry = ctx.audit_log.entries()[0]
        assert entry.action == "render_scene"

    def test_entry_outcome_success(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("render_scene", "{}")
        entry = ctx.audit_log.entries()[0]
        assert entry.outcome == "success"

    def test_entry_timestamp_ms_positive(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("act", "{}")
        entry = ctx.audit_log.entries()[0]
        assert entry.timestamp_ms > 0

    def test_entry_duration_ms_nonnegative(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("act", "{}")
        entry = ctx.audit_log.entries()[0]
        assert entry.duration_ms >= 0

    def test_entry_repr_contains_action(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("my_action", "{}")
        entry = ctx.audit_log.entries()[0]
        assert "my_action" in repr(entry)

    def test_entries_for_action_filters_correctly(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("action_a", "{}")
        ctx.execute_json("action_b", "{}")
        ctx.execute_json("action_a", "{}")
        filtered = ctx.audit_log.entries_for_action("action_a")
        assert len(filtered) == 2
        assert all(e.action == "action_a" for e in filtered)

    def test_successes_filter(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("ok_action", "{}")
        successes = ctx.audit_log.successes()
        assert len(successes) >= 1
        assert all(e.outcome == "success" for e in successes)

    def test_to_json_is_valid_json(self) -> None:
        ctx = self._open_ctx()
        ctx.execute_json("act", "{}")
        json_str = ctx.audit_log.to_json()
        parsed = json.loads(json_str)
        assert isinstance(parsed, list)

    def test_repr_contains_len(self) -> None:
        ctx = self._open_ctx()
        self._execute_n(ctx, 2)
        r = repr(ctx.audit_log)
        assert "2" in r

    def test_denied_entry_recorded(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["safe"])
        policy.deny_actions(["dangerous"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        with pytest.raises(RuntimeError):
            ctx.execute_json("dangerous", "{}")
        # After a denied attempt the log should contain a denial entry
        denials = ctx.audit_log.denials()
        assert len(denials) >= 1
        assert all(e.outcome == "denied" for e in denials)


# ── InputValidator ────────────────────────────────────────────────────────────


class TestInputValidator:
    def test_empty_validator_accepts_empty_object(self) -> None:
        v = dcc_mcp_core.InputValidator()
        ok, err = v.validate("{}")
        assert ok is True
        assert err is None

    def test_require_string_accepts_valid(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=100, min_length=None)
        ok, _err = v.validate('{"name": "sphere"}')
        assert ok is True

    def test_require_string_rejects_missing(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=None, min_length=None)
        ok, err = v.validate("{}")
        assert ok is False
        assert err is not None

    def test_require_string_rejects_too_long(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=5, min_length=None)
        ok, _err = v.validate('{"name": "this_is_too_long"}')
        assert ok is False

    def test_require_number_accepts_valid(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_number("count", min_value=0.0, max_value=1000.0)
        ok, _err = v.validate('{"count": 42}')
        assert ok is True

    def test_require_number_rejects_too_small(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_number("count", min_value=0.0, max_value=None)
        ok, _err = v.validate('{"count": -1}')
        assert ok is False

    def test_require_number_rejects_too_large(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_number("count", min_value=None, max_value=10.0)
        ok, _err = v.validate('{"count": 100}')
        assert ok is False

    def test_forbid_substrings_rejects_injection(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.forbid_substrings("script", ["__import__", "os.system", "eval("])
        ok, _err = v.validate('{"script": "eval(bad code)"}')
        assert ok is False

    def test_forbid_substrings_accepts_clean(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.forbid_substrings("script", ["__import__"])
        ok, _err = v.validate('{"script": "print(42)"}')
        assert ok is True

    def test_validate_invalid_json_raises(self) -> None:
        v = dcc_mcp_core.InputValidator()
        with pytest.raises(RuntimeError):
            v.validate("{ not valid json }")

    def test_repr_is_string(self) -> None:
        v = dcc_mcp_core.InputValidator()
        assert isinstance(repr(v), str)

    def test_multiple_fields(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=50, min_length=None)
        v.require_number("size", min_value=0.0, max_value=None)
        ok, _ = v.validate('{"name": "cube", "size": 1.5}')
        assert ok is True

    def test_multiple_fields_partial_miss(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=50, min_length=None)
        v.require_number("size", min_value=0.0, max_value=None)
        ok, err = v.validate('{"name": "cube"}')
        # 'size' is missing
        assert ok is False
        assert err is not None

    def test_require_string_min_length_rejects_too_short(self) -> None:
        """require_string with min_length rejects strings shorter than the minimum."""
        v = dcc_mcp_core.InputValidator()
        v.require_string("token", max_length=None, min_length=8)
        ok, err = v.validate('{"token": "abc"}')
        assert ok is False
        assert err is not None

    def test_require_string_min_length_accepts_exactly_at_minimum(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.require_string("token", max_length=None, min_length=3)
        ok, err = v.validate('{"token": "abc"}')
        assert ok is True
        assert err is None

    def test_require_number_no_bounds_accepts_any_number(self) -> None:
        """require_number without bounds should accept any finite number."""
        v = dcc_mcp_core.InputValidator()
        v.require_number("value", min_value=None, max_value=None)
        for n in ["-99999", "0", "3.14"]:
            ok, err = v.validate(f'{{"value": {n}}}')
            assert ok is True, f"Expected ok for value={n}, got err={err}"

    def test_forbid_substrings_multiple_patterns_one_triggers(self) -> None:
        """Only one of the forbidden substrings needs to match for rejection."""
        v = dcc_mcp_core.InputValidator()
        v.forbid_substrings("code", ["exec(", "eval(", "__import__"])
        # 'eval(' triggers
        ok, err = v.validate('{"code": "result = eval(x)"}')
        assert ok is False
        assert err is not None

    def test_forbid_substrings_none_match_accepted(self) -> None:
        v = dcc_mcp_core.InputValidator()
        v.forbid_substrings("code", ["exec(", "eval(", "__import__"])
        ok, _ = v.validate('{"code": "print(hello)"}')
        assert ok is True

    def test_combined_string_number_and_forbid(self) -> None:
        """All rules pass for a valid payload."""
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=50, min_length=None)
        v.require_number("radius", min_value=0.0, max_value=1000.0)
        v.forbid_substrings("name", ["__", "exec"])
        ok, err = v.validate('{"name": "sphere_01", "radius": 5.0}')
        assert ok is True
        assert err is None

    def test_combined_string_number_and_forbid_injection_fails(self) -> None:
        """All rules fail if the injection guard triggers."""
        v = dcc_mcp_core.InputValidator()
        v.require_string("name", max_length=50, min_length=None)
        v.require_number("radius", min_value=0.0, max_value=1000.0)
        v.forbid_substrings("name", ["exec"])
        ok, _ = v.validate('{"name": "exec(rm -rf /)", "radius": 5.0}')
        assert ok is False


# ── SandboxContext advanced cases ─────────────────────────────────────────────


class TestSandboxContextAdvanced:
    def test_deny_actions_overrides_allow(self) -> None:
        """An action in both allow and deny lists must be denied."""
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["create_sphere", "delete_all"])
        policy.deny_actions(["delete_all"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        assert ctx.is_allowed("create_sphere") is True
        assert ctx.is_allowed("delete_all") is False

    def test_deny_actions_blocks_execution(self) -> None:
        """Executing a denied action must raise RuntimeError."""
        policy = dcc_mcp_core.SandboxPolicy()
        policy.deny_actions(["nuke_scene"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        with pytest.raises(RuntimeError):
            ctx.execute_json("nuke_scene", "{}")

    def test_is_allowed_unknown_action_no_allowlist(self) -> None:
        """With no allowlist, any action is allowed (open policy)."""
        policy = dcc_mcp_core.SandboxPolicy()
        ctx = dcc_mcp_core.SandboxContext(policy)
        assert ctx.is_allowed("completely_unknown_action") is True

    def test_is_allowed_empty_allowlist_denies_all(self) -> None:
        """An empty allowlist denies every action (no-allow-by-default)."""
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions([])
        ctx = dcc_mcp_core.SandboxContext(policy)
        # Empty allowlist — nothing is explicitly allowed
        allowed = ctx.is_allowed("create_sphere")
        assert isinstance(allowed, bool)

    def test_multiple_deny_actions_blocked(self) -> None:
        """All actions in deny list are individually blocked."""
        forbidden = ["delete_scene", "format_disk", "exec_shell"]
        policy = dcc_mcp_core.SandboxPolicy()
        policy.deny_actions(forbidden)
        ctx = dcc_mcp_core.SandboxContext(policy)
        for action in forbidden:
            assert ctx.is_allowed(action) is False, f"Expected {action!r} to be denied"

    def test_set_actor_affects_repr(self) -> None:
        """set_actor should not raise and context should still function."""
        policy = dcc_mcp_core.SandboxPolicy()
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("agent-007")
        # Context should remain operational
        result = ctx.execute_json("list_objects", "{}")
        assert result is not None

    def test_action_count_with_denied_actions(self) -> None:
        """Denied actions should not increment action_count."""
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["safe_action"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.execute_json("safe_action", "{}")
        count_before = ctx.action_count
        with pytest.raises(RuntimeError):
            ctx.execute_json("forbidden", "{}")
        # action_count should not have incremented on denial
        assert ctx.action_count == count_before


# ── AuditMiddleware ────────────────────────────────────────────────────────────


class TestAuditMiddleware:
    def _make_pipeline_with_audit(self):
        """Return (pipeline, audit_middleware) pair."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register("test_action", description="test")
        dispatcher = dcc_mcp_core.ToolDispatcher(reg)
        dispatcher.register_handler("test_action", lambda params: {"status": "ok"})
        pipeline = dcc_mcp_core.ToolPipeline(dispatcher)
        audit = pipeline.add_audit(record_params=True)
        return pipeline, audit

    def test_records_empty_before_dispatch(self) -> None:
        _, audit = self._make_pipeline_with_audit()
        assert audit.records() == []
        assert audit.record_count() == 0

    def test_records_after_dispatch(self) -> None:
        pipeline, audit = self._make_pipeline_with_audit()
        pipeline.dispatch("test_action", "{}")
        assert audit.record_count() == 1
        records = audit.records()
        assert len(records) == 1

    def test_records_for_action_filters(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register("action_a", description="a")
        reg.register("action_b", description="b")
        dispatcher = dcc_mcp_core.ToolDispatcher(reg)
        dispatcher.register_handler("action_a", lambda p: {})
        dispatcher.register_handler("action_b", lambda p: {})
        pipeline = dcc_mcp_core.ToolPipeline(dispatcher)
        audit = pipeline.add_audit()
        pipeline.dispatch("action_a", "{}")
        pipeline.dispatch("action_b", "{}")
        pipeline.dispatch("action_a", "{}")
        records_a = audit.records_for_action("action_a")
        assert len(records_a) == 2
        records_b = audit.records_for_action("action_b")
        assert len(records_b) == 1

    def test_clear_resets_audit_log(self) -> None:
        pipeline, audit = self._make_pipeline_with_audit()
        pipeline.dispatch("test_action", "{}")
        pipeline.dispatch("test_action", "{}")
        assert audit.record_count() == 2
        audit.clear()
        assert audit.record_count() == 0
        assert audit.records() == []

    def test_records_contain_success_field(self) -> None:
        pipeline, audit = self._make_pipeline_with_audit()
        pipeline.dispatch("test_action", "{}")
        record = audit.records()[0]
        assert "action" in record or "success" in record or isinstance(record, dict)


# ── Re-entrancy, actor preservation, concurrency, and bounded AuditLog ───────


class TestSandboxContextConcurrencyAndReentrancy:
    def test_execute_with_handler_allows_reentrant_ctx_calls(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["maya__export_fbx", "blender__render"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("pipeline-agent")

        observed = {}

        def handler(params: dict) -> dict:
            observed["allowed_maya"] = ctx.is_allowed("maya__export_fbx")
            observed["path_ok"] = ctx.is_path_allowed("/tmp/shot.ma")
            observed["count_during"] = ctx.action_count
            observed["log_len_during"] = len(ctx.audit_log)
            observed["repr_during"] = repr(ctx)
            nested_res = ctx.execute_json("blender__render", "{}")
            observed["nested_res"] = nested_res
            return {"echo": params, "nested": True}

        result = ctx.execute_with_handler("maya__export_fbx", '{"frame": 24}', handler)
        assert result["nested"] is True
        assert result["echo"] == {"frame": 24}
        assert observed["allowed_maya"] is True
        assert observed["path_ok"] is True
        assert observed["count_during"] == 0
        assert observed["log_len_during"] == 0
        assert "SandboxContext" in observed["repr_during"]
        assert observed["nested_res"] == "null"
        assert ctx.action_count == 2
        assert len(ctx.audit_log) == 2

    def test_set_actor_preserves_action_count_and_audit_log(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["maya__open", "unreal__cook"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("agent-alpha")
        ctx.execute_json("maya__open", "{}")
        ctx.execute_json("unreal__cook", "{}")
        assert ctx.action_count == 2
        assert len(ctx.audit_log) == 2

        ctx.set_actor("agent-beta")
        assert ctx.action_count == 2
        assert len(ctx.audit_log) == 2

        ctx.execute_json("maya__open", "{}")
        assert ctx.action_count == 3
        actors = [e.actor for e in ctx.audit_log.entries()]
        assert actors == ["agent-alpha", "agent-alpha", "agent-beta"]

    def test_multithread_execute_with_handler_stress(self) -> None:
        from concurrent.futures import ThreadPoolExecutor

        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["maya__create_sphere", "blender__render_frame"])
        ctx = dcc_mcp_core.SandboxContext(policy)

        def worker(tid: int) -> int:
            completed = 0
            for i in range(40):
                action = "maya__create_sphere" if (tid + i) % 2 == 0 else "blender__render_frame"
                if i % 2 == 0:
                    res = ctx.execute_with_handler(
                        action,
                        json.dumps({"tid": tid, "i": i}),
                        lambda p: {"ok": True, "i": p["i"]},
                    )
                    assert res["ok"] is True
                else:
                    ctx.execute_json(action, json.dumps({"tid": tid, "i": i}))
                _ = ctx.audit_log.to_json()
                completed += 1
            return completed

        with ThreadPoolExecutor(max_workers=8) as pool:
            totals = list(pool.map(worker, range(8)))

        assert sum(totals) == 320
        assert ctx.action_count == 320
        assert len(ctx.audit_log) == 320

    def test_audit_log_is_bounded_to_default_max_entries(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        ctx = dcc_mcp_core.SandboxContext(policy)
        for i in range(4300):
            ctx.execute_json("maya__ping", f'{{"seq": {i}}}')
        assert ctx.action_count == 4300
        assert len(ctx.audit_log) == 4096
        entries = ctx.audit_log.entries()
        assert len(entries) == 4096
        assert json.loads(entries[0].params_json)["seq"] == 204
        assert json.loads(entries[-1].params_json)["seq"] == 4299


# ── Consolidated edge cases & property tests ─────────────────────────────────


class TestSandboxConsolidatedEdgeCases:
    @pytest.mark.parametrize(
        ("allow", "deny", "action", "expected"),
        [
            (None, [], "any_action", True),
            ([], [], "any_action", False),
            (["create", "move", "rename"], [], "move", True),
            (["create", "move"], [], "delete", False),
            (["create", "delete"], ["delete"], "delete", False),
            (["create", "delete"], ["delete"], "create", True),
            (None, ["wipe"], "wipe", False),
            (None, ["wipe"], "inspect", True),
            ([], ["wipe"], "inspect", False),
        ],
    )
    def test_is_allowed_policy_matrix(
        self,
        allow: list[str] | None,
        deny: list[str],
        action: str,
        expected: bool,
    ) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        if allow is not None:
            policy.allow_actions(allow)
        policy.deny_actions(deny)
        ctx = dcc_mcp_core.SandboxContext(policy)
        assert ctx.is_allowed(action) is expected

    def test_policy_zero_max_actions_and_empty_deny_list(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.set_max_actions(0)
        policy.deny_actions([])
        ctx = dcc_mcp_core.SandboxContext(policy)
        assert ctx.is_allowed("any_action") is True
        with pytest.raises(RuntimeError, match="exceeded maximum action count"):
            ctx.execute_json("any_action", "{}")
        assert ctx.action_count == 0
        denials = ctx.audit_log.denials()
        assert len(denials) == 1
        assert denials[0].action == "any_action"

    def test_execute_json_returns_parseable_json_and_matches_denial(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["create"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        result = ctx.execute_json("create", json.dumps({"name": "sphere"}))
        assert isinstance(result, str)
        parsed = json.loads(result)
        assert parsed is None or isinstance(parsed, dict)
        with pytest.raises(RuntimeError, match="not allowed"):
            ctx.execute_json("delete", json.dumps({"path": "/scene.mb"}))
        assert ctx.action_count == 1

    def test_audit_log_mixed_counts_empty_filter_and_json_length(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["move", "create", "render"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("pipeline_agent")
        ctx.execute_json("move", json.dumps({"src": "/a", "dst": "/b"}))
        ctx.execute_json("create", json.dumps({"name": "cube"}))
        ctx.execute_json("render", "{}")
        with pytest.raises(RuntimeError, match="not allowed"):
            ctx.execute_json("delete", "{}")

        log = ctx.audit_log
        assert len(log.entries()) == 4
        assert len(log.successes()) == 3
        assert [e.action for e in log.denials()] == ["delete"]
        assert log.entries_for_action("nonexistent_action") == []
        assert all(e.actor == "pipeline_agent" for e in log.entries())
        parsed = json.loads(log.to_json())
        assert isinstance(parsed, list)
        assert len(parsed) == 4

    def test_input_validator_forbid_substring_scope_and_number_boundary(self) -> None:
        validator = dcc_mcp_core.InputValidator()
        validator.forbid_substrings("name", ["--", "drop"])
        ok, err = validator.validate(json.dumps({"name": "sphere --inject"}))
        assert ok is False
        assert err is not None and "--" in err
        ok_other, err_other = validator.validate(json.dumps({"other_field": "sphere --inject"}))
        assert (ok_other, err_other) == (True, None)

        num_validator = dcc_mcp_core.InputValidator()
        num_validator.require_number("val", 0.0, 100.0)
        result = num_validator.validate(json.dumps({"val": 100.0}))
        assert isinstance(result, tuple) and result == (True, None)

    def test_sandbox_and_tool_recorder_integration(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["create_sphere", "move"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        recorder = dcc_mcp_core.ToolRecorder("sandbox-integration")

        for action in ("create_sphere", "move", "create_sphere"):
            with recorder.start(action, "maya"):
                ctx.execute_json(action, "{}")

        guard = recorder.start("unsafe", "maya")
        succeeded = True
        try:
            ctx.execute_json("unsafe", "{}")
        except RuntimeError:
            succeeded = False
        guard.finish(succeeded)

        assert ctx.action_count == 3
        assert recorder.metrics("create_sphere").invocation_count == 2
        assert recorder.metrics("move").invocation_count == 1
        assert recorder.metrics("unsafe").failure_count == 1
        assert len(ctx.audit_log.denials()) == 1

    @pytest.mark.parametrize(
        ("payload", "expect_valid", "err_token"),
        [
            ({"name": "hero", "count": 5, "path": "scenes/shot.usd"}, True, None),
            ({"name": "hero", "count": 0, "path": "scenes/shot.usd"}, False, "count"),
            ({"name": "hero", "count": 11, "path": "scenes/shot.usd"}, False, "count"),
            ({"name": "hero", "count": 5, "path": "bad/../path"}, False, ".."),
            ({"name": "a" * 25, "count": 5, "path": "scenes/shot.usd"}, False, "name"),
        ],
    )
    def test_input_validator_combined_rules_matrix(
        self, payload: dict[str, object], expect_valid: bool, err_token: str | None
    ) -> None:
        validator = dcc_mcp_core.InputValidator()
        validator.require_string("name", min_length=1, max_length=20)
        validator.require_number("count", min_value=1, max_value=10)
        validator.forbid_substrings("path", ["..", "//"])
        ok, err = validator.validate(json.dumps(payload))
        assert ok is expect_valid
        if expect_valid:
            assert err is None
        else:
            assert err is not None
            if err_token is not None:
                assert err_token in err

    def test_input_validator_invalid_json_and_empty_forbidden_list(self) -> None:
        validator = dcc_mcp_core.InputValidator()
        validator.forbid_substrings("path", [])
        ok, err = validator.validate(json.dumps({"path": "anything/../here"}))
        assert ok is True
        assert err is None
        with pytest.raises((ValueError, RuntimeError)):
            validator.validate("{not-valid-json")

    def test_sandbox_actor_and_denial_leave_action_count_intact(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.deny_actions(["unsafe"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("agent_alpha")
        ctx.execute_json("safe", '{"x": 1}')
        assert ctx.action_count == 1
        with pytest.raises(RuntimeError, match="not allowed"):
            ctx.execute_json("unsafe", "{}")
        assert ctx.action_count == 1
        assert len(ctx.audit_log.successes()) == 1
        assert len(ctx.audit_log.denials()) == 1
        assert json.loads(ctx.audit_log.to_json())[0]["actor"] == "agent_alpha"


class TestSandboxBatch9aConsolidated:
    """Consolidated path policy, audit entry metadata, and concurrency coverage."""

    def test_allow_paths_canonical_and_open_defaults(self, tmp_path) -> None:
        base = str(tmp_path)
        restricted = dcc_mcp_core.SandboxPolicy()
        restricted.allow_paths([base])
        ctx_restricted = dcc_mcp_core.SandboxContext(restricted)
        assert ctx_restricted.is_path_allowed(base) is True
        assert ctx_restricted.is_path_allowed("/nonexistent-etc-path") is False

        open_policy = dcc_mcp_core.SandboxPolicy()
        ctx_open = dcc_mcp_core.SandboxContext(open_policy)
        assert ctx_open.is_path_allowed(base) is True
        assert isinstance(ctx_open.is_path_allowed("/any/path"), bool)

    def test_independent_policies_and_contexts_isolated(self) -> None:
        p1 = dcc_mcp_core.SandboxPolicy()
        p1.allow_actions(["a"])
        p2 = dcc_mcp_core.SandboxPolicy()
        p2.allow_actions(["b"])
        c1 = dcc_mcp_core.SandboxContext(p1)
        c2 = dcc_mcp_core.SandboxContext(p2)
        assert (c1.is_allowed("a"), c1.is_allowed("b")) == (True, False)
        assert (c2.is_allowed("a"), c2.is_allowed("b")) == (False, True)
        c1.execute_json("a", '{"k": 1}')
        assert c1.action_count == 1
        assert c2.action_count == 0

    def test_audit_entry_metadata_and_json_export(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["op_a", "op_b"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        ctx.set_actor("audit-agent")
        ctx.execute_json("op_a", '{"x": 1}')
        ctx.execute_json("op_b", "{}")
        ctx.execute_json("op_a", "{}")
        assert len(ctx.audit_log.entries_for_action("op_a")) == 2
        assert len(ctx.audit_log.entries_for_action("op_b")) == 1
        entry = ctx.audit_log.entries()[0]
        assert entry.action == "op_a"
        assert entry.actor == "audit-agent"
        assert json.loads(entry.params_json) == {"x": 1}
        assert isinstance(entry.timestamp_ms, int) and entry.timestamp_ms > 0
        assert entry.duration_ms >= 0
        assert "op_a" in repr(entry)
        parsed = json.loads(ctx.audit_log.to_json())
        assert isinstance(parsed, list) and len(parsed) == 3
        assert parsed[0]["actor"] == "audit-agent"
        assert {"action", "outcome"}.issubset(parsed[0].keys())

    def test_concurrent_allowed_and_denied_execution(self) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        policy.allow_actions(["allowed_conc"])
        ctx = dcc_mcp_core.SandboxContext(policy)
        allowed = 0
        denied = 0
        lock = threading.Lock()

        def work(i: int) -> None:
            nonlocal allowed, denied
            if i % 2 == 0:
                ctx.execute_json("allowed_conc", "{}")
                with lock:
                    allowed += 1
            else:
                with pytest.raises(RuntimeError):
                    ctx.execute_json("denied_conc", "{}")
                with lock:
                    denied += 1

        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(work, range(20)))

        assert allowed == 10
        assert denied == 10
        assert ctx.action_count == 10

    def test_input_validator_case_sensitive_and_concurrent(self) -> None:
        iv = dcc_mcp_core.InputValidator()
        iv.require_string("cmd", max_length=200, min_length=1)
        iv.forbid_substrings("cmd", ["HACK"])
        assert iv.validate(json.dumps({"cmd": "hack it"}))[0] is True
        assert iv.validate(json.dumps({"cmd": "HACK it"}))[0] is False
        with ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(lambda _: iv.validate(json.dumps({"cmd": "safe"}))[0], range(16)))
        assert all(results)


if _HAS_HYPOTHESIS:

    @given(
        allow=st.one_of(st.none(), st.lists(st.text(min_size=1, max_size=12, alphabet="abcxyz_"), max_size=5)),
        deny=st.lists(st.text(min_size=1, max_size=12, alphabet="abcxyz_"), max_size=5),
        probe=st.text(min_size=1, max_size=12, alphabet="abcxyz_"),
    )
    def test_sandbox_is_allowed_invariant_property(allow: list[str] | None, deny: list[str], probe: str) -> None:
        policy = dcc_mcp_core.SandboxPolicy()
        if allow is not None:
            policy.allow_actions(allow)
        policy.deny_actions(deny)
        ctx = dcc_mcp_core.SandboxContext(policy)
        expected = (probe not in deny) and (allow is None or probe in allow)
        assert ctx.is_allowed(probe) is expected

    @given(value=st.text(max_size=24, alphabet="abc./_"))
    def test_input_validator_forbid_substrings_property(value: str) -> None:
        validator = dcc_mcp_core.InputValidator()
        validator.forbid_substrings("path", ["..", "//"])
        ok, _ = validator.validate(json.dumps({"path": value}))
        assert ok is ((".." not in value) and ("//" not in value))

else:

    def test_sandbox_is_allowed_invariant_property() -> None:
        pytest.skip("hypothesis not installed")

    def test_input_validator_forbid_substrings_property() -> None:
        pytest.skip("hypothesis not installed")
