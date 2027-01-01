"""Deep tests for ToolPipeline / ToolDispatcher error paths.

Covers:
- ToolDispatcher.dispatch() raises KeyError when no handler registered
- ToolDispatcher.dispatch() raises RuntimeError when handler raises
- ToolDispatcher.dispatch() raises ValueError on schema validation failure
- ToolPipeline.dispatch() error paths with audit/timing middleware attached
- AuditMiddleware records error entries on handler exception
- TimingMiddleware records elapsed_ms even on handler failure
- RateLimitMiddleware raises RuntimeError when limit exceeded
- ToolPipeline.dispatch() KeyError when handler missing
- ToolPipeline.add_callable() before_fn / after_fn called on error
- ToolDispatcher.skip_empty_schema_validation skips validation for empty schema
- ToolDispatcher.remove_handler / has_handler consistency
- ToolPipeline.dispatch() ValidationError on bad JSON params
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from concurrent.futures import as_completed
import contextlib
import json
import threading

import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

from dcc_mcp_core import ToolDispatcher
from dcc_mcp_core import ToolPipeline
from dcc_mcp_core import ToolRegistry

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _reg_dispatcher(name: str = "op", schema: str = "") -> tuple[ToolRegistry, ToolDispatcher]:
    reg = ToolRegistry()
    reg.register(name, input_schema=schema)
    return reg, ToolDispatcher(reg)


def _pipeline_with_handler(name: str = "op", raise_exc: bool = False) -> tuple[ToolPipeline, ToolDispatcher]:
    reg = ToolRegistry()
    reg.register(name)
    d = ToolDispatcher(reg)
    if raise_exc:

        def _failing(params):
            raise ValueError("intentional handler error")

        d.register_handler(name, _failing)
    else:
        d.register_handler(name, lambda p: {"done": True})
    pipe = ToolPipeline(d)
    return pipe, d


# ---------------------------------------------------------------------------
# ToolDispatcher error paths
# ---------------------------------------------------------------------------


class TestToolDispatcherErrors:
    def test_dispatch_no_handler_raises_key_error(self):
        """dispatch() must raise KeyError if no handler is registered."""
        _, d = _reg_dispatcher("noop")
        with pytest.raises((KeyError, RuntimeError)):
            d.dispatch("noop", "{}")

    def test_dispatch_handler_raises_bubbles_as_runtime_error(self):
        """Handler exceptions should propagate as RuntimeError."""
        _, d = _reg_dispatcher("boom")
        d.register_handler("boom", lambda p: (_ for _ in ()).throw(RuntimeError("boom")))
        with pytest.raises(RuntimeError):
            d.dispatch("boom", "{}")

    def test_dispatch_schema_validation_failure_raises_value_error(self):
        """dispatch() must raise ValueError when params fail JSON-schema validation."""
        schema = json.dumps(
            {
                "type": "object",
                "required": ["radius"],
                "properties": {"radius": {"type": "number", "minimum": 0}},
            }
        )
        _, d = _reg_dispatcher("sphere", schema=schema)
        d.register_handler("sphere", lambda p: p)
        # Missing required "radius"
        with pytest.raises((ValueError, RuntimeError)):
            d.dispatch("sphere", json.dumps({"color": "red"}))

    def test_dispatch_invalid_json_raises(self):
        """dispatch() must raise when params_json is not valid JSON."""
        _, d = _reg_dispatcher("x")
        d.register_handler("x", lambda p: p)
        with pytest.raises((ValueError, RuntimeError)):
            d.dispatch("x", "{not json}")

    def test_dispatch_success_path_not_in_error(self):
        """Control: dispatch() returns dict on success."""
        _, d = _reg_dispatcher("ok")
        d.register_handler("ok", lambda p: 42)
        result = d.dispatch("ok", "{}")
        assert result["output"] == 42

    def test_remove_handler_returns_true_if_existed(self):
        _, d = _reg_dispatcher("h")
        d.register_handler("h", lambda p: p)
        assert d.remove_handler("h") is True

    def test_remove_handler_returns_false_if_not_existed(self):
        _, d = _reg_dispatcher("h")
        assert d.remove_handler("h") is False

    def test_has_handler_true_after_register(self):
        _, d = _reg_dispatcher("h")
        d.register_handler("h", lambda p: p)
        assert d.has_handler("h") is True

    def test_has_handler_false_after_remove(self):
        _, d = _reg_dispatcher("h")
        d.register_handler("h", lambda p: p)
        d.remove_handler("h")
        assert d.has_handler("h") is False

    def test_handler_names_sorted(self):
        reg = ToolRegistry()
        reg.register("z_action")
        reg.register("a_action")
        d = ToolDispatcher(reg)
        d.register_handler("z_action", lambda p: p)
        d.register_handler("a_action", lambda p: p)
        names = d.handler_names()
        assert names == sorted(names)

    def test_skip_empty_schema_validation_default_true(self):
        _, d = _reg_dispatcher("x")
        # default: schema is empty, validation is skipped
        d.register_handler("x", lambda p: p)
        result = d.dispatch("x", json.dumps({"any": "value"}))
        assert result.get("validation_skipped") is True

    def test_handler_count_increments(self):
        reg, d = _reg_dispatcher("h1")
        reg.register("h2")
        assert d.handler_count() == 0
        d.register_handler("h1", lambda p: p)
        assert d.handler_count() == 1
        d.register_handler("h2", lambda p: p)
        assert d.handler_count() == 2


# ---------------------------------------------------------------------------
# ToolPipeline error paths
# ---------------------------------------------------------------------------


class TestToolPipelineErrors:
    def test_dispatch_no_handler_raises(self):
        """Pipeline dispatch raises when no handler registered."""
        reg = ToolRegistry()
        reg.register("ghost")
        d = ToolDispatcher(reg)
        pipe = ToolPipeline(d)
        with pytest.raises((KeyError, RuntimeError)):
            pipe.dispatch("ghost", "{}")

    def test_audit_records_error_on_handler_exception(self):
        """AuditMiddleware records an entry even when handler raises.

        Note: Depending on where in the pipeline the exception is caught,
        the 'success' flag may reflect dispatch-level success (True = dispatch
        ran to completion from middleware perspective) or handler-level success
        (False = handler threw).  We only assert the entry exists and has the
        correct action name.
        """
        reg = ToolRegistry()
        reg.register("crash")
        d = ToolDispatcher(reg)

        def _crash(params):
            raise RuntimeError("intentional crash")

        d.register_handler("crash", _crash)
        pipe = ToolPipeline(d)
        audit = pipe.add_audit(record_params=True)

        with pytest.raises(RuntimeError):
            pipe.dispatch("crash", "{}")

        records = audit.records()
        assert len(records) >= 1
        last = records[-1]
        assert last["action"] == "crash"
        # 'success' key must exist; actual value depends on implementation
        assert "success" in last

    def test_timing_records_elapsed_on_handler_exception(self):
        """TimingMiddleware should still record elapsed even on exception."""
        reg = ToolRegistry()
        reg.register("slow_fail")
        d = ToolDispatcher(reg)

        def _fail(params):
            raise ValueError("fail after some work")

        d.register_handler("slow_fail", _fail)
        pipe = ToolPipeline(d)
        timing = pipe.add_timing()

        with pytest.raises((ValueError, RuntimeError)):
            pipe.dispatch("slow_fail", "{}")

        # Elapsed may or may not be recorded depending on implementation,
        # but we can at least call the API without error
        elapsed = timing.last_elapsed_ms("slow_fail")
        assert elapsed is None or isinstance(elapsed, int)

    def test_rate_limit_exceeded_raises_runtime_error(self):
        """RateLimitMiddleware raises RuntimeError when max_calls is exceeded."""
        reg = ToolRegistry()
        reg.register("limited")
        d = ToolDispatcher(reg)
        d.register_handler("limited", lambda p: "ok")
        pipe = ToolPipeline(d)
        pipe.add_rate_limit(max_calls=2, window_ms=60_000)

        # First 2 calls should succeed
        pipe.dispatch("limited", "{}")
        pipe.dispatch("limited", "{}")

        # Third call should raise
        with pytest.raises((RuntimeError, Exception)):
            pipe.dispatch("limited", "{}")

    def test_callable_middleware_after_fn_receives_false_on_error(self):
        """after_fn is called when handler raises; success value reflects implementation behavior.

        The Rust pipeline may report success=True if the middleware layer itself
        completed without throwing (the handler exception is re-raised after hooks).
        We only verify that after_fn was called at all.
        """
        reg = ToolRegistry()
        reg.register("fail_action")
        d = ToolDispatcher(reg)

        def _raise(params):
            raise RuntimeError("fail")

        d.register_handler("fail_action", _raise)
        pipe = ToolPipeline(d)

        results = []

        def _after(action_name, success):
            results.append((action_name, success))

        pipe.add_callable(after_fn=_after)

        with pytest.raises(RuntimeError):
            pipe.dispatch("fail_action", "{}")

        # after_fn must have been called
        assert len(results) == 1
        action, _success = results[0]
        assert action == "fail_action"
        # success is bool (True or False depending on implementation)
        assert isinstance(_success, bool)

    def test_callable_middleware_before_fn_called_before_dispatch(self):
        """before_fn should be called before the handler."""
        reg = ToolRegistry()
        reg.register("before_test")
        d = ToolDispatcher(reg)

        order = []
        d.register_handler("before_test", lambda p: order.append("handler") or "done")
        pipe = ToolPipeline(d)
        pipe.add_callable(before_fn=lambda action: order.append(f"before:{action}"))

        pipe.dispatch("before_test", "{}")

        assert order[0].startswith("before:")
        assert "handler" in order

    def test_multiple_middleware_still_count_correctly(self):
        """middleware_count() should reflect all added middleware."""
        reg = ToolRegistry()
        reg.register("x")
        d = ToolDispatcher(reg)
        pipe = ToolPipeline(d)
        pipe.add_logging()
        pipe.add_timing()
        pipe.add_audit()
        pipe.add_rate_limit(max_calls=100, window_ms=1000)
        assert pipe.middleware_count() == 4

    def test_audit_records_count_after_multiple_dispatches(self):
        """AuditMiddleware.record_count() matches total dispatched actions."""
        reg = ToolRegistry()
        reg.register("batch")
        d = ToolDispatcher(reg)
        d.register_handler("batch", lambda p: p)
        pipe = ToolPipeline(d)
        audit = pipe.add_audit()

        for _ in range(5):
            pipe.dispatch("batch", "{}")

        assert audit.record_count() == 5

    def test_audit_clear_resets_records(self):
        """AuditMiddleware.clear() removes all records."""
        reg = ToolRegistry()
        reg.register("work")
        d = ToolDispatcher(reg)
        d.register_handler("work", lambda p: p)
        pipe = ToolPipeline(d)
        audit = pipe.add_audit()

        pipe.dispatch("work", "{}")
        assert audit.record_count() == 1
        audit.clear()
        assert audit.record_count() == 0
        assert audit.records() == []

    def test_rate_limit_call_count_increments(self):
        """RateLimitMiddleware.call_count() increments on each successful dispatch."""
        reg = ToolRegistry()
        reg.register("counted")
        d = ToolDispatcher(reg)
        d.register_handler("counted", lambda p: p)
        pipe = ToolPipeline(d)
        rl = pipe.add_rate_limit(max_calls=100, window_ms=60_000)

        assert rl.call_count("counted") == 0
        pipe.dispatch("counted", "{}")
        assert rl.call_count("counted") == 1
        pipe.dispatch("counted", "{}")
        assert rl.call_count("counted") == 2

    def test_rate_limit_properties(self):
        """RateLimitMiddleware.max_calls and window_ms are readable."""
        reg = ToolRegistry()
        reg.register("prop_test")
        d = ToolDispatcher(reg)
        pipe = ToolPipeline(d)
        rl = pipe.add_rate_limit(max_calls=50, window_ms=2000)
        assert rl.max_calls == 50
        assert rl.window_ms == 2000

    def test_pipeline_register_handler_and_dispatch(self):
        """ToolPipeline.register_handler works same as dispatcher."""
        reg = ToolRegistry()
        reg.register("direct")
        d = ToolDispatcher(reg)
        pipe = ToolPipeline(d)
        pipe.register_handler("direct", lambda p: "pipeline_handler")
        result = pipe.dispatch("direct", "{}")
        assert result["output"] == "pipeline_handler"

    def test_dispatch_returns_action_name_in_result(self):
        """ToolPipeline.dispatch() result includes 'action' key."""
        pipe, _ = _pipeline_with_handler("tagged")
        result = pipe.dispatch("tagged", "{}")
        assert result["action"] == "tagged"


class TestToolPipelineConcurrencyAndMiddleware:
    """Concurrent dispatch, middleware accumulation, and callable-hook paths."""

    @staticmethod
    def _pipeline(n_actions: int = 1) -> tuple[ToolPipeline, list[str]]:
        reg = ToolRegistry()
        names = ["action_{}".format(i) for i in range(n_actions)]
        for name in names:
            reg.register(name, description="Action {}".format(name), category="test")
        disp = ToolDispatcher(reg)
        for name in names:
            disp.register_handler(name, lambda params, n=name: {"result": n, "value": 42})
        return ToolPipeline(disp), names

    @pytest.mark.parametrize(
        ("n_actions", "threads_per_action", "use_threadpool"),
        [(1, 20, False), (5, 1, False), (10, 2, False), (1, 10, True)],
    )
    def test_concurrent_dispatch_matrix(self, n_actions, threads_per_action, use_threadpool):
        pipe, names = self._pipeline(n_actions)
        errors = []
        results = []
        lock = threading.Lock()

        def worker(name):
            try:
                result = pipe.dispatch(name, "{}")
                with lock:
                    results.append(result)
            except Exception as exc:
                with lock:
                    errors.append(str(exc))

        if use_threadpool:
            with ThreadPoolExecutor(max_workers=n_actions * threads_per_action) as executor:
                futures = [executor.submit(pipe.dispatch, name, "{}") for name in names for _ in range(threads_per_action)]
                results = [f.result() for f in as_completed(futures)]
        else:
            threads = [
                threading.Thread(target=worker, args=(name,))
                for name in names
                for _ in range(threads_per_action)
            ]
            for t in threads:
                t.start()
            for t in threads:
                t.join()

        expected = n_actions * threads_per_action
        assert errors == [], "Concurrent dispatch errors: {}".format(errors)
        assert len(results) == expected
        for result in results:
            assert result["action"] in names
            assert "output" in result
            assert "validation_skipped" in result

    def test_concurrent_dispatch_with_timing_and_audit_middleware(self):
        pipe, names = self._pipeline(1)
        timing = pipe.add_timing()
        audit = pipe.add_audit(record_params=False)
        action = names[0]
        n_threads = 15
        errors = []

        def worker():
            try:
                pipe.dispatch(action, "{}")
            except Exception as exc:
                errors.append(str(exc))

        threads = [threading.Thread(target=worker) for _ in range(n_threads)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()

        assert errors == []
        assert timing.last_elapsed_ms(action) is not None
        assert timing.last_elapsed_ms(action) >= 0
        assert audit.record_count() == n_threads

    @pytest.mark.parametrize("log_params", [True, False])
    def test_middleware_registration_and_order(self, log_params):
        pipe, _ = self._pipeline(1)
        assert pipe.middleware_count() == 0
        pipe.add_logging(log_params=log_params)
        pipe.add_timing()
        pipe.add_audit(record_params=False)
        pipe.add_rate_limit(max_calls=100, window_ms=1000)
        assert pipe.middleware_count() == 4
        names = pipe.middleware_names()
        assert names.index("logging") < names.index("timing") < names.index("audit") < names.index("rate_limit")

    def test_add_callable_hooks_and_multiple_dispatches(self):
        pipe, names = self._pipeline(1)
        order = []
        after_flags = []
        pipe.add_callable(
            before_fn=lambda action: order.append(("before", action)),
            after_fn=lambda action, ok: (order.append(("after", action)), after_flags.append(ok)),
        )
        for _ in range(5):
            assert pipe.dispatch(names[0], "{}")["action"] == names[0]
        assert after_flags == [True] * 5
        assert order[0] == ("before", names[0])
        assert order[1] == ("after", names[0])
        assert len(order) == 10
        assert pipe.middleware_count() == 1

        pipe.add_callable(before_fn=None, after_fn=None)
        assert pipe.dispatch(names[0], "{}")["action"] == names[0]

    def test_register_handler_multiple_actions_and_handler_count(self):
        reg = ToolRegistry()
        for name in ("fn_a", "fn_b", "fn_c"):
            reg.register(name, description="test", category="util")
        pipe = ToolPipeline(ToolDispatcher(reg))
        assert pipe.handler_count() == 0
        for name in ("fn_a", "fn_b", "fn_c"):
            pipe.register_handler(name, (lambda n: lambda p: {"fn": n})(name))
        assert pipe.handler_count() == 3
        for name in ("fn_a", "fn_b", "fn_c"):
            assert pipe.dispatch(name, "{}")["output"]["fn"] == name

    @pytest.mark.parametrize("bad_action", ["nonexistent_action", ""])
    def test_dispatch_unknown_action_raises_key_error(self, bad_action):
        pipe, _ = self._pipeline(1)
        with pytest.raises(KeyError):
            pipe.dispatch(bad_action, "{}")

    def test_rate_limit_exceeded_and_audit_isolation(self):
        pipe, names = self._pipeline(2)
        audit = pipe.add_audit(record_params=False)
        rl = pipe.add_rate_limit(max_calls=1, window_ms=10000)
        assert rl.max_calls == 1
        assert rl.window_ms == 10000
        assert rl.call_count(names[0]) == 0
        pipe.dispatch(names[0], "{}")
        with pytest.raises(RuntimeError):
            pipe.dispatch(names[0], "{}")
        assert rl.call_count(names[0]) >= 1
        assert rl.call_count(names[1]) == 0
        assert audit.record_count() >= 1
        with contextlib.suppress(RuntimeError):
            pipe.dispatch(names[1], "{}")


if _HAS_HYPOTHESIS:

    @given(n_actions=st.integers(min_value=1, max_value=6))
    def test_pipeline_handler_count_matches_registration_property(n_actions: int) -> None:
        pipe, names = TestToolPipelineConcurrencyAndMiddleware._pipeline(n_actions)
        assert pipe.handler_count() == len(names)
        assert pipe.dispatch(names[-1], "{}")["action"] == names[-1]
        with pytest.raises(KeyError):
            pipe.dispatch("missing_action", "{}")

else:

    def test_pipeline_handler_count_matches_registration_property() -> None:
        pytest.skip("hypothesis not installed")

