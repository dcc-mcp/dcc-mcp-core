"""Tests for reusable host pump controllers and timer adapters."""

from __future__ import annotations

import threading
from typing import Any

import dcc_mcp_core
from dcc_mcp_core._server.callable_dispatcher import AdaptivePumpPolicy
from dcc_mcp_core._server.callable_dispatcher import DrainStats
from dcc_mcp_core._server.host_pump import HostPumpController
from dcc_mcp_core._server.host_pump import HostPumpSnapshot
from dcc_mcp_core._server.host_pump import HostPumpTimerAdapter
from dcc_mcp_core._server.host_pump import ManualHostTimerAdapter
from dcc_mcp_core._server.host_pump import QtHostTimerAdapter
from dcc_mcp_core._server.host_pump import ThreadedHostTimerAdapter
from dcc_mcp_core._server.host_ui_dispatcher import HostUiDispatcherBase


class _Clock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        return self.now

    def advance(self, seconds: float) -> None:
        self.now += seconds


class _ManualUiDispatcher(HostUiDispatcherBase):
    def __init__(self) -> None:
        super().__init__()
        self.pokes = 0

    def poke_host_pump(self) -> None:
        self.pokes += 1


def test_host_pump_controller_exported() -> None:
    assert dcc_mcp_core.HostPumpController is HostPumpController
    assert dcc_mcp_core.HostPumpSnapshot is HostPumpSnapshot
    assert dcc_mcp_core.ManualHostTimerAdapter is ManualHostTimerAdapter
    assert dcc_mcp_core.QtHostTimerAdapter is QtHostTimerAdapter
    assert dcc_mcp_core.ThreadedHostTimerAdapter is ThreadedHostTimerAdapter
    assert "HostPumpController" in dcc_mcp_core.__all__
    assert "ManualHostTimerAdapter" in dcc_mcp_core.__all__


def test_timer_protocol_is_runtime_checkable() -> None:
    assert isinstance(ManualHostTimerAdapter(), HostPumpTimerAdapter)


def test_controller_start_stop_are_idempotent() -> None:
    pump = _ManualUiDispatcher()
    timer = ManualHostTimerAdapter()
    controller = HostPumpController(pump, timer)

    controller.start()
    controller.start()
    assert controller.is_running is True
    assert timer.install_count == 1
    assert timer.scheduled_count == 1

    controller.stop()
    controller.stop()
    assert controller.is_running is False
    assert timer.uninstall_count == 1
    assert controller.stats.shutdown is True


def test_controller_drains_host_ui_dispatcher_with_manual_timer() -> None:
    pump = _ManualUiDispatcher()
    timer = ManualHostTimerAdapter()
    clock = _Clock()
    policy = AdaptivePumpPolicy(active_interval_secs=0.01, idle_interval_secs=0.5, clock=clock)
    controller = HostPumpController(pump, timer, policy=policy, budget_ms=8, clock=clock)
    done = threading.Event()
    outcomes: list[dict[str, Any]] = []

    pump.submit_async_callable(
        "req-1",
        lambda: "ok",
        affinity="main",
        job_id="job-1",
        on_complete=lambda result: (outcomes.append(result), done.set()),
    )
    assert pump.queue_size() == 1
    assert pump.active_count() == 0

    controller.start()
    interval = timer.fire()

    assert interval == 0.01
    assert done.wait(timeout=1.0)
    assert outcomes[0]["success"] is True
    assert outcomes[0]["output"] == "ok"
    assert pump.queue_size() == 0
    assert controller.stats.queue_size == 0
    assert controller.stats.active_jobs == 0
    assert controller.stats.ticks == 1
    assert controller.stats.drained_jobs == 1
    assert controller.stats.interval_secs == 0.01


def test_schedule_soon_tracks_client_activity_and_running_state() -> None:
    pump = _ManualUiDispatcher()
    timer = ManualHostTimerAdapter()
    controller = HostPumpController(pump, timer)

    assert controller.schedule_soon() is False
    controller.start()
    assert controller.schedule_soon() is True
    assert timer.scheduled_count == 2
    controller.stop()
    assert controller.schedule_soon() is False


def test_budget_overrun_and_queue_stats_are_exposed() -> None:
    class _BudgetPump:
        def __init__(self) -> None:
            self.budgets: list[int] = []
            self.queue = 2
            self.active = 1

        def drain_queue(self, budget_ms: int) -> DrainStats:
            self.budgets.append(budget_ms)
            self.queue = 1
            return DrainStats(drained=2, elapsed_ms=12.0, overrun=True)

        def queue_size(self) -> int:
            return self.queue

        def active_count(self) -> int:
            return self.active

    pump = _BudgetPump()
    timer = ManualHostTimerAdapter()
    controller = HostPumpController(pump, timer, budget_ms=5)
    controller.start()

    interval = timer.fire()

    assert interval == controller.policy.active_interval_secs
    assert pump.budgets == [5]
    assert controller.stats.queue_size == 1
    assert controller.stats.active_jobs == 1
    assert controller.stats.overrun_count == 1
    assert controller.stats.last_elapsed_ms == 12.0


def test_stop_can_shutdown_owned_pump() -> None:
    class _Pump:
        def __init__(self) -> None:
            self.shutdown_count = 0

        def drain_queue(self, budget_ms: int) -> tuple[int, int]:
            return 0, 0

        def shutdown(self) -> None:
            self.shutdown_count += 1

    pump = _Pump()
    timer = ManualHostTimerAdapter()
    controller = HostPumpController(pump, timer, shutdown_pump_on_stop=True)
    controller.start()

    controller.stop()
    controller.stop()

    assert pump.shutdown_count == 1
    assert timer.uninstall_count == 1


def test_tick_returns_none_when_pump_is_shutdown() -> None:
    class _Pump:
        is_shutdown = True

        def drain_queue(self, budget_ms: int) -> tuple[int, int]:
            raise AssertionError("shutdown pump must not be drained")

    timer = ManualHostTimerAdapter()
    controller = HostPumpController(_Pump(), timer)
    controller.start()

    assert timer.fire() is None
    assert controller.stats.shutdown is True


def test_threaded_timer_adapter_schedules_tick() -> None:
    adapter = ThreadedHostTimerAdapter()
    fired = threading.Event()

    def tick() -> None:
        fired.set()
        return None

    adapter.install(tick)
    adapter.schedule_soon()
    try:
        assert fired.wait(timeout=1.0)
    finally:
        adapter.uninstall()
    assert adapter.installed is False


def test_qt_timer_adapter_uses_single_shot_qtimer() -> None:
    class _Signal:
        def __init__(self) -> None:
            self.callback = None

        def connect(self, callback) -> None:
            self.callback = callback

        def emit(self) -> None:
            self.callback()

    class _Timer:
        def __init__(self) -> None:
            self.timeout = _Signal()
            self.single_shot = False
            self.starts: list[int] = []
            self.stopped = False

        def setSingleShot(self, value: bool) -> None:
            self.single_shot = value

        def start(self, interval_ms: int) -> None:
            self.starts.append(interval_ms)

        def stop(self) -> None:
            self.stopped = True

    class _QtCore:
        def __init__(self) -> None:
            self.timer = _Timer()

        def QTimer(self) -> _Timer:
            return self.timer

    qt_core = _QtCore()
    adapter = QtHostTimerAdapter(qt_core=qt_core)
    ticks = 0

    def tick() -> float | None:
        nonlocal ticks
        ticks += 1
        return 0.25 if ticks == 1 else None

    adapter.install(tick)
    adapter.schedule_soon()
    qt_core.timer.timeout.emit()
    adapter.uninstall()

    assert qt_core.timer.single_shot is True
    assert qt_core.timer.starts == [0, 250]
    assert qt_core.timer.stopped is True


def test_qt_timer_adapter_marshals_cross_thread_via_pyqt6_queued_signal() -> None:
    """Cross-thread schedule_soon and uninstall must marshal via queued bridge signals."""
    import queue

    owner_thread_id = threading.get_ident()
    queued_deliveries: queue.Queue = queue.Queue()

    class _BoundSignal:
        def __init__(self) -> None:
            self.slots: list[tuple[Any, Any]] = []

        def connect(self, slot: Any, conn_type: Any = None) -> None:
            self.slots.append((slot, conn_type))

        def emit(self, *args: Any) -> None:
            for slot, _conn in self.slots:
                queued_deliveries.put((slot, args))

    class _SignalDescriptor:
        def __init__(self, *_types: Any) -> None:
            self.name = ""

        def __set_name__(self, _owner: Any, name: str) -> None:
            self.name = f"__sig_{name}"

        def __get__(self, instance: Any, _owner: Any) -> Any:
            if instance is None:
                return self
            bound = instance.__dict__.get(self.name)
            if bound is None:
                bound = _BoundSignal()
                instance.__dict__[self.name] = bound
            return bound

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QObject:
        def __init__(self, parent: Any = None) -> None:
            self._parent = parent
            self._thread_id = owner_thread_id
            self.deleted = False

        def thread(self) -> int:
            return self._thread_id

        def deleteLater(self) -> None:
            self.deleted = True

    class _QTimer(_QObject):
        def __init__(self) -> None:
            super().__init__()
            self.timeout = _BoundSignal()
            self.single_shot = False
            self.start_threads: list[tuple[int, int]] = []
            self.stop_threads: list[int] = []

        def setSingleShot(self, value: bool) -> None:
            self.single_shot = value

        def start(self, ms: int) -> None:
            assert threading.get_ident() == self._thread_id
            self.start_threads.append((threading.get_ident(), ms))

        def stop(self) -> None:
            assert threading.get_ident() == self._thread_id
            self.stop_threads.append(threading.get_ident())

    class _PyQt6Core:
        QObject = _QObject
        QThread = _QThread
        QTimer = _QTimer
        pyqtSignal = _SignalDescriptor

        class Qt:
            class ConnectionType:
                QueuedConnection = "QueuedConnection"

    qt_core = _PyQt6Core()
    adapter = QtHostTimerAdapter(qt_core=qt_core)
    adapter.install(lambda: None)
    timer = adapter.timer
    bridge = adapter._bridge
    assert bridge is not None

    worker_errors: list[BaseException] = []

    def _worker() -> None:
        try:
            adapter.schedule_soon()
        except BaseException as exc:
            worker_errors.append(exc)

    t = threading.Thread(target=_worker)
    t.start()
    t.join(timeout=2.0)
    assert not worker_errors
    # Nothing started directly on worker thread; queued onto main thread.
    assert timer.start_threads == []

    # Drain queued deliveries on owner thread.
    slot, args = queued_deliveries.get(timeout=1.0)
    slot(*args)
    assert timer.start_threads == [(owner_thread_id, 0)]

    # Uninstall from worker thread -> retires (timer, bridge) until stop signal delivered.
    t2 = threading.Thread(target=adapter.uninstall)
    t2.start()
    t2.join(timeout=2.0)
    assert (timer, bridge) in adapter._retiring

    # Stale queued start_requested after uninstall must be ignored by generation check.
    adapter.install(lambda: None)
    slot, args = queued_deliveries.get(timeout=1.0)
    assert timer.stop_threads == []
    slot(*args)
    assert timer.stop_threads == [owner_thread_id]
    assert (timer, bridge) not in adapter._retiring
    assert timer.deleted is True
    assert bridge.deleted is True
    adapter.uninstall()


def test_qt_timer_adapter_invoke_method_fallback_and_generation_staleness() -> None:
    """When QObject/Signal are missing, QMetaObject.invokeMethod fallback is used."""
    owner_thread_id = threading.get_ident()
    invoked: list[tuple[Any, str, Any, Any]] = []

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QTimer:
        def __init__(self) -> None:
            self.timeout = type("Sig", (), {"connect": lambda *_a: None})()
            self._thread_id = owner_thread_id
            self.deleted = False

        def thread(self) -> int:
            return self._thread_id

        def setSingleShot(self, _v: bool) -> None:
            pass

        def start(self, _ms: int) -> None:
            raise AssertionError("direct cross-thread start must not be called")

        def stop(self) -> None:
            pass

        def deleteLater(self) -> None:
            self.deleted = True

    class _QMetaObject:
        @staticmethod
        def invokeMethod(obj: Any, name: str, conn: Any, *args: Any) -> None:
            invoked.append((obj, name, conn, args))

    class _QtCore:
        QThread = _QThread
        QTimer = _QTimer
        QMetaObject = _QMetaObject

        @staticmethod
        def Q_ARG(tp: type, val: Any) -> tuple[type, Any]:
            return (tp, val)

        class Qt:
            QueuedConnection = "Qt.QueuedConnection"

    adapter = QtHostTimerAdapter(qt_core=_QtCore())
    adapter.install(lambda: None)
    first_timer = adapter.timer

    t = threading.Thread(target=adapter.schedule_soon)
    t.start()
    t.join(timeout=2.0)

    t2 = threading.Thread(target=adapter.uninstall)
    t2.start()
    t2.join(timeout=2.0)

    assert invoked[0] == (first_timer, "start", "Qt.QueuedConnection", ((int, 0),))
    assert invoked[1] == (first_timer, "stop", "Qt.QueuedConnection", ())
    assert first_timer.deleted is True


def test_qt_timer_adapter_fallback_retains_parentless_timer_until_reinstall() -> None:
    """The invokeMethod fallback keeps a strong ref to the parentless QTimer
    whose queued stop is in flight, and clears the retention on reinstall.
    """
    import gc
    import weakref

    owner_thread_id = threading.get_ident()

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QTimer:
        def __init__(self) -> None:
            self.timeout = type("Sig", (), {"connect": lambda *_a: None})()
            self._thread_id = owner_thread_id
            self.stopped = False

        def thread(self) -> int:
            return self._thread_id

        def setSingleShot(self, _v: bool) -> None:
            pass

        def start(self, _ms: int) -> None:
            pass

        def stop(self) -> None:
            self.stopped = True

    class _QMetaObject:
        @staticmethod
        def invokeMethod(obj: Any, name: str, conn: Any, *args: Any) -> bool:
            return True  # queued stop accepted

    class _QtCore:
        QThread = _QThread
        QTimer = _QTimer
        QMetaObject = _QMetaObject

        @staticmethod
        def Q_ARG(tp: type, val: Any) -> tuple[type, Any]:
            return (tp, val)

        class Qt:
            QueuedConnection = "Qt.QueuedConnection"

    adapter = QtHostTimerAdapter(qt_core=_QtCore())
    adapter.install(lambda: None)
    timer = adapter.timer
    timer_ref = weakref.ref(timer)

    # Uninstall from the non-owner thread -> invokeMethod("stop") fallback.
    t = threading.Thread(target=adapter.uninstall)
    t.start()
    t.join(timeout=2.0)

    assert timer in adapter._fallback_retired, "parentless timer must be retained"
    # Dropping all external refs must not collect the retained timer.
    del timer
    gc.collect()
    assert timer_ref() is not None, "queued-stop timer was collected too early"

    # Reinstall clears the retention set for the new lifecycle.
    adapter.install(lambda: None)
    assert adapter._fallback_retired == set()
    gc.collect()
    assert timer_ref() is None, "retained timer should be collectable after reinstall"


def test_qt_timer_adapter_invoke_method_false_falls_back_to_direct_stop() -> None:
    """An explicit False from invokeMethod must trigger the direct-stop
    fallback instead of assuming the queued call was accepted.
    """
    owner_thread_id = threading.get_ident()

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QTimer:
        def __init__(self) -> None:
            self.timeout = type("Sig", (), {"connect": lambda *_a: None})()
            self._thread_id = owner_thread_id
            self.stopped = False

        def thread(self) -> int:
            return self._thread_id

        def setSingleShot(self, _v: bool) -> None:
            pass

        def start(self, _ms: int) -> None:
            pass

        def stop(self) -> None:
            self.stopped = True

    class _QMetaObject:
        @staticmethod
        def invokeMethod(obj: Any, name: str, conn: Any, *args: Any) -> bool:
            return False  # queued call refused

    class _QtCore:
        QThread = _QThread
        QTimer = _QTimer
        QMetaObject = _QMetaObject

        @staticmethod
        def Q_ARG(tp: type, val: Any) -> tuple[type, Any]:
            return (tp, val)

        class Qt:
            QueuedConnection = "Qt.QueuedConnection"

    adapter = QtHostTimerAdapter(qt_core=_QtCore())
    adapter.install(lambda: None)
    timer = adapter.timer

    t = threading.Thread(target=adapter.uninstall)
    t.start()
    t.join(timeout=2.0)

    assert timer.stopped is True, "direct stop must run when invokeMethod returns False"
    assert timer not in adapter._fallback_retired, "no queued stop in flight -> no retention"


def test_qt_timer_adapter_concurrent_schedule_and_uninstall_stress() -> None:
    """Concurrent schedule_soon/uninstall/reinstall across threads must never raise."""
    import queue

    owner_thread_id = threading.get_ident()
    delivered: queue.Queue = queue.Queue()

    class _Sig:
        def __init__(self) -> None:
            self.cbs: list[Any] = []

        def connect(self, cb: Any, _conn: Any = None) -> None:
            self.cbs.append(cb)

        def emit(self, *args: Any) -> None:
            for cb in list(self.cbs):
                delivered.put((cb, args))

    class _SigDesc:
        def __init__(self, *_types: Any) -> None:
            self.attr = ""

        def __set_name__(self, _owner: Any, name: str) -> None:
            self.attr = f"_sig_{name}"

        def __get__(self, inst: Any, _owner: Any) -> Any:
            if inst is None:
                return self
            if self.attr not in inst.__dict__:
                inst.__dict__[self.attr] = _Sig()
            return inst.__dict__[self.attr]

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QObject:
        def __init__(self, parent: Any = None) -> None:
            self._thread_id = owner_thread_id

        def thread(self) -> int:
            return self._thread_id

        def deleteLater(self) -> None:
            pass

    class _QTimer(_QObject):
        def __init__(self) -> None:
            super().__init__()
            self.timeout = _Sig()

        def setSingleShot(self, _v: bool) -> None:
            pass

        def start(self, _ms: int) -> None:
            pass

        def stop(self) -> None:
            pass

    class _QtCore:
        QObject = _QObject
        QThread = _QThread
        QTimer = _QTimer
        Signal = _SigDesc

        class Qt:
            class ConnectionType:
                QueuedConnection = "Queued"

    adapter = QtHostTimerAdapter(qt_core=_QtCore())
    errors: list[BaseException] = []
    stop_flag = threading.Event()

    def _scheduler() -> None:
        try:
            while not stop_flag.is_set():
                adapter.schedule_soon()
        except BaseException as exc:
            errors.append(exc)

    threads = [threading.Thread(target=_scheduler) for _ in range(8)]
    for th in threads:
        th.start()
    try:
        for _ in range(15):
            adapter.install(lambda: None)
            adapter.uninstall()
    finally:
        stop_flag.set()
        for th in threads:
            th.join(timeout=2.0)

    while not delivered.empty():
        cb, args = delivered.get_nowait()
        cb(*args)
    assert errors == []
    assert adapter._retiring == set()


def test_qt_timer_adapter_live_pyside6_cross_thread_wakeup() -> None:
    """Live PySide6 QCoreApplication test verifying worker schedule_soon wakes GUI thread."""
    import pytest

    qt_core = pytest.importorskip("PySide6.QtCore", reason="PySide6 not installed")
    app = qt_core.QCoreApplication.instance() or qt_core.QCoreApplication([])
    main_qt_thread = qt_core.QThread.currentThread()
    observed_threads: list[Any] = []
    done = threading.Event()

    def _tick() -> float | None:
        observed_threads.append(qt_core.QThread.currentThread())
        done.set()
        return None

    adapter = QtHostTimerAdapter(qt_core=qt_core)
    adapter.install(_tick)
    try:
        worker = threading.Thread(target=adapter.schedule_soon)
        worker.start()
        worker.join(timeout=2.0)

        import time

        deadline = time.monotonic() + 2.0
        while not done.is_set() and time.monotonic() < deadline:
            app.processEvents()
            time.sleep(0.005)
        assert done.is_set()
        assert observed_threads == [main_qt_thread]
    finally:
        stopper = threading.Thread(target=adapter.uninstall)
        stopper.start()
        stopper.join(timeout=2.0)
        app.processEvents()
        assert adapter._retiring == set()


def test_qt_timer_adapter_offthread_start_not_called_when_invoke_method_refused() -> None:
    """When invokeMethod refuses a queued start from a worker thread, the
    adapter must not call timer.start() directly on that thread (cross-thread
    QTimer use). The tick is dropped instead.
    """
    owner_thread_id = threading.get_ident()
    start_calls: list[int] = []

    class _QThread:
        @staticmethod
        def currentThread() -> int:
            return threading.get_ident()

    class _QTimer:
        def __init__(self) -> None:
            self.timeout = type("Sig", (), {"connect": lambda *_a: None})()

        def thread(self) -> int:
            return owner_thread_id

        def setSingleShot(self, _v: bool) -> None:
            pass

        def start(self, _ms: int) -> None:
            start_calls.append(threading.get_ident())

        def stop(self) -> None:
            pass

    class _QMetaObject:
        @staticmethod
        def invokeMethod(obj: Any, name: str, conn: Any, *args: Any) -> bool:
            return False  # queued call refused

    class _QtCore:
        QThread = _QThread
        QTimer = _QTimer
        QMetaObject = _QMetaObject

        @staticmethod
        def Q_ARG(tp: type, val: Any) -> tuple[type, Any]:
            return (tp, val)

        class Qt:
            QueuedConnection = "Qt.QueuedConnection"

    adapter = QtHostTimerAdapter(qt_core=_QtCore())
    adapter.install(lambda: None)

    t = threading.Thread(target=adapter.schedule_soon)
    t.start()
    t.join(timeout=2.0)

    assert start_calls == [], "cross-thread timer.start must not be called"
