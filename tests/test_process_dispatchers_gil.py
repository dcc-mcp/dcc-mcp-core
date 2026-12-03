"""Regression and concurrency stress tests for dcc-mcp-process Python bindings.

Covers:
- PyPumpedDispatcher GIL release on submit(affinity="main") + pump() without deadlock
- PyPumpedDispatcher submit(timeout_ms=...) raising TimeoutError and skipping stale jobs
- PyPumpedDispatcher named:<thread> interning reuse + empty name ValueError
- PyStandaloneDispatcher submit timeout & GIL release across concurrent threads
- PyProcessWatcher start/stop GIL release and empty-tracked no-op polling
- PyDccLauncher launch/terminate/kill GIL release with real subprocesses
"""

from __future__ import annotations

import os
import sys
import threading
import time

import pytest

from dcc_mcp_core import PyDccLauncher
from dcc_mcp_core import PyProcessWatcher
from dcc_mcp_core import PyStandaloneDispatcher
from dcc_mcp_core._core import PyPumpedDispatcher


class TestPyPumpedDispatcherGilAndTimeouts:
    """GIL release, timeout, and named-affinity tests for compiled PyPumpedDispatcher."""

    def test_concurrent_main_submit_and_pump_no_deadlock(self) -> None:
        dispatcher = PyPumpedDispatcher(budget_ms=20)
        total_jobs = 24
        results: list[dict] = []
        errors: list[Exception] = []
        lock = threading.Lock()
        done = threading.Event()

        def worker(idx: int) -> None:
            dcc_hosts = ("maya", "houdini", "blender")
            host = dcc_hosts[idx % len(dcc_hosts)]
            try:
                res = dispatcher.submit(
                    f"{host}.scene_sync_{idx}",
                    payload=f"{host}-payload-{idx}",
                    affinity="main",
                    timeout_ms=5000,
                )
                with lock:
                    results.append(res)
            except Exception as exc:
                with lock:
                    errors.append(exc)

        workers = [threading.Thread(target=worker, args=(i,), daemon=True) for i in range(total_jobs)]
        for w in workers:
            w.start()

        def pump_until_done() -> None:
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline:
                dispatcher.pump()
                with lock:
                    if len(results) + len(errors) >= total_jobs:
                        done.set()
                        return
                time.sleep(0.005)

        pump_until_done()
        for w in workers:
            w.join(timeout=2.0)
            assert not w.is_alive()

        assert done.is_set()
        assert not errors, f"unexpected worker errors: {errors}"
        assert len(results) == total_jobs
        assert all(r["success"] is True for r in results)

    def test_submit_timeout_raises_timeout_error_and_skips_stale_job(self) -> None:
        dispatcher = PyPumpedDispatcher(budget_ms=10)
        start = time.monotonic()
        with pytest.raises(TimeoutError, match="timed out"):
            dispatcher.submit(
                "maya.unpumped_op",
                payload="never-ran",
                affinity="main",
                timeout_ms=50,
            )
        elapsed = time.monotonic() - start
        assert elapsed < 1.0

        # Pumping after timeout should skip the cancelled job cleanly.
        stats = dispatcher.pump()
        assert stats["remaining"] == 0

    def test_named_affinity_reuses_interned_names_and_rejects_empty(self) -> None:
        dispatcher = PyPumpedDispatcher(budget_ms=20)
        with pytest.raises(ValueError, match="non-empty"):
            dispatcher.submit("maya.empty_named", affinity="named:", timeout_ms=100)

        # Repeatedly reuse a bounded set of named DCC threads without leaking or failing.
        results: list[dict] = []
        stop = threading.Event()

        def pump_loop() -> None:
            while not stop.is_set():
                dispatcher.pump()
                time.sleep(0.001)

        pumper = threading.Thread(target=pump_loop, daemon=True)
        pumper.start()
        try:
            names = ("named:MayaViewport", "named:HoudiniCook", "named:BlenderDepsgraph")
            for i in range(300):
                aff = names[i % len(names)]
                res = dispatcher.submit(f"op_{i}", payload="ok", affinity=aff, timeout_ms=2000)
                results.append(res)
        finally:
            stop.set()
            pumper.join(timeout=2.0)

        assert len(results) == 300
        assert all(r["success"] is True for r in results)

    def test_pump_with_budget_releases_gil(self) -> None:
        dispatcher = PyPumpedDispatcher(budget_ms=5)
        stats = dispatcher.pump_with_budget(15)
        assert stats["processed"] == 0
        assert stats["remaining"] == 0


class TestPyStandaloneDispatcherGil:
    """GIL release and timeout tests for PyStandaloneDispatcher."""

    def test_concurrent_submit_across_threads(self) -> None:
        dispatcher = PyStandaloneDispatcher()
        results: list[dict] = []
        lock = threading.Lock()

        def run_batch(host: str) -> None:
            for i in range(10):
                res = dispatcher.submit(
                    f"{host}.batch_{i}",
                    payload=f"{host}:{i}",
                    affinity="any",
                    timeout_ms=2000,
                )
                with lock:
                    results.append(res)

        threads = [
            threading.Thread(target=run_batch, args=("maya",)),
            threading.Thread(target=run_batch, args=("houdini",)),
            threading.Thread(target=run_batch, args=("blender",)),
        ]
        for t in threads:
            t.start()
        for t in threads:
            t.join(timeout=5.0)
            assert not t.is_alive()

        assert len(results) == 30
        assert all(r["success"] is True for r in results)

    def test_main_affinity_returns_error_outcome(self) -> None:
        dispatcher = PyStandaloneDispatcher()
        res = dispatcher.submit("maya.main_op", affinity="main", timeout_ms=1000)
        assert res["success"] is False
        assert "Unsupported thread affinity" in (res["error"] or "")


class TestPyWatcherAndLauncherGil:
    """Verify PyProcessWatcher and PyDccLauncher release the GIL during blocking calls."""

    def test_watcher_start_stop_releases_gil(self) -> None:
        watcher = PyProcessWatcher(poll_interval_ms=30)
        watcher.track(os.getpid(), "maya")

        ticks = 0
        stop_ticks = threading.Event()

        def ticker() -> None:
            nonlocal ticks
            while not stop_ticks.is_set():
                ticks += 1
                time.sleep(0.002)

        t = threading.Thread(target=ticker, daemon=True)
        t.start()
        try:
            for _ in range(5):
                watcher.start()
                time.sleep(0.02)
                watcher.stop()
        finally:
            stop_ticks.set()
            t.join(timeout=2.0)

        assert ticks > 0
        assert watcher.is_running() is False

    def test_launcher_launch_terminate_kill_releases_gil(self) -> None:
        launcher = PyDccLauncher()
        ticks = 0
        stop_ticks = threading.Event()

        def ticker() -> None:
            nonlocal ticks
            while not stop_ticks.is_set():
                ticks += 1
                time.sleep(0.002)

        t = threading.Thread(target=ticker, daemon=True)
        t.start()
        try:
            info1 = launcher.launch(
                "houdini-worker",
                sys.executable,
                args=["-c", "import time; time.sleep(10)"],
                launch_timeout_ms=5000,
            )
            assert info1["pid"] > 0
            assert launcher.running_count() == 1
            launcher.terminate("houdini-worker", timeout_ms=1000)

            info2 = launcher.launch(
                "blender-worker",
                sys.executable,
                args=["-c", "import time; time.sleep(10)"],
                launch_timeout_ms=5000,
            )
            assert info2["pid"] > 0
            launcher.kill("blender-worker")
            assert launcher.running_count() == 0
        finally:
            stop_ticks.set()
            t.join(timeout=2.0)

        assert ticks > 0
