"""Contract tests for :class:`dcc_mcp_core.host.HostAdapter`.

Verify the lifecycle + hook contract without any DCC dependency. A
minimal in-memory subclass (:class:`_TimerHost`) wires the tick
callback to a Python :class:`threading.Timer` so the test proves the
base class machinery actually drives a dispatcher end-to-end.

External DCC adapter repos (``dcc-mcp-blender``, ``dcc-mcp-maya``, …)
are encouraged to copy
:func:`test_subclass_overriding_hooks_drives_dispatcher` into their
own test suite as a contract gate — if your subclass passes it, it
integrates correctly with :class:`HostAdapter`.
"""

# Import future modules
from __future__ import annotations

# Import built-in modules
import threading
import time

# Import third-party modules
import pytest

# Import local modules
from dcc_mcp_core.host import BlockingDispatcher
from dcc_mcp_core.host import HostAdapter
from dcc_mcp_core.host import QueueDispatcher

# ── Fakes ────────────────────────────────────────────────────────────


class _TimerHost(HostAdapter):
    """Minimal subclass that stands in for a real DCC's idle primitive
    with a Python :class:`threading.Timer`.

    Proves the base class orchestrates the 3 hooks correctly. Never
    uses any DCC API, so runs in the regular pytest matrix.
    """

    def __init__(self, dispatcher, *, background: bool = False, **kw):
        super().__init__(dispatcher, **kw)
        self._background = background
        self._timer: threading.Timer | None = None
        self._tick_fn = None

    def is_background(self) -> bool:
        return self._background

    def attach_tick(self, tick_fn) -> None:
        self._tick_fn = tick_fn
        self._schedule_next(0.0)

    def detach_tick(self) -> None:
        if self._timer is not None:
            self._timer.cancel()
            self._timer = None
        self._tick_fn = None

    def _schedule_next(self, interval: float) -> None:
        # Tight-loop fake: when tick_fn returns None, stop.
        def _fire():
            fn = self._tick_fn
            if fn is None:
                return
            next_interval = fn()
            if next_interval is None:
                return
            self._schedule_next(max(float(next_interval), 0.001))

        t = threading.Timer(interval, _fire)
        t.daemon = True
        t.start()
        self._timer = t


class _BareHost(HostAdapter):
    """Does nothing beyond what the base provides — used to prove the
    base rejects missing hooks.
    """

    # Inherits the base `is_background()` (returns True by default so a
    # bare instance would try run_headless; override to False so we can
    # exercise the interactive path and prove attach_tick raises).
    def is_background(self) -> bool:
        return False


# ── Validation ───────────────────────────────────────────────────────


def test_init_rejects_invalid_tick_interval_active() -> None:
    with pytest.raises(ValueError, match="tick_interval_active"):
        _TimerHost(QueueDispatcher(), tick_interval_active=-0.1)


def test_init_rejects_invalid_tick_interval_idle() -> None:
    with pytest.raises(ValueError, match="tick_interval_idle"):
        _TimerHost(QueueDispatcher(), tick_interval_idle=0)


def test_init_rejects_invalid_max_jobs() -> None:
    with pytest.raises(ValueError, match="max_jobs_per_tick"):
        _TimerHost(QueueDispatcher(), max_jobs_per_tick=0)


# ── Hook contract ────────────────────────────────────────────────────


def test_attach_tick_not_overridden_raises() -> None:
    """Bare HostAdapter + interactive mode → attach_tick raises the
    documented NotImplementedError on start().
    """
    host = _BareHost(QueueDispatcher())
    with pytest.raises(NotImplementedError, match="attach_tick"):
        host.start()


def test_is_background_default_is_true() -> None:
    """Safe default — subclasses that forget to override still work
    via the headless path, rather than trying to attach a timer that
    will never fire.
    """

    class _NoOverride(HostAdapter):
        # Minimal overrides only — we want the base default for
        # is_background but can't let run_headless actually spin, so
        # provide cheap attach/detach no-ops that will never be used
        # (because is_background() is True → run_headless() path).
        def attach_tick(self, tick_fn) -> None:
            raise AssertionError("attach_tick must not run in background mode")

        def detach_tick(self) -> None:
            pass

    host = _NoOverride(QueueDispatcher())
    assert host.is_background() is True


# ── LSP: substitutability across dispatcher types ────────────────────


def test_dispatcher_substitutability_queue() -> None:
    """LSP: a QueueDispatcher works end-to-end via _TimerHost."""
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, tick_interval_idle=0.01)
    with host:
        result = dispatcher.post(lambda: "queue").wait(timeout=2.0)
    assert result == "queue"


def test_dispatcher_substitutability_blocking() -> None:
    """LSP: a BlockingDispatcher also works — proves HostAdapter
    depends on the TickableDispatcher protocol, not the concrete
    class.
    """
    dispatcher = BlockingDispatcher()
    host = _TimerHost(dispatcher, tick_interval_idle=0.01)
    with host:
        result = dispatcher.post(lambda: "blocking").wait(timeout=2.0)
    assert result == "blocking"


# ── End-to-end round-trip through the base class ─────────────────────


def test_subclass_overriding_hooks_drives_dispatcher() -> None:
    """The canonical contract test — copy this into your downstream
    DCC repo with ``_TimerHost`` replaced by your real adapter.

    If it passes, your subclass correctly integrates with
    :class:`HostAdapter`'s lifecycle.
    """
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, tick_interval_idle=0.01)
    assert not host.is_running
    host.start()
    try:
        assert host.is_running
        # Round-trip: a post -> wait actually resolves.
        result = dispatcher.post(lambda: 1 + 1).wait(timeout=2.0)
        assert result == 2
    finally:
        host.stop()
    assert not host.is_running


# ── Lifecycle ────────────────────────────────────────────────────────


def test_context_manager() -> None:
    dispatcher = QueueDispatcher()
    with _TimerHost(dispatcher, tick_interval_idle=0.01) as host:
        assert host.is_running
        assert dispatcher.post(lambda: 7).wait(timeout=2.0) == 7
    assert not host.is_running
    # Dispatcher is shut down on exit.
    assert dispatcher.is_shutdown()


def test_start_twice_raises() -> None:
    host = _TimerHost(QueueDispatcher(), tick_interval_idle=0.01)
    host.start()
    try:
        with pytest.raises(RuntimeError, match="already running"):
            host.start()
    finally:
        host.stop()


def test_stop_idempotent() -> None:
    host = _TimerHost(QueueDispatcher(), tick_interval_idle=0.01)
    host.start()
    host.stop()
    host.stop()  # must not raise


def test_run_headless_exits_on_stop_event() -> None:
    """Background-mode loop terminates promptly when the external
    stop_event is set.
    """
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, background=True, tick_interval_idle=0.02)
    stop_event = threading.Event()

    t = threading.Thread(target=host.run_headless, args=(stop_event,), daemon=True)
    t.start()
    # Let the loop spin once.
    time.sleep(0.05)
    stop_event.set()
    t.join(timeout=2.0)
    assert not t.is_alive()


def test_background_start_rejects_headless_thread_by_default() -> None:
    """In background mode, ``start()`` raises RuntimeError directing callers to ``run_headless()``."""
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, background=True, tick_interval_idle=0.01)
    with pytest.raises(RuntimeError, match="run_headless"):
        host.start()
    with pytest.raises(RuntimeError, match="run_headless"):
        with host:
            pass
    assert not host.is_running


def test_background_start_with_allow_background_thread_opt_in() -> None:
    """Explicit ``allow_background_thread=True`` permits daemon-thread execution."""
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, background=True, tick_interval_idle=0.01)
    host.start(allow_background_thread=True)
    try:
        assert host.is_running
        result = dispatcher.post(lambda: "headless").wait(timeout=2.0)
        assert result == "headless"
    finally:
        host.stop()
    assert not host.is_running


def test_start_probes_is_background_once_per_call() -> None:
    """``start()`` calls ``is_background()`` exactly once, so a dynamic probe
    cannot slip past the fail-closed guard by returning a different value on
    the second call (docs/guide/host-adapter.md: once per start() call).
    """
    dispatcher = QueueDispatcher()
    host = _TimerHost(dispatcher, background=False, tick_interval_idle=0.01)
    calls = []

    def _flip() -> bool:
        # First probe says interactive; a second probe would say background.
        calls.append(True)
        return len(calls) == 1 and False

    host.is_background = _flip  # type: ignore[method-assign]
    # First call returns False (interactive) -> attach_tick path; exactly one probe.
    host.start()
    try:
        assert len(calls) == 1
        assert host.is_running
    finally:
        host.stop()

    # Guard path: first probe returns True -> fail closed, still exactly one probe.
    calls.clear()
    host = _TimerHost(QueueDispatcher(), background=False)
    host.is_background = lambda: calls.append(True) or True  # type: ignore[method-assign]
    with pytest.raises(RuntimeError, match="run_headless"):
        host.start()
    assert len(calls) == 1
    assert not host.is_running


def test_background_stop_joins_tick_loop_before_dispatcher_shutdown() -> None:
    """Stopping a headless host must not race an active blocking tick."""

    class _BlockingTickDispatcher:
        def __init__(self) -> None:
            self.tick_started = threading.Event()
            self.allow_tick_finish = threading.Event()
            self.tick_finished = threading.Event()
            self.shutdown_called = threading.Event()
            self.shutdown_while_ticking = False

        def tick_blocking(self, _max_jobs: int, _timeout_ms: int) -> None:
            self.tick_started.set()
            self.allow_tick_finish.wait(timeout=2.0)
            self.tick_finished.set()

        def shutdown(self) -> None:
            self.shutdown_while_ticking = not self.tick_finished.is_set()
            self.shutdown_called.set()

        def is_shutdown(self) -> bool:
            return self.shutdown_called.is_set()

    dispatcher = _BlockingTickDispatcher()
    host = _TimerHost(dispatcher, background=True)
    host.start(allow_background_thread=True)
    assert dispatcher.tick_started.wait(timeout=1.0)

    stop_errors = []

    def _stop_host() -> None:
        try:
            host.stop(timeout=1.0)
        except BaseException as exc:
            stop_errors.append(exc)

    stop_thread = threading.Thread(target=_stop_host, daemon=True)
    stop_thread.start()
    shutdown_raced_tick = dispatcher.shutdown_called.wait(timeout=0.25)
    dispatcher.allow_tick_finish.set()
    stop_thread.join(timeout=1.0)

    assert not stop_thread.is_alive()
    assert not stop_errors
    assert dispatcher.shutdown_called.is_set()
    assert not shutdown_raced_tick
    assert not dispatcher.shutdown_while_ticking
