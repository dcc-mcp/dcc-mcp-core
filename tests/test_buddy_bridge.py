"""Unit tests for the optional zero-dependency dcc-buddy bridge (M3)."""

from __future__ import annotations

import json
import sys
import threading
import time
from types import SimpleNamespace
from typing import Any
import uuid

import pytest

import dcc_mcp_core
from dcc_mcp_core import HookContext
from dcc_mcp_core import HookDeny
from dcc_mcp_core import HookEvent
from dcc_mcp_core import LifecycleHooks
from dcc_mcp_core import _buddy
from dcc_mcp_core import dcc_buddy
from dcc_mcp_core import dcc_buddy_emit
from dcc_mcp_core._server.lifecycle_controller import LifecycleController


class _RecordingTransport(_buddy._BaseTransport):
    def __init__(self) -> None:
        self.frames: list[str] = []
        self._event = threading.Event()

    def write_frame(self, jsonl: str) -> None:
        self.frames.append(jsonl)
        self._event.set()

    def wait_for_frames(self, count: int, timeout: float = 2.0) -> list[dict]:
        deadline = time.monotonic() + timeout
        while len(self.frames) < count and time.monotonic() < deadline:
            self._event.wait(timeout=0.05)
            self._event.clear()
        return [json.loads(line.strip()) for line in self.frames]


@pytest.fixture(autouse=True)
def _reset_buddy_singleton(monkeypatch: pytest.MonkeyPatch):
    # A recording test must not inherit a host-level disable flag; the forced
    # client would otherwise be bypassed by _safe_emit's disabled short-circuit.
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    _buddy.reset_buddy_client_for_tests()
    yield
    # reset_buddy_client_for_tests also closes any forced client and stops its
    # emit worker, so no test-owned thread keeps polling after teardown.
    _buddy.reset_buddy_client_for_tests()


def test_top_level_lazy_exports() -> None:
    assert dcc_buddy is _buddy.dcc_buddy
    assert dcc_buddy_emit is _buddy.dcc_buddy_emit
    assert "dcc_buddy" in dcc_mcp_core.__all__
    assert "dcc_buddy_emit" in dcc_mcp_core.__all__


@pytest.mark.parametrize("flag", ["1", "true", "YES"])
def test_buddy_disabled_by_env_is_noop(monkeypatch: pytest.MonkeyPatch, flag: str) -> None:
    monkeypatch.setenv("DCC_BUDDY_DISABLE", flag)
    client = _buddy.get_buddy_client()
    assert client.is_connected is False
    assert dcc_buddy.is_connected is False
    assert dcc_buddy_emit("busy", session="maya-1", detail="cook") is False
    assert dcc_buddy.status("maya-1", "done") is False
    assert dcc_buddy.session_start("maya-1", dcc_type="maya") is False
    assert dcc_buddy.session_end("maya-1") is False


def test_missing_daemon_falls_back_to_cached_noop(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setenv(
        "DCC_BUDDY_ENDPOINT",
        r"\\.\pipe\dcc-buddy-nonexistent-test-" + uuid.uuid4().hex
        if sys.platform == "win32"
        else "/tmp/nonexistent-buddy-" + uuid.uuid4().hex + ".sock",
    )
    first = _buddy.get_buddy_client()
    second = _buddy.get_buddy_client()
    assert first is second
    assert first.is_connected is False
    assert dcc_buddy_emit("busy", session="houdini-1", detail="mantra") is False


def test_stdlib_client_emits_v2_jsonl_frames() -> None:
    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    assert dcc_buddy.is_connected is True
    assert dcc_buddy.session_start("blender-1", role="lookdev", label="Blender", dcc_type="blender") is True
    assert dcc_buddy_emit("busy", session="blender-1", detail="render_frame", progress=1.5) is True
    assert dcc_buddy.orav("blender-1", "verify", ok=True, detail="frame ok") is True
    assert dcc_buddy.focus("blender-1", {"app": "blender", "pid": 1234}) is True
    assert dcc_buddy_emit("done", session="blender-1", detail="render_frame") is True
    assert dcc_buddy.session_end("blender-1") is True

    frames = transport.wait_for_frames(6)
    assert len(frames) == 6
    assert all(f["cmd"] == "emit" and f["protocol_version"] == 2 for f in frames)

    events = [f["event"] for f in frames]
    assert events[0] == {
        "type": "session_start",
        "session": "blender-1",
        "role": "lookdev",
        "label": "Blender",
        "dcc_type": "blender",
    }
    assert events[1] == {
        "type": "status",
        "session": "blender-1",
        "status": "busy",
        "detail": "render_frame",
        "progress": 1.0,
    }
    assert events[2] == {
        "type": "orav",
        "session": "blender-1",
        "phase": "verify",
        "ok": True,
        "detail": "frame ok",
    }
    assert events[3] == {
        "type": "focus",
        "session": "blender-1",
        "target": {"app": "blender", "pid": 1234},
    }
    assert events[4] == {
        "type": "status",
        "session": "blender-1",
        "status": "done",
        "detail": "render_frame",
    }
    assert events[5] == {
        "type": "session_end",
        "session": "blender-1",
    }


@pytest.mark.parametrize("bad_progress", [float("nan"), float("inf"), float("-inf")])
def test_non_finite_progress_is_omitted_and_raw_nan_rejected(bad_progress: float) -> None:
    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    assert dcc_buddy_emit("busy", session="maya-nan", detail="sim", progress=bad_progress) is True
    # Raw emit with non-finite float must be rejected by allow_nan=False without raising.
    assert (
        dcc_buddy.emit({"type": "status", "session": "maya-nan", "status": "busy", "progress": bad_progress}) is False
    )

    frames = transport.wait_for_frames(1)
    assert len(frames) == 1
    assert frames[0]["event"] == {
        "type": "status",
        "session": "maya-nan",
        "status": "busy",
        "detail": "sim",
    }
    assert "progress" not in frames[0]["event"]


def test_external_v2_sdk_is_preferred_when_installed(monkeypatch: pytest.MonkeyPatch) -> None:
    emitted: list[dict] = []

    class _FakeExtClient:
        is_connected = True

        @classmethod
        def try_connect(cls, endpoint=None):
            return cls()

        def emit(self, event: dict) -> bool:
            emitted.append(event)
            return True

    fake_mod = SimpleNamespace(PROTOCOL_VERSION=2, BuddyClient=_FakeExtClient)
    monkeypatch.setitem(sys.modules, "dcc_buddy", fake_mod)
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    _buddy.connect_buddy_client_for_tests()

    assert dcc_buddy_emit("busy", session="maya-ext", detail="cook") is True
    assert emitted == [{"type": "status", "session": "maya-ext", "status": "busy", "detail": "cook"}]


def test_external_v1_sdk_falls_back_to_stdlib_v2(monkeypatch: pytest.MonkeyPatch) -> None:
    class _V1Client:
        is_connected = True

        @classmethod
        def try_connect(cls, endpoint=None):
            return cls()

        def emit(self, event: dict) -> bool:
            raise AssertionError("v1 SDK should not be called")

    fake_mod = SimpleNamespace(PROTOCOL_VERSION=1, BuddyClient=_V1Client)
    monkeypatch.setitem(sys.modules, "dcc_buddy", fake_mod)
    assert _buddy._try_connect_external_sdk() is None


def test_lifecycle_controller_emits_session_start_and_end(monkeypatch: pytest.MonkeyPatch) -> None:
    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    owner = SimpleNamespace(
        _dcc_name="maya",
        _dcc_pid=4321,
        _dcc_window_handle=999,
        _config=SimpleNamespace(
            gateway_port=0,
            gateway_remote_host="127.0.0.1",
            gateway_remote_port=0,
            registry_dir=None,
            instance_metadata={},
            server_version="0.1.0-test",
        ),
        _handle=None,
        _hot_reloader=None,
        _gateway_guardian=None,
        _gateway_election=None,
        _gateway_runtime_mode="unknown",
        _gateway_daemon_status={},
        _enable_gateway_failover=False,
        _host_error_capture=None,
        _execution_bridge=None,
        _server=SimpleNamespace(
            start=lambda: SimpleNamespace(
                port=8765,
                instance_id="inst-abc",
                mcp_url=lambda: "http://127.0.0.1:8765/mcp",
                shutdown=lambda: None,
            )
        ),
        _init_telemetry=lambda: None,
        _stage_gateway_runtime_metadata=lambda: None,
        _publish_gateway_runtime_metadata=lambda: None,
        _get_execution=lambda: SimpleNamespace(prepare_start=lambda: None),
    )

    ctrl = LifecycleController(owner)
    ctrl.start(install_atexit_hook=False)
    ctrl.stop()

    frames = transport.wait_for_frames(2)
    assert len(frames) == 2
    assert frames[0]["event"]["type"] == "session_start"
    assert frames[0]["event"]["session"] == "maya-inst-abc"
    assert frames[0]["event"]["dcc_type"] == "maya"
    assert frames[0]["event"]["target"] == {"pid": 4321, "app": "maya", "hwnd": 999}
    assert frames[1]["event"] == {"type": "session_end", "session": "maya-inst-abc"}


def test_lifecycle_hooks_and_server_dispatch_emit_status_events() -> None:
    from _support import make_test_server

    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    hooks = LifecycleHooks()
    hooks.dispatch(HookContext(event=HookEvent.SESSION_START, dcc_name="houdini", session_id="s-hook"))
    hooks.dispatch(
        HookContext(
            event=HookEvent.BEFORE_TOOL_CALL,
            dcc_name="houdini",
            session_id="s-hook",
            payload={"tool_name": "rop.render"},
        )
    )
    hooks.dispatch(
        HookContext(
            event=HookEvent.AFTER_TOOL_CALL,
            dcc_name="houdini",
            session_id="s-hook",
            payload={"tool_name": "rop.render", "ok": False},
        )
    )
    hooks.dispatch(HookContext(event=HookEvent.SESSION_END, dcc_name="houdini", session_id="s-hook"))

    # Policy deny on BEFORE_TOOL_CALL must NOT emit Status(busy)
    veto_hooks = LifecycleHooks()
    veto_hooks.on(HookEvent.BEFORE_TOOL_CALL, lambda _ctx: (_ for _ in ()).throw(HookDeny("denied")))
    with pytest.raises(HookDeny):
        veto_hooks.dispatch(
            HookContext(
                event=HookEvent.BEFORE_TOOL_CALL,
                dcc_name="houdini",
                session_id="s-veto",
                payload={"tool_name": "blocked"},
            )
        )

    # DccServerBase dispatch helpers without registered LifecycleHooks also emit
    server = make_test_server(server=SimpleNamespace(), dcc_name="blender")
    server.dispatch_session_start(session_id="s-srv")
    server.dispatch_before_tool_call("mesh.bevel", session_id="s-srv")
    server.dispatch_after_tool_call("mesh.bevel", ok=True, session_id="s-srv")
    server.dispatch_session_end(session_id="s-srv")

    frames = transport.wait_for_frames(8)
    events = [f["event"] for f in frames]
    assert events == [
        {"type": "session_start", "session": "s-hook", "role": "lead", "label": "houdini", "dcc_type": "houdini"},
        {"type": "status", "session": "s-hook", "status": "busy", "detail": "rop.render"},
        {"type": "status", "session": "s-hook", "status": "failed", "detail": "rop.render"},
        {"type": "session_end", "session": "s-hook"},
        {"type": "session_start", "session": "s-srv", "role": "lead", "label": "blender", "dcc_type": "blender"},
        {"type": "status", "session": "s-srv", "status": "busy", "detail": "mesh.bevel"},
        {"type": "status", "session": "s-srv", "status": "done", "detail": "mesh.bevel"},
        {"type": "session_end", "session": "s-srv"},
    ]


def test_search_and_skill_load_hooks_emit_buddy_events() -> None:
    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    hooks = LifecycleHooks()
    hooks.dispatch(
        HookContext(
            event=HookEvent.BEFORE_SEARCH,
            dcc_name="blender",
            session_id="s-search",
            payload={"query": "bevel"},
        )
    )
    hooks.dispatch(
        HookContext(
            event=HookEvent.AFTER_SEARCH,
            dcc_name="blender",
            session_id="s-search",
            payload={"query": "bevel", "result_count": 0, "zero_results": True, "ok": True},
        )
    )
    hooks.dispatch(
        HookContext(
            event=HookEvent.BEFORE_SKILL_LOAD,
            dcc_name="blender",
            session_id="s-skill",
            payload={"skill_name": "blender-modeling"},
        )
    )
    hooks.dispatch(
        HookContext(
            event=HookEvent.AFTER_SKILL_LOAD,
            dcc_name="blender",
            session_id="s-skill",
            payload={"skill_name": "blender-modeling", "registered_actions": ["bevel"]},
        )
    )

    frames = transport.wait_for_frames(6)
    events = [f["event"] for f in frames]
    assert events == [
        {"type": "status", "session": "s-search", "status": "search", "detail": "bevel"},
        {"type": "orav", "session": "s-search", "phase": "observe", "detail": "bevel"},
        {"type": "status", "session": "s-search", "status": "done", "detail": "bevel"},
        {
            "type": "orav",
            "session": "s-search",
            "phase": "observe",
            "ok": True,
            "detail": "bevel",
        },
        {
            "type": "status",
            "session": "s-skill",
            "status": "connecting",
            "detail": "blender-modeling",
        },
        {"type": "status", "session": "s-skill", "status": "busy", "detail": "blender-modeling"},
    ]


def test_search_status_distinguishes_empty_success_from_failure() -> None:
    from _support import make_test_server

    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    class _Inner:
        def __init__(self) -> None:
            self.raise_on_search = False

        def search_skills(self, **_kwargs: Any) -> list:
            if self.raise_on_search:
                raise RuntimeError("backend down")
            return []

    inner = _Inner()
    server = make_test_server(server=inner, dcc_name="blender")

    # Empty result from a successful backend call must be reported as done.
    assert server.search_skills("nothing", session_id="s-empty") == []
    # A backend exception is a real failure, despite the same empty list result.
    inner.raise_on_search = True
    assert server.search_skills("nothing", session_id="s-failed") == []

    events = [f["event"] for f in transport.wait_for_frames(8)]
    assert events == [
        {"type": "status", "session": "s-empty", "status": "search", "detail": "nothing"},
        {"type": "orav", "session": "s-empty", "phase": "observe", "detail": "nothing"},
        {"type": "status", "session": "s-empty", "status": "done", "detail": "nothing"},
        {"type": "orav", "session": "s-empty", "phase": "observe", "ok": True, "detail": "nothing"},
        {"type": "status", "session": "s-failed", "status": "search", "detail": "nothing"},
        {"type": "orav", "session": "s-failed", "phase": "observe", "detail": "nothing"},
        {"type": "status", "session": "s-failed", "status": "failed", "detail": "nothing"},
        {"type": "orav", "session": "s-failed", "phase": "observe", "ok": False, "detail": "nothing"},
    ]


def test_failed_skill_load_emits_terminal_failure() -> None:
    from _support import make_test_server

    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    class _FailingInner:
        def load_skill(self, _name: str) -> bool:
            raise RuntimeError("missing dependency")

    server = make_test_server(server=_FailingInner(), dcc_name="maya")
    assert server.load_skill("maya-rigging") is False

    events = [f["event"] for f in transport.wait_for_frames(1)]
    assert len(events) == 1
    assert events[0]["type"] == "status"
    assert events[0]["status"] == "failed"
    assert events[0]["detail"] == "maya-rigging"


def test_empty_skill_load_result_is_success() -> None:
    """A backend that registers zero tools still reports a successful load (#3081)."""
    from _support import make_test_server

    class _EmptyInner:
        def load_skill(self, _name: str) -> list:
            return []

        def load_skill_object(self, _skill: Any) -> list:
            return []

    server = make_test_server(server=_EmptyInner(), dcc_name="blender")
    assert server.load_skill("zero-tools") is True
    assert server.load_skill_object(object()) is True


def test_failed_skill_load_does_not_notify_success_observers() -> None:
    """Terminal failure bypasses success-only AFTER_SKILL_LOAD observers (#3081)."""
    from _support import make_test_server
    from dcc_mcp_core import InMemoryMemoryStore
    from dcc_mcp_core import MemoryLayer
    from dcc_mcp_core import MemoryQuery
    from dcc_mcp_core import MemoryRecorder

    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    class _FailingInner:
        def load_skill(self, _name: str) -> bool:
            raise RuntimeError("missing dependency")

    store = InMemoryMemoryStore()
    hooks = LifecycleHooks()
    MemoryRecorder(store).install(hooks)

    server = make_test_server(server=_FailingInner(), dcc_name="maya")
    server._lifecycle_hooks = hooks
    assert server.load_skill("missing-dependency") is False

    # Buddy still receives the terminal failure status.
    events = [f["event"] for f in transport.wait_for_frames(1)]
    assert events and events[0]["type"] == "status"
    assert events[0]["status"] == "failed"
    assert events[0]["detail"] == "missing-dependency"

    # Success-only observers (agent memory) must not record a failed load.
    assert not store.query(MemoryQuery(layer=MemoryLayer.EPHEMERAL))


@pytest.mark.skipif(sys.platform != "win32", reason="Windows Named Pipe transport test")
def test_windows_named_pipe_transport_connects_and_writes(monkeypatch: pytest.MonkeyPatch) -> None:
    import ctypes
    from ctypes import wintypes

    pipe_name = r"\\.\pipe\dcc-buddy-py-test-" + uuid.uuid4().hex[:12]
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    PIPE_ACCESS_DUPLEX = 0x00000003
    PIPE_TYPE_BYTE = 0x00000000
    PIPE_READMODE_BYTE = 0x00000000
    PIPE_WAIT = 0x00000000
    INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

    kernel32.CreateNamedPipeW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.LPVOID,
    ]
    kernel32.CreateNamedPipeW.restype = wintypes.HANDLE
    kernel32.ConnectNamedPipe.argtypes = [wintypes.HANDLE, wintypes.LPVOID]
    kernel32.ConnectNamedPipe.restype = wintypes.BOOL
    kernel32.ReadFile.argtypes = [
        wintypes.HANDLE,
        wintypes.LPVOID,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        wintypes.LPVOID,
    ]
    kernel32.ReadFile.restype = wintypes.BOOL
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL

    handle = kernel32.CreateNamedPipeW(
        pipe_name,
        PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
        1,
        4096,
        4096,
        0,
        None,
    )
    assert handle != INVALID_HANDLE_VALUE

    received: list[str] = []
    ready = threading.Event()

    def _server() -> None:
        try:
            ready.set()
            kernel32.ConnectNamedPipe(handle, None)
            buf = ctypes.create_string_buffer(4096)
            read_bytes = wintypes.DWORD(0)
            if kernel32.ReadFile(handle, buf, 4096, ctypes.byref(read_bytes), None):
                received.append(buf.raw[: read_bytes.value].decode("utf-8"))
        finally:
            kernel32.CloseHandle(handle)

    t = threading.Thread(target=_server, daemon=True)
    t.start()
    ready.wait(timeout=1.0)

    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", pipe_name)
    # The pinned SDK opens two transports; without stubbing it the test would
    # open two pipe instances and skip the stdlib _WinPipeTransport branch.
    monkeypatch.setattr(_buddy, "_try_connect_external_sdk", lambda endpoint=None: None)
    _buddy.connect_buddy_client_for_tests()
    assert dcc_buddy_emit("busy", session="win-pipe", detail="render") is True
    t.join(timeout=2.0)

    assert len(received) == 1
    parsed = json.loads(received[0].strip())
    assert parsed == {
        "cmd": "emit",
        "protocol_version": 2,
        "event": {
            "type": "status",
            "session": "win-pipe",
            "status": "busy",
            "detail": "render",
        },
    }


def test_rootless_docker_missing_home_and_expanduser_runtime_error_is_safe(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from pathlib import Path

    monkeypatch.delenv("HOME", raising=False)
    monkeypatch.delenv("USERPROFILE", raising=False)
    monkeypatch.delenv("XDG_RUNTIME_DIR", raising=False)
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "~/.dcc-mcp/buddy.sock")
    monkeypatch.setitem(sys.modules, "dcc_buddy", None)
    monkeypatch.setitem(sys.modules, "ipckit", None)

    def _boom(_self: Path) -> Path:
        raise RuntimeError("Could not determine home directory.")

    monkeypatch.setattr(Path, "expanduser", _boom)

    resolved = _buddy.resolve_endpoint()
    assert not resolved.startswith("~")
    client = _buddy.get_buddy_client()
    assert client.is_connected is False
    assert dcc_buddy_emit("busy", session="cloud-docker", detail="headless") is False


def test_thread_spawn_failure_under_pids_limit_degrades_to_noop(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    transport = _RecordingTransport()

    def _no_threads(_self: threading.Thread) -> None:
        raise RuntimeError("can't start new thread")

    monkeypatch.setattr(threading.Thread, "start", _no_threads)
    client = _buddy._StdlibBuddyClient(endpoint="mock://pids-limit", transport=transport)
    assert client.is_connected is False
    assert client.endpoint is None
    assert client.emit({"type": "status", "session": "s1", "status": "busy"}) is False


def test_ipckit_local_frame_stream_fast_path_when_installed(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    written: list[tuple[bytes, int]] = []

    class _FakeStream:
        @classmethod
        def connect(cls, endpoint: str, timeout_ms: int) -> _FakeStream:
            assert endpoint == "mock://ipckit"
            assert timeout_ms > 0
            return cls()

        def write_all_timeout(self, payload: bytes, timeout_ms: int) -> None:
            written.append((payload, timeout_ms))

        def close(self) -> None:
            pass

    monkeypatch.setitem(sys.modules, "dcc_buddy", None)
    monkeypatch.setitem(sys.modules, "ipckit", SimpleNamespace(LocalFrameStream=_FakeStream))
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "mock://ipckit")
    _buddy.connect_buddy_client_for_tests()

    assert dcc_buddy_emit("done", session="ipckit-py", detail="ok") is True
    deadline = time.monotonic() + 2.0
    while not written and time.monotonic() < deadline:
        time.sleep(0.01)
    assert len(written) == 1
    frame = json.loads(written[0][0].decode("utf-8").strip())
    assert frame["event"]["session"] == "ipckit-py"
    assert frame["event"]["status"] == "done"


def test_overflow_progress_never_raises_even_when_disabled(monkeypatch: pytest.MonkeyPatch) -> None:
    class _Huge:
        def __float__(self) -> float:
            raise OverflowError("too large")

    monkeypatch.setenv("DCC_BUDDY_DISABLE", "1")
    assert dcc_buddy_emit("busy", session="s1", progress=_Huge()) is False
    assert _buddy.emit_status("s1", "busy", progress=_Huge()) is False


def test_oversized_frame_is_dropped_without_raising() -> None:
    transport = _RecordingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    _buddy.set_buddy_client_for_tests(client)

    oversized = "x" * (_buddy._MAX_FRAME_BYTES + 1)
    assert client.emit({"type": "status", "session": "s1", "status": "busy", "detail": oversized}) is False
    assert transport.frames == []
    # A normal event still passes on the same client.
    assert client.emit({"type": "status", "session": "s1", "status": "done"}) is True


def test_endpoint_prefers_xdg_over_passwd_home(monkeypatch: pytest.MonkeyPatch) -> None:
    from pathlib import Path

    monkeypatch.delenv("HOME", raising=False)
    monkeypatch.delenv("USERPROFILE", raising=False)
    monkeypatch.setenv("XDG_RUNTIME_DIR", "/run/user/1000")
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "~/.dcc-mcp/buddy.sock")

    def _boom(_self: Path) -> Path:
        raise RuntimeError("no passwd entry")

    monkeypatch.setattr(Path, "expanduser", _boom)
    assert _buddy.resolve_endpoint() == "/run/user/1000/.dcc-mcp/buddy.sock"


def test_relative_socket_endpoint_is_normalised_to_absolute(monkeypatch: pytest.MonkeyPatch) -> None:
    if sys.platform == "win32":
        pytest.skip("Unix socket path semantics")
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "buddy-test.sock")
    resolved = _buddy.resolve_endpoint()
    assert resolved.startswith("/") and resolved.endswith("buddy-test.sock")


@pytest.mark.parametrize("dcc_name", ["maya", "photoshop"])
def test_tool_call_payload_cannot_override_tool_name_or_outcome(dcc_name: str) -> None:
    from _support import make_test_server

    transport = _RecordingTransport()
    _buddy.set_buddy_client_for_tests(_buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport))
    server = make_test_server(server=SimpleNamespace(), dcc_name=dcc_name, _buddy_session_id="s1")
    payload = {"tool_name": "other.tool", "tag": "keep"}

    before = server.dispatch_before_tool_call("mesh.bevel", payload=payload)
    after = server.dispatch_after_tool_call("mesh.bevel", ok=False, payload={**payload, "ok": True})

    assert before == {"tool_name": "mesh.bevel", "tag": "keep"}
    assert after == {**before, "ok": False}
    assert payload["tool_name"] == "other.tool"
    assert [frame["event"] for frame in transport.wait_for_frames(2)] == [
        {"type": "status", "session": "s1", "status": "busy", "detail": "mesh.bevel"},
        {"type": "status", "session": "s1", "status": "failed", "detail": "mesh.bevel"},
    ]


def test_disconnected_client_reconnects_in_background(monkeypatch: pytest.MonkeyPatch) -> None:
    attempts = []

    def _counted_connect(endpoint=None):
        attempts.append(endpoint)
        return _buddy._StdlibBuddyClient.noop()

    monkeypatch.setattr(_buddy, "_connect_client", _counted_connect)
    monkeypatch.setattr(_buddy, "_RECONNECT_INTERVAL_SECS", 0.0)
    client = _buddy.get_buddy_client()
    assert client.is_connected is False
    # Repeated calls must schedule a fresh background reconnect attempt.
    deadline = time.monotonic() + 2.0
    while len(attempts) < 2 and time.monotonic() < deadline:
        _buddy.get_buddy_client()
        time.sleep(0.01)
    assert len(attempts) >= 2


def test_uri_endpoint_is_preserved_not_rewritten_as_a_path(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "mock://ipckit")
    assert _buddy.resolve_endpoint() == "mock://ipckit"


def test_abstract_and_tilde_endpoints_are_preserved(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "@dcc-buddy-abstract")
    assert _buddy.resolve_endpoint() == "@dcc-buddy-abstract"
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "~other/.dcc-mcp/buddy.sock")
    assert _buddy.resolve_endpoint() == "~other/.dcc-mcp/buddy.sock"


def test_first_event_is_replayed_after_background_connect(monkeypatch: pytest.MonkeyPatch) -> None:
    """The lead session_start emitted before connect must not be lost."""
    transport = _RecordingTransport()
    live_client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    attempts = []

    def _delayed_connect(endpoint=None):
        attempts.append(endpoint)
        if len(attempts) == 1:
            return _buddy._StdlibBuddyClient.noop()
        return live_client

    monkeypatch.setattr(_buddy, "_connect_client", _delayed_connect)
    monkeypatch.setattr(_buddy, "_RECONNECT_INTERVAL_SECS", 0.0)
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setenv("DCC_BUDDY_ENDPOINT", "mock://buddy")

    # First call installs the no-op placeholder while connect is in flight.
    assert dcc_buddy.session_start("lead-1", dcc_type="maya") is False
    deadline = time.monotonic() + 2.0
    while len(attempts) < 2 and time.monotonic() < deadline:
        _buddy.get_buddy_client()
        time.sleep(0.01)
    assert len(attempts) >= 2

    frames = transport.wait_for_frames(1)
    assert len(frames) == 1, "buffered session_start must be replayed after connect"
    assert frames[0]["event"]["type"] == "session_start"
    assert frames[0]["event"]["session"] == "lead-1"


def test_close_drains_queued_frames_and_closes_transport() -> None:
    class _ClosingTransport(_RecordingTransport):
        def __init__(self) -> None:
            super().__init__()
            self.closed = False

        def close(self) -> None:
            self.closed = True

    transport = _ClosingTransport()
    client = _buddy._StdlibBuddyClient(endpoint="mock://buddy", transport=transport)
    assert client.emit({"type": "status", "session": "s1", "status": "done"}) is True
    client.close()
    assert transport.closed is True
    assert any(json.loads(line)["event"]["status"] == "done" for line in transport.frames)


def test_thread_start_failure_does_not_wedge_reconnect(monkeypatch: pytest.MonkeyPatch) -> None:
    original_start = threading.Thread.start

    def _fail_once(self):
        if self.name == "dcc-buddy-core-connect":
            raise RuntimeError("can't start new thread")
        return original_start(self)

    monkeypatch.setattr(threading.Thread, "start", _fail_once)
    monkeypatch.delenv("DCC_BUDDY_DISABLE", raising=False)
    monkeypatch.setattr(_buddy, "_RECONNECT_INTERVAL_SECS", 0.0)
    # Must not raise even though the background thread cannot be started.
    client = _buddy.get_buddy_client()
    assert client.is_connected is False
    # A later call may still schedule a new attempt (flag was reset).
    assert _buddy._CONNECT_IN_FLIGHT is False
