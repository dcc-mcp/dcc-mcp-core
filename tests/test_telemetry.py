"""Tests for dcc-mcp-telemetry Python bindings.

Covers TelemetryConfig, ToolRecorder, ToolMetrics, RecordingGuard,
is_telemetry_initialized, and shutdown_telemetry.
"""

# Import future modules
from __future__ import annotations

# Import built-in modules
from concurrent.futures import ThreadPoolExecutor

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

# ── TelemetryConfig ───────────────────────────────────────────────────────────


class TestTelemetryConfig:
    def test_constructor_sets_service_name(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("my-service")
        assert cfg.service_name == "my-service"

    def test_defaults_enable_metrics(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        assert cfg.enable_metrics is True

    def test_defaults_enable_tracing(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        assert cfg.enable_tracing is True

    def test_with_noop_exporter_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_noop_exporter()
        assert returned is cfg

    def test_with_stdout_exporter_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_stdout_exporter()
        assert returned is cfg

    def test_with_json_logs_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_json_logs()
        assert returned is cfg

    def test_with_text_logs_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_text_logs()
        assert returned is cfg

    def test_with_attribute_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_attribute("dcc", "maya")
        assert returned is cfg

    def test_with_service_version_returns_self(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        returned = cfg.with_service_version("1.2.3")
        assert returned is cfg

    def test_set_enable_metrics_false(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        cfg.set_enable_metrics(False)
        assert cfg.enable_metrics is False

    def test_set_enable_tracing_false(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        cfg.set_enable_tracing(False)
        assert cfg.enable_tracing is False

    def test_repr_contains_service_name(self) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("my-service")
        assert "my-service" in repr(cfg)

    def test_chaining_fluent_api(self) -> None:
        cfg = (
            dcc_mcp_core.TelemetryConfig("chained").with_noop_exporter().with_text_logs().with_attribute("env", "test")
        )
        assert cfg.service_name == "chained"


# ── ToolRecorder ────────────────────────────────────────────────────────────


class TestToolRecorder:
    def test_create_recorder(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("test-scope")
        assert recorder is not None

    def test_metrics_none_before_first_invocation(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-a")
        assert recorder.metrics("not_yet_run") is None

    def test_start_and_finish_success(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-b")
        guard = recorder.start("create_sphere", "maya")
        guard.finish(True)
        m = recorder.metrics("create_sphere")
        assert m is not None
        assert m.invocation_count == 1
        assert m.success_count == 1
        assert m.failure_count == 0

    def test_start_and_finish_failure(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-c")
        guard = recorder.start("delete_all", "blender")
        guard.finish(False)
        m = recorder.metrics("delete_all")
        assert m is not None
        assert m.failure_count == 1
        assert m.success_count == 0

    def test_multiple_invocations_accumulate(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-d")
        for _ in range(4):
            recorder.start("render", "houdini").finish(True)
        recorder.start("render", "houdini").finish(False)
        m = recorder.metrics("render")
        assert m is not None
        assert m.invocation_count == 5
        assert m.success_count == 4
        assert m.failure_count == 1

    def test_success_rate(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-e")
        for _ in range(3):
            recorder.start("act", "maya").finish(True)
        recorder.start("act", "maya").finish(False)
        m = recorder.metrics("act")
        assert m is not None
        assert abs(m.success_rate() - 0.75) < 1e-6

    def test_all_metrics_returns_all(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-f")
        recorder.start("action1", "maya").finish(True)
        recorder.start("action2", "blender").finish(False)
        all_m = recorder.all_metrics()
        names = {m.action_name for m in all_m}
        assert "action1" in names
        assert "action2" in names

    def test_reset_clears_stats(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-g")
        recorder.start("act", "maya").finish(True)
        recorder.reset()
        assert recorder.metrics("act") is None

    def test_all_metrics_empty_initially(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-h")
        assert recorder.all_metrics() == []


# ── ToolMetrics ─────────────────────────────────────────────────────────────


class TestToolMetrics:
    def _make_metrics(self, successes: int = 3, failures: int = 1) -> dcc_mcp_core.ToolMetrics:
        recorder = dcc_mcp_core.ToolRecorder("scope-metrics")
        for _ in range(successes):
            recorder.start("act", "maya").finish(True)
        for _ in range(failures):
            recorder.start("act", "maya").finish(False)
        return recorder.metrics("act")

    def test_action_name(self) -> None:
        m = self._make_metrics()
        assert m.action_name == "act"

    def test_invocation_count(self) -> None:
        m = self._make_metrics(successes=2, failures=3)
        assert m.invocation_count == 5

    def test_success_count(self) -> None:
        m = self._make_metrics(successes=7, failures=0)
        assert m.success_count == 7

    def test_failure_count(self) -> None:
        m = self._make_metrics(successes=0, failures=5)
        assert m.failure_count == 5

    def test_avg_duration_ms_nonnegative(self) -> None:
        m = self._make_metrics()
        assert m.avg_duration_ms >= 0.0

    def test_p95_duration_ms_nonnegative(self) -> None:
        m = self._make_metrics()
        assert m.p95_duration_ms >= 0.0

    def test_p99_duration_ms_nonnegative(self) -> None:
        m = self._make_metrics()
        assert m.p99_duration_ms >= 0.0

    def test_repr_contains_action_name(self) -> None:
        m = self._make_metrics()
        assert "act" in repr(m)


# ── RecordingGuard ────────────────────────────────────────────────────────────


class TestRecordingGuard:
    def test_context_manager_success(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-guard")
        with recorder.start("ctx_action", "maya") as _guard:
            pass
        m = recorder.metrics("ctx_action")
        assert m is not None
        assert m.success_count == 1

    def test_context_manager_records_failure_on_exception(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-guard-ex")
        with pytest.raises(ValueError), recorder.start("err_action", "maya"):
            raise ValueError("boom")
        m = recorder.metrics("err_action")
        assert m is not None
        assert m.failure_count == 1

    def test_finish_success_explicit(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-guard-ok")
        guard = recorder.start("explicit_ok", "blender")
        guard.finish(True)
        assert recorder.metrics("explicit_ok").success_count == 1

    def test_repr_contains_action_name(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("scope-repr")
        guard = recorder.start("my_action", "maya")
        r = repr(guard)
        assert "my_action" in r
        guard.finish(True)


# ── Module-level functions ────────────────────────────────────────────────────


class TestTelemetryFunctions:
    def test_is_telemetry_initialized_returns_bool(self) -> None:
        result = dcc_mcp_core.is_telemetry_initialized()
        assert isinstance(result, bool)

    def test_shutdown_telemetry_safe_before_init(self) -> None:
        # Should not raise even if provider was never initialized or
        # already shut down.
        dcc_mcp_core.shutdown_telemetry()

    def test_init_then_is_initialized(self) -> None:
        """init() with noop exporter succeeds if the global tracer has not been set.

        OpenTelemetry's global dispatcher can only be set once per process.
        If a previous test already installed a provider, this test skips.
        """
        try:
            dcc_mcp_core.TelemetryConfig("test-init-once").with_noop_exporter().init()
        except RuntimeError:
            pytest.skip("Global tracer provider already installed — cannot re-init in same process")

    def test_double_init_raises_runtime_error(self) -> None:
        """Calling init() twice must raise RuntimeError on the second call."""
        if not dcc_mcp_core.is_telemetry_initialized():
            # Initialize first so the second call can fail
            try:
                dcc_mcp_core.TelemetryConfig("first-call").with_noop_exporter().init()
            except RuntimeError:
                pytest.skip("Could not install initial provider")
        # Second init always fails
        with pytest.raises(RuntimeError):
            dcc_mcp_core.TelemetryConfig("second-call").with_noop_exporter().init()

    def test_shutdown_telemetry_is_idempotent(self) -> None:
        """Calling shutdown_telemetry multiple times does not raise."""
        dcc_mcp_core.shutdown_telemetry()
        dcc_mcp_core.shutdown_telemetry()
        dcc_mcp_core.shutdown_telemetry()


# ── ToolRecorder — multi-DCC, p95/p99, and advanced metrics ────────────────


class TestToolRecorderAdvanced:
    def test_multi_action_all_metrics_length(self) -> None:
        """all_metrics returns one entry per distinct action name."""
        recorder = dcc_mcp_core.ToolRecorder("multi-scope")
        for action in ["alpha", "beta", "gamma"]:
            for _ in range(3):
                guard = recorder.start(action, "maya")
                guard.finish(True)
        metrics = recorder.all_metrics()
        assert len(metrics) == 3
        names = {m.action_name for m in metrics}
        assert names == {"alpha", "beta", "gamma"}

    def test_multi_dcc_same_action_accumulates(self) -> None:
        """Different DCC names for the same action accumulate into one metrics entry."""
        recorder = dcc_mcp_core.ToolRecorder("multi-dcc-scope")
        for dcc in ["maya", "blender", "houdini"]:
            guard = recorder.start("create_sphere", dcc)
            guard.finish(True)
        metrics = recorder.metrics("create_sphere")
        assert metrics is not None
        assert metrics.invocation_count == 3
        assert metrics.success_count == 3

    def test_p95_and_p99_nonnegative_after_many_invocations(self) -> None:
        """P95/P99 remain non-negative after 20 invocations."""
        recorder = dcc_mcp_core.ToolRecorder("percentile-scope")
        for _ in range(20):
            guard = recorder.start("render", "maya")
            guard.finish(True)
        m = recorder.metrics("render")
        assert m is not None
        assert m.p95_duration_ms >= 0
        assert m.p99_duration_ms >= 0

    def test_success_rate_all_failed(self) -> None:
        """success_rate is 0.0 when all invocations failed."""
        recorder = dcc_mcp_core.ToolRecorder("fail-scope")
        for _ in range(5):
            guard = recorder.start("op", "test")
            guard.finish(False)
        m = recorder.metrics("op")
        assert m is not None
        assert m.success_rate() == 0.0
        assert m.failure_count == 5

    def test_success_rate_all_succeeded(self) -> None:
        """success_rate is 1.0 when all invocations succeeded."""
        recorder = dcc_mcp_core.ToolRecorder("pass-scope")
        for _ in range(5):
            guard = recorder.start("op", "test")
            guard.finish(True)
        m = recorder.metrics("op")
        assert m is not None
        assert m.success_rate() == 1.0

    def test_reset_then_metrics_none(self) -> None:
        """After reset, metrics returns None for previously-recorded actions."""
        recorder = dcc_mcp_core.ToolRecorder("reset-scope")
        guard = recorder.start("act", "maya")
        guard.finish(True)
        assert recorder.metrics("act") is not None
        recorder.reset()
        assert recorder.metrics("act") is None
        assert recorder.all_metrics() == []


# ── ToolRecorder multi-thread stress ──────────────────────────────────────────


class TestToolRecorderStress:
    def test_multithread_recording_and_concurrent_reads(self) -> None:
        from concurrent.futures import ThreadPoolExecutor

        recorder = dcc_mcp_core.ToolRecorder("stress-scope")
        actions = [
            ("maya__create_sphere", "maya"),
            ("blender__export_fbx", "blender"),
            ("unreal__cook_assets", "unreal"),
        ]

        def writer(tid: int) -> int:
            for i in range(180):
                action, dcc = actions[(tid + i) % len(actions)]
                guard = recorder.start(action, dcc)
                guard.finish((tid + i) % 9 != 0)
            return 180

        def reader(_: int) -> None:
            for _ in range(40):
                all_m = recorder.all_metrics()
                for m in all_m:
                    assert m.invocation_count >= m.success_count + m.failure_count
                    assert m.p95_duration_ms <= m.p99_duration_ms
                _ = recorder.metrics("maya__create_sphere")

        with ThreadPoolExecutor(max_workers=10) as pool:
            writer_futs = [pool.submit(writer, t) for t in range(8)]
            reader_futs = [pool.submit(reader, r) for r in range(2)]
            total = sum(f.result() for f in writer_futs)
            for f in reader_futs:
                f.result()

        assert total == 1440
        all_m = recorder.all_metrics()
        assert len(all_m) == len(actions)
        assert sum(m.invocation_count for m in all_m) == 1440
        for m in all_m:
            assert m.invocation_count == m.success_count + m.failure_count
            assert 0.0 <= m.success_rate() <= 1.0
            assert 0.0 <= m.p95_duration_ms <= m.p99_duration_ms


# ── Consolidated edge cases & property tests ─────────────────────────────────


class TestTelemetryConsolidatedEdgeCases:
    @pytest.mark.parametrize(
        ("exporter", "expected_token"),
        [
            (None, "stdout"),
            ("stdout", "stdout"),
            ("noop", "noop"),
        ],
    )
    def test_telemetry_config_exporter_repr(self, exporter: str | None, expected_token: str) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        if exporter == "stdout":
            cfg = cfg.with_stdout_exporter()
        elif exporter == "noop":
            cfg = cfg.with_noop_exporter()
        assert expected_token in repr(cfg).lower()

    def test_telemetry_config_toggle_and_full_builder_chain(self) -> None:
        cfg = (
            dcc_mcp_core.TelemetryConfig("dcc-mcp")
            .with_noop_exporter()
            .with_json_logs()
            .with_attribute("env", "test")
            .with_service_version("0.1.0")
            .set_enable_metrics(False)
            .set_enable_metrics(True)
            .set_enable_metrics(False)
            .set_enable_tracing(False)
            .set_enable_tracing(True)
        )
        assert cfg.service_name == "dcc-mcp"
        assert cfg.enable_metrics is False
        assert cfg.enable_tracing is True

    def test_recording_guard_repr_transitions_and_reset_rerecord(self) -> None:
        recorder = dcc_mcp_core.ToolRecorder("guard-transition")
        guard = recorder.start("create_sphere", "houdini")
        active_repr = repr(guard).lower()
        assert "create_sphere" in active_repr
        assert "houdini" in active_repr
        assert "active" in active_repr

        guard.finish(True)
        assert "false" in repr(guard).lower()

        recorder.reset()
        assert recorder.all_metrics() == []
        recorder.start("create_sphere", "houdini").finish(False)
        metrics = recorder.metrics("create_sphere")
        assert metrics is not None
        assert metrics.invocation_count == 1
        assert metrics.failure_count == 1

    def test_recording_guard_context_manager_and_scope_isolation(self) -> None:
        rec_a = dcc_mcp_core.ToolRecorder("scope-a")
        rec_b = dcc_mcp_core.ToolRecorder("scope-b")

        with rec_a.start("op", "maya"):
            pass
        with pytest.raises(RuntimeError, match="boom"), rec_a.start("op", "maya"):
            raise RuntimeError("boom")

        assert rec_b.metrics("op") is None
        m = rec_a.metrics("op")
        assert m is not None
        assert m.invocation_count == 2
        assert m.success_count == 1
        assert m.failure_count == 1
        assert m.success_rate() == pytest.approx(0.5)
        assert m.avg_duration_ms >= 0.0
        assert m.p99_duration_ms >= m.p95_duration_ms >= 0.0


class TestTelemetryBatch7Consolidated:
    """Parametrized three-path coverage for TelemetryConfig and global telemetry lifecycle."""

    @pytest.mark.parametrize(
        "builder_method",
        [
            "with_service_version",
            "with_attribute",
            "with_noop_exporter",
            "with_stdout_exporter",
            "with_json_logs",
            "with_text_logs",
        ],
    )
    def test_builder_methods_return_config(self, builder_method: str) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        args = (
            ("1.2.3",)
            if builder_method == "with_service_version"
            else ("env", "production")
            if builder_method == "with_attribute"
            else ()
        )
        result = getattr(cfg, builder_method)(*args)
        assert isinstance(result, dcc_mcp_core.TelemetryConfig)
        assert result.service_name == "svc"
        assert "svc" in repr(result)

    @pytest.mark.parametrize(("flag", "initial"), [("enable_tracing", True), ("enable_metrics", True)])
    def test_enable_flag_toggle(self, flag: str, initial: bool) -> None:
        cfg = dcc_mcp_core.TelemetryConfig("svc")
        assert getattr(cfg, flag) is initial
        setter = getattr(cfg, "set_" + flag)
        setter(False)
        assert getattr(cfg, flag) is False
        setter(True)
        assert getattr(cfg, flag) is True

    def test_chained_builder(self) -> None:
        cfg = (
            dcc_mcp_core.TelemetryConfig("svc")
            .with_service_version("2.0.0")
            .with_attribute("region", "us-east-1")
            .with_noop_exporter()
        )
        assert isinstance(cfg, dcc_mcp_core.TelemetryConfig)
        assert cfg.service_name == "svc"

    def test_init_twice_raises_and_shutdown_cleans_up(self) -> None:
        dcc_mcp_core.shutdown_telemetry()
        assert dcc_mcp_core.is_telemetry_initialized() is False
        first = dcc_mcp_core.TelemetryConfig("svc-init").with_noop_exporter()
        first.init()
        try:
            assert dcc_mcp_core.is_telemetry_initialized() is True
            with pytest.raises(RuntimeError):
                dcc_mcp_core.TelemetryConfig("svc-dup").with_noop_exporter().init()
        finally:
            assert dcc_mcp_core.shutdown_telemetry() is None
        assert dcc_mcp_core.is_telemetry_initialized() is False
        assert dcc_mcp_core.shutdown_telemetry() is None

    @pytest.mark.parametrize("bad_args", [(), ("name", "unexpected")])
    def test_invalid_constructor_rejected(self, bad_args) -> None:
        with pytest.raises(TypeError):
            dcc_mcp_core.TelemetryConfig(*bad_args)


class TestTelemetryBatch9aConsolidated:
    """Consolidated exporter, guard lifecycle, multi-DCC, and concurrency coverage."""

    @pytest.mark.parametrize(
        ("method", "token"),
        [("with_noop_exporter", "Noop"), ("with_stdout_exporter", "Stdout")],
    )
    def test_exporter_repr_and_config_independence(self, method: str, token: str) -> None:
        cfg_a = getattr(dcc_mcp_core.TelemetryConfig("svc-a"), method)()
        cfg_b = dcc_mcp_core.TelemetryConfig("svc-b").with_noop_exporter()
        assert token in repr(cfg_a)
        assert "svc-a" in repr(cfg_a)
        assert "svc-b" in repr(cfg_b)
        assert "svc-a" not in repr(cfg_b)

    def test_recording_guard_context_manager_success_and_failure(self) -> None:
        rec = dcc_mcp_core.ToolRecorder("ctx-scope")
        with rec.start("ok_op", "maya"):
            pass
        with pytest.raises(ValueError), rec.start("fail_op", "blender"):
            raise ValueError("boom")
        ok_m = rec.metrics("ok_op")
        fail_m = rec.metrics("fail_op")
        assert ok_m is not None and ok_m.success_count == 1 and ok_m.failure_count == 0
        assert fail_m is not None and fail_m.failure_count == 1 and fail_m.success_count == 0
        assert "ok_op" in repr(ok_m) and "1" in repr(ok_m)

    def test_concurrent_recording_and_multi_dcc_metrics(self) -> None:
        rec = dcc_mcp_core.ToolRecorder("conc-scope")
        n = 20

        def work(i: int) -> None:
            dcc = "maya" if i % 2 == 0 else "blender"
            rec.start(f"action_{i % 5}", dcc).finish(i % 2 == 0)

        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(work, range(n)))

        all_m = rec.all_metrics()
        assert sum(m.invocation_count for m in all_m) == n
        for m in all_m:
            assert isinstance(m.avg_duration_ms, float)
            assert m.p99_duration_ms >= m.p95_duration_ms >= 0.0


if _HAS_HYPOTHESIS:

    @given(outcomes=st.lists(st.booleans(), min_size=1, max_size=25))
    def test_tool_recorder_counts_and_rate_property(outcomes: list[bool]) -> None:
        recorder = dcc_mcp_core.ToolRecorder("prop-scope")
        for ok in outcomes:
            recorder.start("op", "maya").finish(ok)
        metrics = recorder.metrics("op")
        assert metrics is not None
        expected_ok = sum(1 for ok in outcomes if ok)
        expected_fail = len(outcomes) - expected_ok
        assert metrics.invocation_count == len(outcomes)
        assert metrics.success_count == expected_ok
        assert metrics.failure_count == expected_fail
        assert metrics.success_rate() == pytest.approx(expected_ok / len(outcomes))

    @given(
        a_count=st.integers(min_value=1, max_value=10),
        b_count=st.integers(min_value=1, max_value=10),
    )
    def test_tool_recorder_multi_action_isolation_property(a_count: int, b_count: int) -> None:
        recorder = dcc_mcp_core.ToolRecorder("prop-multi")
        for _ in range(a_count):
            recorder.start("alpha", "maya").finish(True)
        for _ in range(b_count):
            recorder.start("beta", "blender").finish(False)
        assert recorder.metrics("alpha").invocation_count == a_count
        assert recorder.metrics("beta").invocation_count == b_count
        assert len(recorder.all_metrics()) == 2

else:

    def test_tool_recorder_counts_and_rate_property() -> None:
        pytest.skip("hypothesis not installed")

    def test_tool_recorder_multi_action_isolation_property() -> None:
        pytest.skip("hypothesis not installed")
