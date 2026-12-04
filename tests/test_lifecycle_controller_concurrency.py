"""Regression and concurrency tests for LifecycleController & ServerRuntimeController (R2-Py-20)."""

from __future__ import annotations

import threading
import time
from types import SimpleNamespace
from typing import Any
from unittest.mock import MagicMock

import pytest

from dcc_mcp_core._server.lifecycle_controller import LifecycleController
from dcc_mcp_core._server.runtime import ServerRuntimeController
from dcc_mcp_core._server.runtime import _is_stopping


def _make_fake_owner(dcc_name: str = "maya", *, gateway_port: int = 9765) -> SimpleNamespace:
    owner = SimpleNamespace(
        _dcc_name=dcc_name,
        _config=SimpleNamespace(
            gateway_port=gateway_port,
            gateway_remote_host="127.0.0.1",
            gateway_remote_port=0,
            registry_dir=None,
            instance_metadata={},
            server_version="0.0.0-test",
        ),
        _handle=None,
        _hot_reloader=None,
        _gateway_guardian=None,
        _gateway_election=None,
        _gateway_runtime_mode="embedded-fallback",
        _gateway_daemon_status={},
        _enable_gateway_failover=True,
        _host_error_capture=None,
        _execution_bridge=None,
        is_gateway=False,
        is_running=False,
        _init_telemetry=lambda: None,
        _stage_gateway_runtime_metadata=lambda: None,
        _publish_gateway_runtime_metadata=lambda: None,
        _get_execution=lambda: SimpleNamespace(prepare_start=lambda: None),
        collect_skill_search_paths=lambda: [],
    )
    return owner


@pytest.mark.parametrize("dcc_name", ["maya", "blender", "houdini"])
def test_stop_runs_quit_hooks_after_threads_and_handle_shutdown(dcc_name: str) -> None:
    owner = _make_fake_owner(dcc_name=dcc_name)
    events: list[str] = []

    owner._execution_bridge = SimpleNamespace(
        close_script_admission=lambda: events.append("close_admission"),
    )
    handle = SimpleNamespace(
        port=1234,
        mcp_url=lambda: "http://127.0.0.1:1234/mcp",
        signal_shutdown=lambda: events.append("signal_shutdown"),
        shutdown=lambda: events.append("handle_shutdown"),
    )
    owner._handle = handle
    owner._gateway_guardian = SimpleNamespace(stop=lambda: events.append("stop_guardian"))
    owner._gateway_election = SimpleNamespace(
        _stop_event=threading.Event(),
        stop=lambda: events.append("stop_election"),
    )

    ctrl = LifecycleController(owner)
    ctrl.register_quit_hook(lambda: events.append("quit_hook_1"))
    ctrl.register_quit_hook(lambda: events.append("quit_hook_2"))

    ctrl.stop()

    assert events == [
        "close_admission",
        "signal_shutdown",
        "stop_guardian",
        "stop_election",
        "handle_shutdown",
        "quit_hook_2",
        "quit_hook_1",
    ]
    assert owner._handle is None
    assert owner._gateway_guardian is None
    assert owner._gateway_election is None


def test_reentrant_stop_inside_quit_hook_is_safe() -> None:
    owner = _make_fake_owner("maya")
    calls: list[str] = []
    ctrl = LifecycleController(owner)

    def _reentrant_hook() -> None:
        calls.append("hook")
        ctrl.stop()

    ctrl.register_quit_hook(_reentrant_hook)
    ctrl.stop()
    ctrl.stop()

    assert calls == ["hook"]


def _run_stop_vs_upgrade_round() -> None:
    owner = _make_fake_owner("maya")
    created_handles: list[MagicMock] = []
    stop_event = threading.Event()

    def _start_server() -> MagicMock:
        h = MagicMock()
        h.port = 9765
        h.is_gateway = True
        h.mcp_url.return_value = "http://127.0.0.1:9765/mcp"
        created_handles.append(h)
        return h

    owner._server = SimpleNamespace(start=_start_server)
    initial = MagicMock()
    initial.port = 8123
    initial.is_gateway = False
    owner._handle = initial

    ctrl = LifecycleController(owner)
    barrier = threading.Barrier(2)
    errors: list[BaseException] = []

    def _election_promote() -> None:
        try:
            barrier.wait(timeout=2.0)
            ctrl._upgrade_to_gateway()
        except BaseException as exc:
            errors.append(exc)

    def _stop_server() -> None:
        try:
            barrier.wait(timeout=2.0)
            stop_event.set()
            ctrl.stop()
        except BaseException as exc:
            errors.append(exc)

    t1 = threading.Thread(target=_election_promote)
    t2 = threading.Thread(target=_stop_server)
    t1.start()
    t2.start()
    t1.join(timeout=3.0)
    t2.join(timeout=3.0)

    assert not t1.is_alive()
    assert not t2.is_alive()
    assert errors == []
    assert owner._handle is None
    assert _is_stopping(owner) is True
    for h in created_handles:
        h.shutdown.assert_called()


def test_concurrent_stop_and_upgrade_to_gateway_never_deadlocks_or_resurrects() -> None:
    for _ in range(30):
        _run_stop_vs_upgrade_round()


def test_guardian_watchdog_cannot_restart_guardian_during_or_after_stop(monkeypatch: pytest.MonkeyPatch) -> None:
    owner = _make_fake_owner("blender")
    owner._gateway_runtime_mode = "daemon-backed"
    started_guardians: list[MagicMock] = []

    class _FakeGuardian:
        def __init__(self, **_kwargs) -> None:
            self.stopped = False

        def start(self) -> bool:
            started_guardians.append(self)
            return True

        def status(self) -> dict:
            return {"guardian_running": False}

        def probe_once(self) -> None:
            pass

        def stop(self) -> None:
            self.stopped = True

    monkeypatch.setattr("dcc_mcp_core._server.runtime.GatewayDaemonGuardian", _FakeGuardian)

    ctrl = LifecycleController(owner)
    runtime = ctrl._runtime_ctrl()
    runtime._WATCHDOG_INTERVAL_SECS = 0.005
    owner._server = SimpleNamespace(
        start=lambda: SimpleNamespace(port=8000, mcp_url=lambda: "http://127.0.0.1:8000/mcp", shutdown=lambda: None)
    )
    monkeypatch.setattr(runtime, "ensure_gateway_daemon_if_needed", lambda: True)

    ctrl.start(install_atexit_hook=False)
    time.sleep(0.02)
    ctrl.stop()
    count_at_stop = len(started_guardians)
    time.sleep(0.03)

    assert len(started_guardians) == count_at_stop
    assert owner._gateway_guardian is None

    # Restart cycle works cleanly after stop().
    ctrl.start(install_atexit_hook=False)
    assert owner._handle is not None
    ctrl.stop()
    assert owner._handle is None


def test_late_start_during_stop_teardown_cannot_resurrect_handle() -> None:
    """A start() racing a stop() teardown must not clear the fail-closed
    flag or rebuild the server handle while quit hooks are still running.
    """
    owner = _make_fake_owner("maya")
    created_handles: list[MagicMock] = []
    quit_hook_entered = threading.Event()
    release_quit_hook = threading.Event()

    def _start_server() -> MagicMock:
        h = MagicMock()
        h.port = 9765
        h.mcp_url.return_value = "http://127.0.0.1:9765/mcp"
        created_handles.append(h)
        return h

    owner._server = SimpleNamespace(start=_start_server)

    ctrl = LifecycleController(owner)

    # A quit hook that holds stop() open mid-teardown.
    def _blocking_quit_hook() -> None:
        quit_hook_entered.set()
        release_quit_hook.wait(timeout=3.0)

    ctrl.register_quit_hook(_blocking_quit_hook)

    stop_result: dict[str, Any] = {}

    def _do_stop() -> None:
        try:
            ctrl.stop()
        except BaseException as exc:  # pragma: no cover - diagnostic
            stop_result["error"] = exc

    stop_thread = threading.Thread(target=_do_stop)
    stop_thread.start()
    assert quit_hook_entered.wait(timeout=2.0)

    # stop() is mid-teardown: fail-closed flag set, quit hooks not finished.
    assert _is_stopping(owner) is True
    late_result = ctrl.start(install_atexit_hook=False)
    assert late_result is None, "late start() must not resurrect the handle during teardown"
    assert owner._handle is None
    assert _is_stopping(owner) is True, "late start() must not clear the fail-closed flag"
    assert len(created_handles) == 0, "late start() must not create a server handle"

    release_quit_hook.set()
    stop_thread.join(timeout=3.0)
    assert not stop_thread.is_alive()
    assert "error" not in stop_result

    # Normal restart works once teardown completes.
    handle = ctrl.start(install_atexit_hook=False)
    assert handle is not None
    assert owner._handle is handle
    ctrl.stop()
    assert owner._handle is None


def test_stop_guardian_watchdog_keeps_thread_ref_if_still_alive() -> None:
    owner = _make_fake_owner("houdini")
    runtime = ServerRuntimeController(owner)
    release = threading.Event()
    t = threading.Thread(target=lambda: release.wait(timeout=2.0), daemon=True)
    t.start()
    runtime._guardian_watchdog_thread = t

    try:
        # Mock a zero-timeout join by patching thread.join to no-op for 1st check
        orig_join = t.join
        t.join = lambda timeout=None: None  # type: ignore[method-assign]
        runtime._stop_guardian_watchdog()
        assert runtime._guardian_watchdog_thread is t
    finally:
        t.join = orig_join  # type: ignore[method-assign]
        release.set()
        t.join(timeout=2.0)

    runtime._stop_guardian_watchdog()
    assert runtime._guardian_watchdog_thread is None


def test_stop_releases_guard_when_admission_close_raises() -> None:
    """An exception during stop() teardown must not leave the
    stop-in-progress guard stuck True, which would block all future starts.
    """
    owner = _make_fake_owner("maya", gateway_port=0)
    owner._server = SimpleNamespace(start=lambda: MagicMock())
    calls = {"n": 0}

    def _flaky_close():
        calls["n"] += 1
        if calls["n"] == 1:
            raise RuntimeError("boom")

    owner._execution_bridge = SimpleNamespace(close_script_admission=_flaky_close)
    ctrl = LifecycleController(owner)

    with pytest.raises(RuntimeError, match="boom"):
        ctrl.stop()

    # Guard released even though stop() raised mid-teardown.
    from dcc_mcp_core._server.runtime import _is_stop_in_progress

    assert _is_stop_in_progress(owner) is False
    assert _is_stopping(owner) is True  # fail-closed until an explicit start

    # A subsequent start is no longer blocked by the stale guard.
    handle = ctrl.start(install_atexit_hook=False)
    assert handle is not None
    ctrl.stop()


def test_stop_releases_guard_when_capture_close_raises_baseexception() -> None:
    """A BaseException (SystemExit/KeyboardInterrupt) from the auxiliary
    host_error_capture.close() must not escape before the stop-in-progress
    guard is released; otherwise start() is blocked forever. The stop path
    aligns with the startup cleanup which suppresses BaseException.
    """
    owner = _make_fake_owner("maya", gateway_port=0)
    owner._server = SimpleNamespace(start=lambda: MagicMock())

    def _close_raises():
        raise SystemExit("capture close boom")

    owner._host_error_capture = SimpleNamespace(close=_close_raises)
    ctrl = LifecycleController(owner)

    # Auxiliary cleanup swallows the BaseException; stop() completes.
    ctrl.stop()

    from dcc_mcp_core._server.runtime import _is_stop_in_progress

    assert _is_stop_in_progress(owner) is False

    # Clear the poison so a fresh start can proceed.
    owner._host_error_capture = None
    handle = ctrl.start(install_atexit_hook=False)
    assert handle is not None
    ctrl.stop()


def test_obsolete_start_does_not_shutdown_newer_handle() -> None:
    """A start() superseded by stop()+start() after it committed its handle
    must not shut down or clear the newer handle. The post-commit cleanup is
    scoped to the handle this call owns.
    """
    owner = _make_fake_owner("maya", gateway_port=0)
    shutdown_targets: list[str] = []

    def _make_handle(name: str) -> MagicMock:
        h = MagicMock()
        h.mcp_url.return_value = "http://" + name
        h.shutdown.side_effect = lambda n=name: shutdown_targets.append(n)
        return h

    handle_a = _make_handle("A")
    handle_c = _make_handle("C")
    pending = [handle_a, handle_c]
    owner._server = SimpleNamespace(start=lambda: pending.pop(0))

    ctrl = LifecycleController(owner)
    runtime = ctrl._runtime_ctrl()
    runtime.ensure_gateway_daemon_if_needed = lambda: None
    runtime.start_gateway_guardian_if_needed = lambda: None
    runtime.start_gateway_election_if_needed = lambda: None
    runtime._guardian_watchdog_stop = threading.Event()

    # Simulate the interleaving at A's post-commit check. Pause A by injecting
    # a one-shot generation bump right after A commits its handle but before
    # it re-acquires the lock for the supersession check. The bump models a
    # concurrent stop() (which invalidates A) + start() C (which installs C).
    # Shadow the supersession check on this instance only, so no class-level
    # descriptor is ever mutated (the suite runs many start() tests in one
    # xdist worker; a class-level patch would poison later tests).
    original_sup = LifecycleController.__dict__["_start_superseded"].__func__
    descriptor_before = LifecycleController.__dict__["_start_superseded"]
    checks = {"n": 0}

    def _interleaved_sup(owner_arg, generation):
        checks["n"] += 1
        if checks["n"] == 3:
            # Simulate stop() (bump generation) + start() C (new handle)
            # landing between A's commit and A's post-commit check.
            owner_arg._handle = handle_c
            owner_arg.__dict__["_start_generation"] = generation + 1
            return True
        return original_sup(owner_arg, generation)

    # Assign a plain function on the instance: instance attributes are not
    # descriptors, so the two-argument signature is preserved on every Python
    # version (staticmethod objects are not callable on Python 3.8/3.9).
    ctrl._start_superseded = _interleaved_sup
    result = ctrl.start(install_atexit_hook=False)

    # A saw itself superseded -> returned None. Critically, the newer
    # handle C is neither shut down nor cleared by the obsolete start A.
    assert result is None
    assert owner._handle is handle_c
    assert "C" not in shutdown_targets
    handle_c.shutdown.assert_not_called()

    # Class-level descriptor is untouched; a fresh instance calls the
    # original staticmethod with the normal (owner, generation) signature.
    assert LifecycleController.__dict__["_start_superseded"] is descriptor_before
    fresh = LifecycleController(_make_fake_owner("houdini", gateway_port=0))
    assert fresh._start_superseded(fresh._owner, 0) is False
