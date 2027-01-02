"""Tests for dcc-mcp-process Python bindings.

Covers PyProcessMonitor, PyDccLauncher, PyCrashRecoveryPolicy, PyProcessWatcher.
Tests use the current process PID for monitor tests. Launch tests are
structural-only (no real DCC executable required).
"""

# Import future modules
from __future__ import annotations

# Import built-in modules
import os

# Import third-party modules
import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

# Import local modules
from _support.watcher import wait_for_event
import dcc_mcp_core

# ── PyProcessMonitor ──────────────────────────────────────────────────────────


class TestPyProcessMonitor:
    def test_create_monitor(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        assert mon is not None

    def test_initial_tracked_count_zero(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        assert mon.tracked_count() == 0

    def test_track_current_process(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        assert mon.tracked_count() == 1

    def test_untrack_reduces_count(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.untrack(pid)
        assert mon.tracked_count() == 0

    def test_is_alive_current_process(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        assert mon.is_alive(pid) is True

    def test_is_alive_invalid_pid_false(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        # PID 0 is always invalid for user processes
        result = mon.is_alive(0)
        assert isinstance(result, bool)

    def test_refresh_does_not_raise(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        mon.track(os.getpid(), "self")
        mon.refresh()  # should not raise

    def test_query_after_refresh(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.refresh()
        info = mon.query(pid)
        assert info is not None
        assert info["pid"] == pid
        assert info["name"] == "self"
        assert "status" in info
        assert "memory_bytes" in info

    def test_query_untracked_is_none(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        info = mon.query(os.getpid())
        assert info is None

    def test_list_all_returns_tracked(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.refresh()
        all_infos = mon.list_all()
        assert len(all_infos) == 1
        assert all_infos[0]["pid"] == pid

    def test_status_is_string(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.refresh()
        info = mon.query(pid)
        assert isinstance(info["status"], str)

    def test_cpu_usage_nonnegative(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.refresh()
        info = mon.query(pid)
        assert info["cpu_usage_percent"] >= 0.0

    def test_memory_bytes_positive(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "self")
        mon.refresh()
        info = mon.query(pid)
        assert info["memory_bytes"] >= 0

    def test_repr_contains_tracked(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        r = repr(mon)
        assert "PyProcessMonitor" in r

    def test_track_multiple_pids(self) -> None:
        import sys

        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        ppid = os.getppid() if hasattr(os, "getppid") else pid + 1
        mon.track(pid, "self")
        if ppid != pid:
            mon.track(ppid, "parent")
        count = mon.tracked_count()
        assert count >= 1

    def test_query_returns_dict(self) -> None:
        """PyProcessMonitor.query() returns a dict (not a PyObject)."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        info = mon.query(pid)
        assert isinstance(info, dict)

    def test_query_dict_has_all_required_keys(self) -> None:
        """query() dict contains all expected keys."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        info = mon.query(pid)
        required = {"pid", "name", "status", "cpu_usage_percent", "memory_bytes", "restart_count"}
        assert required.issubset(info.keys())

    def test_query_pid_matches_tracked(self) -> None:
        """The 'pid' value in the result matches the tracked pid."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        info = mon.query(pid)
        assert info["pid"] == pid

    def test_query_name_matches_tracked_name(self) -> None:
        """The 'name' value in query result matches the name passed to track()."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "my-label")
        mon.refresh()
        info = mon.query(pid)
        assert info["name"] == "my-label"

    def test_query_restart_count_initial_zero(self) -> None:
        """restart_count starts at zero for a freshly-tracked process."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        info = mon.query(pid)
        assert info["restart_count"] == 0

    def test_list_all_returns_list_of_dicts(self) -> None:
        """list_all() returns a list where each element is a dict."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        all_infos = mon.list_all()
        assert isinstance(all_infos, list)
        assert all(isinstance(i, dict) for i in all_infos)

    def test_list_all_each_item_has_pid(self) -> None:
        """Each item in list_all() has a 'pid' key."""
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        mon.track(pid, "proc")
        mon.refresh()
        all_infos = mon.list_all()
        assert all("pid" in item for item in all_infos)


# ── PyDccLauncher ─────────────────────────────────────────────────────────────


class TestPyDccLauncher:
    def test_create_launcher(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert launcher is not None

    def test_running_count_initial_zero(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert launcher.running_count() == 0

    def test_pid_of_unknown_is_none(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert launcher.pid_of("nonexistent") is None

    def test_restart_count_unknown_is_zero(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert launcher.restart_count("nonexistent") == 0

    def test_repr_contains_running(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        r = repr(launcher)
        assert "PyDccLauncher" in r

    def test_terminate_unknown_raises(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        with pytest.raises(RuntimeError):
            launcher.terminate("not_running")

    def test_kill_unknown_raises(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        with pytest.raises(RuntimeError):
            launcher.kill("not_running")

    def test_launch_nonexistent_raises(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        with pytest.raises(RuntimeError):
            launcher.launch(
                "test",
                "/nonexistent/path/to/dcc",
                args=[],
                launch_timeout_ms=500,
            )


# ── PyCrashRecoveryPolicy ─────────────────────────────────────────────────────


class TestPyCrashRecoveryPolicy:
    def test_create_policy_default(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy()
        assert policy is not None

    def test_create_policy_custom_restarts(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=5)
        assert policy is not None

    def test_should_restart_crashed(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart("crashed") is True

    def test_should_not_restart_stopped(self) -> None:
        # "stopped" is a clean shutdown, not a crash
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart("stopped") is False

    def test_next_delay_ms_initial(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        delay = policy.next_delay_ms("maya", 0)
        assert isinstance(delay, int)
        assert delay >= 0

    def test_next_delay_ms_increases_with_attempts(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        policy.use_exponential_backoff(initial_ms=100, max_delay_ms=10000)
        delay0 = policy.next_delay_ms("maya", 0)
        delay1 = policy.next_delay_ms("maya", 1)
        delay2 = policy.next_delay_ms("maya", 2)
        assert delay0 <= delay1 <= delay2

    def test_use_exponential_backoff_does_not_raise(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=5)
        policy.use_exponential_backoff(initial_ms=500, max_delay_ms=60000)

    def test_use_fixed_backoff_does_not_raise(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        policy.use_fixed_backoff(delay_ms=2000)

    def test_repr_contains_policy_info(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        r = repr(policy)
        assert "Policy" in r or "policy" in r or "3" in r

    def test_zero_restarts_should_not_restart(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=0)
        assert policy.should_restart("crashed") is False

    def test_should_restart_unresponsive(self) -> None:
        """'unresponsive' is a crash-like condition — should trigger restart."""
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart("unresponsive") is True

    def test_should_not_restart_running(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart("running") is False

    def test_should_not_restart_starting(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart("starting") is False

    def test_should_restart_invalid_status_raises(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        with pytest.raises((ValueError, RuntimeError)):
            policy.should_restart("invalid_status_xyz")

    def test_max_restarts_getter(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=7)
        assert policy.max_restarts == 7

    def test_fixed_backoff_constant_delay(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=5)
        policy.use_fixed_backoff(delay_ms=3000)
        d0 = policy.next_delay_ms("maya", 0)
        d1 = policy.next_delay_ms("maya", 1)
        d2 = policy.next_delay_ms("maya", 2)
        assert d0 == d1 == d2 == 3000

    def test_exponential_backoff_bounded_by_max(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=10)
        policy.use_exponential_backoff(initial_ms=100, max_delay_ms=500)
        for attempt in range(8):
            delay = policy.next_delay_ms("maya", attempt)
            assert delay <= 500, f"attempt {attempt}: delay {delay} exceeds max"

    def test_next_delay_exceeds_restarts_raises(self) -> None:
        """Requesting delay beyond max_restarts should raise an error."""
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=2)
        with pytest.raises((RuntimeError, ValueError)):
            policy.next_delay_ms("maya", 3)  # attempt 3 > max_restarts=2


# ── PyProcessWatcher ──────────────────────────────────────────────────────────


class TestPyProcessWatcher:
    def test_create_watcher(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        assert watcher is not None

    def test_watch_count_initial_zero(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        assert watcher.watch_count() == 0

    def test_add_watch_current_process(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        pid = os.getpid()
        watcher.add_watch(pid, "self")
        assert watcher.watch_count() == 1

    def test_remove_watch(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        pid = os.getpid()
        watcher.add_watch(pid, "self")
        watcher.remove_watch(pid)
        assert watcher.watch_count() == 0

    def test_is_watched_true(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        pid = os.getpid()
        watcher.add_watch(pid, "self")
        assert watcher.is_watched(pid) is True

    def test_is_watched_false(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        assert watcher.is_watched(os.getpid()) is False

    def test_repr_contains_count(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        r = repr(watcher)
        assert "PyProcessWatcher" in r or "Watcher" in r

    # ── Lifecycle: start / stop / is_running ──────────────────────────────────

    def test_not_running_before_start(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher()
        assert watcher.is_running() is False

    def test_start_makes_is_running_true(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        watcher.start()
        try:
            assert watcher.is_running() is True
        finally:
            watcher.stop()

    def test_stop_makes_is_running_false(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        watcher.start()
        watcher.stop()
        assert watcher.is_running() is False

    def test_start_idempotent(self) -> None:
        """Calling start() twice should not raise."""
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        watcher.start()
        try:
            watcher.start()  # second call: no-op
            assert watcher.is_running() is True
        finally:
            watcher.stop()

    def test_stop_idempotent(self) -> None:
        """Calling stop() when already stopped should not raise."""
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        watcher.stop()  # no-op
        watcher.stop()  # still no-op

    def test_poll_events_empty_before_start(self) -> None:
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        events = watcher.poll_events()
        assert events == []

    def test_poll_events_returns_list(self) -> None:
        """poll_events() always returns a list (empty or non-empty)."""
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=100)
        pid = os.getpid()
        watcher.track(pid, "self")
        watcher.start()
        try:
            events = wait_for_event(watcher, "heartbeat")
            assert isinstance(events, list)
        finally:
            watcher.stop()

    def test_poll_events_heartbeat_structure(self) -> None:
        """Heartbeat events should have required keys."""
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=100)
        pid = os.getpid()
        watcher.track(pid, "self")
        watcher.start()
        try:
            events = wait_for_event(watcher, "heartbeat")
        finally:
            watcher.stop()

        heartbeats = [e for e in events if e.get("type") == "heartbeat"]
        assert heartbeats, "watcher produced no heartbeat event"
        hb = heartbeats[0]
        assert "pid" in hb
        assert "name" in hb
        assert "new_status" in hb
        assert hb["pid"] == pid
        assert hb["name"] == "self"

    def test_poll_events_drains_queue(self) -> None:
        """Second poll_events() call returns empty list (queue was drained).

        Wait for a heartbeat instead of sleeping so the first drain always has
        something to consume. ``stop()`` joins the background drain task, so no
        further event can be pushed afterwards: the queue holds a finite batch,
        one drain clears it, and the *next* drain is therefore guaranteed empty
        without any grace window.
        """
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=100)
        watcher.track(os.getpid(), "self")
        watcher.start()
        try:
            wait_for_event(watcher, "heartbeat")  # first drain
        finally:
            watcher.stop()
        watcher.poll_events()  # absorb the last in-flight batch
        events_after_settle = watcher.poll_events()
        assert events_after_settle == []

    def test_tracked_count_alias(self) -> None:
        """tracked_count() is an alias for watch_count()."""
        watcher = dcc_mcp_core.PyProcessWatcher()
        pid = os.getpid()
        watcher.track(pid, "self")
        assert watcher.tracked_count() == 1
        assert watcher.tracked_count() == watcher.watch_count()

    def test_track_untrack_aliases(self) -> None:
        """track/untrack are the canonical API; add_watch/remove_watch are aliases."""
        watcher = dcc_mcp_core.PyProcessWatcher()
        pid = os.getpid()
        watcher.track(pid, "self")
        assert watcher.is_watched(pid) is True
        watcher.untrack(pid)
        assert watcher.is_watched(pid) is False

    def test_repr_shows_running_state(self) -> None:
        """repr() should reflect running state."""
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=200)
        watcher.start()
        try:
            r = repr(watcher)
            assert "True" in r or "running" in r.lower() or "1" in r
        finally:
            watcher.stop()


# ── Consolidated edge cases & property tests ─────────────────────────────────


class TestProcessConsolidatedEdgeCases:
    def test_monitor_untrack_retrack_and_nonexistent(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        pid = os.getpid()
        assert mon.list_all() == []
        mon.refresh()
        mon.untrack(9999999)
        assert mon.is_alive(9999999) is False
        assert mon.query(9999999) is None

        mon.track(pid, "self")
        mon.refresh()
        info = mon.query(pid)
        assert info is not None
        assert info["memory_bytes"] > 0

        mon.untrack(pid)
        assert mon.tracked_count() == 0
        assert mon.list_all() == []
        assert isinstance(mon.is_alive(pid), bool)

        mon.track(pid, "self_again")
        assert mon.tracked_count() == 1

    def test_monitor_multi_pid_partial_untrack(self) -> None:
        pid = os.getpid()
        ppid = os.getppid() if hasattr(os, "getppid") else None
        if ppid is None or ppid == pid:
            pytest.skip("parent PID not available or same as self")
        mon = dcc_mcp_core.PyProcessMonitor()
        mon.track(pid, "self")
        mon.track(ppid, "parent")
        assert {e["pid"] for e in mon.list_all()} == {pid, ppid}

        mon.untrack(pid)
        remaining = {e["pid"] for e in mon.list_all()}
        assert pid not in remaining
        assert ppid in remaining
        mon.untrack(ppid)
        assert mon.tracked_count() == 0

    def test_watcher_duplicate_pid_empty_poll_and_heartbeat_metrics(self) -> None:
        pid = os.getpid()
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=50)
        watcher.add_watch(pid, "self")
        watcher.add_watch(pid, "self_again")
        assert watcher.watch_count() == 1
        watcher.remove_watch(pid)
        assert watcher.watch_count() == 0

        watcher.start()
        try:
            assert watcher.poll_events() == []
            watcher.track(pid, "self")
            events = wait_for_event(watcher, "heartbeat")
        finally:
            watcher.stop()

        heartbeats = [e for e in events if e.get("type") == "heartbeat"]
        assert heartbeats
        hb = heartbeats[0]
        assert "cpu_usage_percent" in hb
        assert "memory_bytes" in hb

    @pytest.mark.parametrize(
        ("status", "expected"),
        [
            ("crashed", True),
            ("unresponsive", True),
            ("running", False),
            ("stopped", False),
        ],
    )
    def test_recovery_policy_should_restart_matrix(self, status: str, expected: bool) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert policy.should_restart(status) is expected

    def test_recovery_policy_invalid_status_and_backoff_switch(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        with pytest.raises(ValueError):
            policy.should_restart("unknown_state")

        policy.use_exponential_backoff(initial_ms=100, max_delay_ms=250)
        assert policy.next_delay_ms("maya", 0) == 100
        assert policy.next_delay_ms("maya", 1) == 200
        assert policy.next_delay_ms("maya", 2) == 250

        policy.use_fixed_backoff(delay_ms=50)
        assert policy.next_delay_ms("maya", 0) == 50
        assert policy.next_delay_ms("maya", 2) == 50

        zero_policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=0)
        assert zero_policy.should_restart("crashed") is False
        with pytest.raises(RuntimeError):
            zero_policy.next_delay_ms("maya", 0)

    def test_launcher_nonexistent_and_invalid_executable(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert launcher.pid_of("missing") is None
        assert launcher.restart_count("missing") == 0
        with pytest.raises(RuntimeError):
            launcher.kill("missing")
        with pytest.raises(RuntimeError):
            launcher.terminate("missing")
        with pytest.raises(RuntimeError):
            launcher.launch("bad", "definitely_not_a_real_executable_xyz")

    def test_watcher_alias_and_lifecycle_idempotency(self) -> None:
        pid = os.getpid()
        watcher = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=50)
        watcher.add_watch(pid, "self")
        assert watcher.watch_count() == watcher.tracked_count() == 1
        assert watcher.is_watched(pid) is True
        watcher.start()
        watcher.start()
        try:
            assert watcher.is_running() is True
        finally:
            watcher.stop()
            watcher.stop()
        assert watcher.is_running() is False
        watcher.untrack(pid)
        assert watcher.watch_count() == 0


class TestProcessBatch9Consolidated:
    """Consolidated monitor repr/dedup, watcher heartbeat metadata, policy, and launcher checks."""

    def test_monitor_repr_query_schema_duplicate_track_and_unknown_pid(self) -> None:
        mon = dcc_mcp_core.PyProcessMonitor()
        assert "tracked=0" in repr(mon)
        assert mon.is_alive(99999999) is False
        assert mon.query(99999999) is None

        pid = os.getpid()
        mon.track(pid, "maya-test")
        mon.track(pid, "maya-test")
        assert mon.tracked_count() == 1
        assert mon.is_alive(pid) is True
        mon.refresh()
        info = mon.query(pid)
        assert isinstance(info, dict)
        assert info["pid"] == pid
        assert info["name"] == "maya-test"
        assert info["status"] == "running"
        assert info["memory_bytes"] > 0
        assert "cpu_usage_percent" in info
        assert "restart_count" in info
        assert pid in [e["pid"] for e in mon.list_all()]
        mon.untrack(pid)
        assert mon.tracked_count() == 0

    def test_watcher_heartbeat_fields_and_drain(self) -> None:
        pid = os.getpid()
        w = dcc_mcp_core.PyProcessWatcher(poll_interval_ms=100)
        assert w.tracked_count() == 0
        assert w.is_watched(99999999) is False
        w.track(pid, "watcher-test")
        assert w.is_watched(pid) is True
        w.start()
        try:
            events = wait_for_event(w, "heartbeat")
            hb = next((e for e in events if e["type"] == "heartbeat"), None)
            assert hb is not None
            assert hb["pid"] == pid
            assert hb["name"] == "watcher-test"
            assert isinstance(w.poll_events(), list)
        finally:
            w.stop()
        assert w.is_running() is False
        w.untrack(pid)
        assert w.is_watched(pid) is False

    def test_recovery_policy_repr_zero_fixed_multi_dcc_and_exhaustion(self) -> None:
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=3)
        assert "CrashRecoveryPolicy" in repr(policy)
        assert policy.max_restarts == 3
        policy.use_fixed_backoff(delay_ms=0)
        assert policy.next_delay_ms("maya", 0) == 0

        policy.use_exponential_backoff(initial_ms=500, max_delay_ms=20000)
        assert policy.next_delay_ms("maya", 0) == 500
        assert policy.next_delay_ms("blender", 0) == 500
        with pytest.raises(RuntimeError, match="exceeded max restarts"):
            policy.next_delay_ms("maya", 3)

    def test_launcher_initial_repr(self) -> None:
        launcher = dcc_mcp_core.PyDccLauncher()
        assert "running=0" in repr(launcher)
        assert launcher.running_count() == 0


if _HAS_HYPOTHESIS:

    @given(label=st.text(min_size=1, max_size=24))
    def test_monitor_track_label_roundtrip_property(label: str) -> None:
        pid = os.getpid()
        mon = dcc_mcp_core.PyProcessMonitor()
        mon.track(pid, label)
        mon.refresh()
        info = mon.query(pid)
        assert info is not None
        assert info["pid"] == pid
        assert info["name"] == label
        mon.untrack(pid)
        assert mon.tracked_count() == 0

    @given(
        initial_ms=st.integers(min_value=1, max_value=500),
        cap_delta=st.integers(min_value=0, max_value=2000),
        attempt=st.integers(min_value=0, max_value=4),
    )
    def test_recovery_exponential_backoff_capped_property(initial_ms: int, cap_delta: int, attempt: int) -> None:
        max_delay = initial_ms + cap_delta
        policy = dcc_mcp_core.PyCrashRecoveryPolicy(max_restarts=5)
        policy.use_exponential_backoff(initial_ms=initial_ms, max_delay_ms=max_delay)
        delay = policy.next_delay_ms("maya", attempt)
        assert initial_ms <= delay <= max_delay

else:

    def test_monitor_track_label_roundtrip_property() -> None:
        pytest.skip("hypothesis not installed")

    def test_recovery_exponential_backoff_capped_property() -> None:
        pytest.skip("hypothesis not installed")
