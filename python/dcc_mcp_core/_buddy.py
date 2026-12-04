r"""Zero-dependency optional ``dcc-buddy`` IPC bridge for DCC adapters.

Prefers the standalone ``dcc_buddy`` v2 SDK when installed, otherwise falls
back to a minimal stdlib-only JSONL client speaking RFC-0002 protocol v2 over
the platform IPC endpoint (``\\\\.\\pipe\\dcc-buddy-v1`` on Windows,
``~/.dcc-mcp/buddy.sock`` on POSIX).

When ``DCC_BUDDY_DISABLE=1`` (or ``true``/``yes``) is set or no daemon is
listening, all calls resolve to a cached no-op that never blocks or raises.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import math
import os
from pathlib import Path
import queue
import socket
import sys
import tempfile
import threading
from typing import Any
from typing import Callable

PROTOCOL_VERSION = 2
ENV_ENDPOINT = "DCC_BUDDY_ENDPOINT"
ENV_DISABLE = "DCC_BUDDY_DISABLE"
DEFAULT_ENDPOINT = r"\\.\pipe\dcc-buddy-v1" if sys.platform == "win32" else "~/.dcc-mcp/buddy.sock"

VALID_STATUSES = frozenset({"idle", "capture", "search", "busy", "connecting", "done", "failed"})
VALID_ROLES = frozenset({"lead", "model", "rig", "skin", "anim", "param", "lookdev", "code"})
VALID_ORAV_PHASES = frozenset({"observe", "reflect", "act", "verify"})

_QUEUE_CAPACITY = 256
_POSIX_CONNECT_TIMEOUT_SECS = 0.05
_WIN_PIPE_WAIT_MS = 2
_WIN_WRITE_TIMEOUT_MS = 50


def is_disabled_by_env() -> bool:
    """Return ``True`` if ``DCC_BUDDY_DISABLE`` disables buddy IPC."""
    val = os.environ.get(ENV_DISABLE, "").strip().lower()
    return val in {"1", "true", "yes"}


def _shorten_unix_socket_path(path: str) -> str:
    """Keep POSIX AF_UNIX socket paths within sockaddr_un.sun_path limits."""
    if sys.platform == "win32" or path.startswith("\\\\.\\pipe\\"):
        return path
    encoded = path.encode("utf-8", errors="surrogateescape")
    if len(encoded) <= 103:
        return path
    digest = hashlib.sha256(encoded).hexdigest()[:16]
    try:
        tmp_base = tempfile.gettempdir().rstrip("/\\")
    except Exception:
        tmp_base = "/tmp"
    candidate = "{}/dcc-buddy-{}.sock".format(tmp_base or "/tmp", digest)
    if len(candidate.encode("utf-8", errors="surrogateescape")) <= 103:
        return candidate
    return "/tmp/dcc-buddy-{}.sock".format(digest)


def resolve_endpoint() -> str:
    """Resolve the active IPC endpoint safely even in rootless Docker/CI containers."""
    raw = os.environ.get(ENV_ENDPOINT, "").strip()
    target = raw if raw else DEFAULT_ENDPOINT
    if target.startswith("~/"):
        rest = target[2:]
        home = ""
        for var in ("HOME", "USERPROFILE"):
            val = os.environ.get(var, "").strip().rstrip("/\\")
            if val:
                home = val
                break
        if not home:
            with contextlib.suppress(Exception):
                expanded = str(Path("~").expanduser()).strip().rstrip("/\\")
                if expanded and not expanded.startswith("~"):
                    home = expanded
        if home:
            return _shorten_unix_socket_path("{}/{}".format(home, rest))
        xdg = os.environ.get("XDG_RUNTIME_DIR", "").strip().rstrip("/\\")
        if xdg:
            return _shorten_unix_socket_path("{}/{}".format(xdg, rest))
        try:
            tmp_base = tempfile.gettempdir().rstrip("/\\")
        except Exception:
            tmp_base = "/tmp"
        return _shorten_unix_socket_path("{}/{}".format(tmp_base or "/tmp", rest.lstrip(".")))
    return _shorten_unix_socket_path(target)


def _default_session_id(dcc_name: str = "dcc") -> str:
    return "{}-{}".format(dcc_name or "dcc", os.getpid())


def _clean_dict(mapping: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in mapping.items() if v is not None}


class _BaseTransport:
    def write_frame(self, jsonl: str) -> None:
        raise NotImplementedError

    def close(self) -> None:
        pass


if sys.platform == "win32":
    import ctypes
    from ctypes import wintypes

    _GENERIC_READ = 0x80000000
    _GENERIC_WRITE = 0x40000000
    _OPEN_EXISTING = 3
    _FILE_FLAG_OVERLAPPED = 0x40000000
    _SECURITY_SQOS_PRESENT = 0x00100000
    _SECURITY_IDENTIFICATION = 0x00010000
    _ERROR_FILE_NOT_FOUND = 2
    _ERROR_PIPE_BUSY = 231
    _ERROR_IO_PENDING = 997
    _WAIT_OBJECT_0 = 0
    _INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

    class _OVERLAPPED(ctypes.Structure):
        _fields_ = [
            ("Internal", ctypes.c_void_p),
            ("InternalHigh", ctypes.c_void_p),
            ("Offset", wintypes.DWORD),
            ("OffsetHigh", wintypes.DWORD),
            ("hEvent", wintypes.HANDLE),
        ]

    _kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _kernel32.CreateFileW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.LPVOID,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    _kernel32.CreateFileW.restype = wintypes.HANDLE
    _kernel32.WaitNamedPipeW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD]
    _kernel32.WaitNamedPipeW.restype = wintypes.BOOL
    _kernel32.CreateEventW.argtypes = [wintypes.LPVOID, wintypes.BOOL, wintypes.BOOL, wintypes.LPCWSTR]
    _kernel32.CreateEventW.restype = wintypes.HANDLE
    _kernel32.WriteFile.argtypes = [
        wintypes.HANDLE,
        wintypes.LPCVOID,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        ctypes.POINTER(_OVERLAPPED),
    ]
    _kernel32.WriteFile.restype = wintypes.BOOL
    _kernel32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    _kernel32.WaitForSingleObject.restype = wintypes.DWORD
    _kernel32.GetOverlappedResult.argtypes = [
        wintypes.HANDLE,
        ctypes.POINTER(_OVERLAPPED),
        ctypes.POINTER(wintypes.DWORD),
        wintypes.BOOL,
    ]
    _kernel32.GetOverlappedResult.restype = wintypes.BOOL
    _kernel32.CancelIoEx.argtypes = [wintypes.HANDLE, ctypes.POINTER(_OVERLAPPED)]
    _kernel32.CancelIoEx.restype = wintypes.BOOL
    _kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    _kernel32.CloseHandle.restype = wintypes.BOOL

    class _WinPipeTransport(_BaseTransport):
        def __init__(self, endpoint: str) -> None:
            flags = _FILE_FLAG_OVERLAPPED | _SECURITY_SQOS_PRESENT | _SECURITY_IDENTIFICATION
            access = _GENERIC_READ | _GENERIC_WRITE
            handle = _kernel32.CreateFileW(endpoint, access, 0, None, _OPEN_EXISTING, flags, None)
            if handle == _INVALID_HANDLE_VALUE:
                err = ctypes.get_last_error()
                if err == _ERROR_PIPE_BUSY and _kernel32.WaitNamedPipeW(endpoint, _WIN_PIPE_WAIT_MS):
                    handle = _kernel32.CreateFileW(endpoint, access, 0, None, _OPEN_EXISTING, flags, None)
                    err = ctypes.get_last_error() if handle == _INVALID_HANDLE_VALUE else 0
                if handle == _INVALID_HANDLE_VALUE:
                    raise OSError(err, "Cannot open dcc-buddy named pipe")
            self._handle: int | None = handle

        def write_frame(self, jsonl: str) -> None:
            if self._handle is None:
                raise OSError("Named pipe transport closed")
            data = jsonl.encode("utf-8")
            event = _kernel32.CreateEventW(None, True, False, None)
            if not event:
                raise OSError(ctypes.get_last_error(), "CreateEventW failed")
            try:
                ov = _OVERLAPPED()
                ov.hEvent = event
                written = wintypes.DWORD(0)
                ok = _kernel32.WriteFile(self._handle, data, len(data), ctypes.byref(written), ctypes.byref(ov))
                if not ok:
                    err = ctypes.get_last_error()
                    if err != _ERROR_IO_PENDING:
                        raise OSError(err, "WriteFile failed")
                    wait_rc = _kernel32.WaitForSingleObject(event, _WIN_WRITE_TIMEOUT_MS)
                    if wait_rc != _WAIT_OBJECT_0:
                        _kernel32.CancelIoEx(self._handle, ctypes.byref(ov))
                        raise TimeoutError("Timed out writing to dcc-buddy named pipe")
                    if not _kernel32.GetOverlappedResult(self._handle, ctypes.byref(ov), ctypes.byref(written), False):
                        raise OSError(ctypes.get_last_error(), "GetOverlappedResult failed")
            finally:
                _kernel32.CloseHandle(event)

        def close(self) -> None:
            if self._handle is not None:
                _kernel32.CloseHandle(self._handle)
                self._handle = None


class _UnixSocketTransport(_BaseTransport):
    def __init__(self, endpoint: str) -> None:
        af_unix = getattr(socket, "AF_UNIX", None)
        if af_unix is None:
            raise OSError("AF_UNIX not supported on this platform")
        sock = socket.socket(af_unix, socket.SOCK_STREAM)
        try:
            sock.settimeout(_POSIX_CONNECT_TIMEOUT_SECS)
            sock.connect(endpoint)
        except Exception:
            sock.close()
            raise
        self._sock: socket.socket | None = sock

    def write_frame(self, jsonl: str) -> None:
        if self._sock is None:
            raise OSError("Unix socket transport closed")
        self._sock.sendall(jsonl.encode("utf-8"))

    def close(self) -> None:
        if self._sock is not None:
            with contextlib.suppress(OSError):
                self._sock.close()
            self._sock = None


class _IpckitFrameTransport(_BaseTransport):
    """Adapter over native ``ipckit.LocalFrameStream`` when installed."""

    def __init__(self, stream: Any) -> None:
        self._stream = stream

    def write_frame(self, jsonl: str) -> None:
        if self._stream is None:
            raise OSError("ipckit stream closed")
        self._stream.write_all_timeout(jsonl.encode("utf-8"), _WIN_WRITE_TIMEOUT_MS)

    def close(self) -> None:
        if self._stream is not None:
            with contextlib.suppress(Exception):
                close_fn = getattr(self._stream, "close", None)
                if callable(close_fn):
                    close_fn()
            self._stream = None


def _connect_os_transport(endpoint: str) -> _BaseTransport:
    try:
        import ipckit as _ipckit  # type: ignore[import-not-found]

        frame_cls = getattr(_ipckit, "LocalFrameStream", None)
        if frame_cls is not None and hasattr(frame_cls, "connect"):
            connect_ms = _WIN_PIPE_WAIT_MS if sys.platform == "win32" else int(_POSIX_CONNECT_TIMEOUT_SECS * 1000)
            return _IpckitFrameTransport(frame_cls.connect(endpoint, connect_ms))
    except ImportError:
        pass
    except Exception as exc:
        raise OSError("ipckit LocalFrameStream connect failed") from exc

    if sys.platform == "win32":
        return _WinPipeTransport(endpoint)
    return _UnixSocketTransport(endpoint)


class _StdlibBuddyClient:
    """Zero-dependency non-blocking v2 JSONL client with background emit worker."""

    def __init__(
        self,
        *,
        endpoint: str | None = None,
        transport: _BaseTransport | None = None,
    ) -> None:
        self._endpoint = endpoint
        self._connected = transport is not None
        self._queue = None  # type: Optional[queue.Queue]
        if self._connected and transport is not None:
            q: queue.Queue = queue.Queue(maxsize=_QUEUE_CAPACITY)
            worker = threading.Thread(
                target=self._emit_worker,
                args=(transport, q),
                name="dcc-buddy-core-emit",
                daemon=True,
            )
            try:
                worker.start()
                self._queue = q
            except Exception:
                # Container pids.max exhaustion or restricted runtime: never raise!
                self._connected = False
                self._endpoint = None
                with contextlib.suppress(Exception):
                    transport.close()

    @classmethod
    def noop(cls) -> _StdlibBuddyClient:
        return cls()

    @classmethod
    def try_connect(cls, endpoint: str | None = None) -> _StdlibBuddyClient:
        try:
            if is_disabled_by_env():
                return cls.noop()
            target = endpoint if endpoint is not None else resolve_endpoint()
            transport = _connect_os_transport(target)
            return cls(endpoint=target, transport=transport)
        except Exception:
            return cls.noop()

    @property
    def is_connected(self) -> bool:
        return self._connected

    @property
    def endpoint(self) -> str | None:
        return self._endpoint

    def _emit_worker(self, transport: _BaseTransport, q: queue.Queue) -> None:
        while self._connected:
            try:
                frame = q.get(timeout=0.5)
            except queue.Empty:
                continue
            try:
                transport.write_frame(frame)
            except (OSError, TimeoutError):
                self._connected = False
                transport.close()
                break

    def emit(self, event: dict[str, Any]) -> bool:
        if not self._connected or self._queue is None:
            return False
        payload = {
            "cmd": "emit",
            "protocol_version": PROTOCOL_VERSION,
            "event": event,
        }
        try:
            frame = json.dumps(payload, separators=(",", ":"), allow_nan=False) + "\n"
            self._queue.put_nowait(frame)
            return True
        except (TypeError, ValueError, queue.Full):
            return False

    def close(self) -> None:
        self._connected = False


def _try_connect_external_sdk(endpoint: str | None = None) -> Any:
    """Return a connected ``dcc_buddy`` v2 client when installed, else ``None``."""
    try:
        import dcc_buddy as ext_buddy
    except ImportError:
        return None
    if getattr(ext_buddy, "PROTOCOL_VERSION", 1) < PROTOCOL_VERSION:
        return None
    client_cls = getattr(ext_buddy, "BuddyClient", None)
    if client_cls is None:
        return None
    try:
        if endpoint is not None and hasattr(client_cls, "try_connect"):
            return client_cls.try_connect(endpoint)
        if hasattr(client_cls, "try_connect"):
            return client_cls.try_connect()
    except Exception:
        return None
    return None


def _connect_client(endpoint: str | None = None) -> Any:
    if is_disabled_by_env():
        return _StdlibBuddyClient.noop()
    ext_client = _try_connect_external_sdk(endpoint)
    if ext_client is not None:
        return ext_client
    return _StdlibBuddyClient.try_connect(endpoint)


_CLIENT_LOCK = threading.Lock()
_CACHED_CLIENT: Any = None
_CACHED_ENV_KEY: tuple[str, str] | None = None
_FORCED_CLIENT: Any = None
_HAS_FORCED_CLIENT = False


def _current_env_key() -> tuple[str, str]:
    return (
        os.environ.get(ENV_ENDPOINT, ""),
        os.environ.get(ENV_DISABLE, ""),
    )


def get_buddy_client() -> Any:
    """Return the cached thread-safe buddy client (or headless no-op)."""
    global _CACHED_CLIENT, _CACHED_ENV_KEY
    if _HAS_FORCED_CLIENT:
        return _FORCED_CLIENT
    env_key = _current_env_key()
    client = _CACHED_CLIENT
    if client is not None and env_key == _CACHED_ENV_KEY:
        return client
    with _CLIENT_LOCK:
        if _HAS_FORCED_CLIENT:
            return _FORCED_CLIENT
        env_key = _current_env_key()
        if _CACHED_CLIENT is not None and env_key == _CACHED_ENV_KEY:
            return _CACHED_CLIENT
        _CACHED_CLIENT = _connect_client()
        _CACHED_ENV_KEY = env_key
        return _CACHED_CLIENT


def reset_buddy_client_for_tests() -> None:
    """Reset the cached singleton buddy client (for unit tests)."""
    global _CACHED_CLIENT, _CACHED_ENV_KEY, _FORCED_CLIENT, _HAS_FORCED_CLIENT
    with _CLIENT_LOCK:
        if _CACHED_CLIENT is not None and hasattr(_CACHED_CLIENT, "close"):
            with contextlib.suppress(Exception):
                _CACHED_CLIENT.close()
        _CACHED_CLIENT = None
        _CACHED_ENV_KEY = None
        _FORCED_CLIENT = None
        _HAS_FORCED_CLIENT = False


def set_buddy_client_for_tests(client: Any) -> None:
    """Install a custom mock/test client for deterministic unit testing."""
    global _FORCED_CLIENT, _HAS_FORCED_CLIENT
    with _CLIENT_LOCK:
        _FORCED_CLIENT = client
        _HAS_FORCED_CLIENT = True


def _safe_emit(build_event: Callable[[], dict[str, Any]]) -> bool:
    """Fast-short-circuit emit that never builds payloads when disconnected/disabled."""
    try:
        if is_disabled_by_env():
            return False
        client = get_buddy_client()
        if client is None or not getattr(client, "is_connected", False):
            return False
        event = build_event()
        return bool(client.emit(event))
    except Exception:
        return False


def emit(event: dict[str, Any]) -> bool:
    """Fire-and-forget emit of a raw v2 ``BuddyEvent`` dictionary."""
    if not isinstance(event, dict):
        return False
    return _safe_emit(lambda: event)


def session_start(
    session: str,
    *,
    role: str = "lead",
    label: str | None = None,
    parent: str | None = None,
    dcc_type: str | None = None,
    target: dict[str, Any] | None = None,
) -> bool:
    """Emit a RFC-0002 v2 ``SessionStart`` event."""
    norm_role = role if role in VALID_ROLES else "lead"
    return _safe_emit(
        lambda: _clean_dict(
            {
                "type": "session_start",
                "session": str(session),
                "role": norm_role,
                "parent": parent,
                "label": label or str(session),
                "dcc_type": dcc_type,
                "target": target,
            }
        )
    )


def session_end(session: str) -> bool:
    """Emit a RFC-0002 v2 ``SessionEnd`` event."""
    return _safe_emit(
        lambda: {
            "type": "session_end",
            "session": str(session),
        }
    )


def emit_status(
    session: str,
    status: str,
    *,
    detail: str | None = None,
    progress: float | None = None,
    target: dict[str, Any] | None = None,
) -> bool:
    """Emit a RFC-0002 v2 ``Status`` event (``idle|capture|search|busy|connecting|done|failed``)."""
    norm_status = str(status).strip().lower()
    if norm_status not in VALID_STATUSES:
        norm_status = "idle"
    clamped_progress: float | None = None
    if progress is not None:
        try:
            val = float(progress)
        except (TypeError, ValueError):
            val = float("nan")
        if math.isfinite(val):
            clamped_progress = max(0.0, min(1.0, val))
    return _safe_emit(
        lambda: _clean_dict(
            {
                "type": "status",
                "session": str(session),
                "status": norm_status,
                "detail": detail,
                "progress": clamped_progress,
                "target": target,
            }
        )
    )


def emit_orav(
    session: str,
    phase: str,
    *,
    ok: bool | None = None,
    detail: str | None = None,
    target: dict[str, Any] | None = None,
) -> bool:
    """Emit a RFC-0002 v2 ``Orav`` event (``observe|reflect|act|verify``)."""
    norm_phase = str(phase).strip().lower()
    if norm_phase not in VALID_ORAV_PHASES:
        norm_phase = "act"
    return _safe_emit(
        lambda: _clean_dict(
            {
                "type": "orav",
                "session": str(session),
                "phase": norm_phase,
                "ok": ok,
                "detail": detail,
                "target": target,
            }
        )
    )


def focus(session: str, target: dict[str, Any]) -> bool:
    """Emit a RFC-0002 v2 ``Focus`` event."""
    return _safe_emit(
        lambda: {
            "type": "focus",
            "session": str(session),
            "target": dict(target),
        }
    )


def dcc_buddy_emit(
    event_or_status: Any,
    *,
    session: str | None = None,
    role: str = "lead",
    label: str | None = None,
    dcc_type: str | None = None,
    detail: str | None = None,
    progress: float | None = None,
    parent: str | None = None,
    target: dict[str, Any] | None = None,
) -> bool:
    """Emit a v2 buddy event or status from adapters' cook/render loops.

    Accepts either a raw v2 ``BuddyEvent`` dictionary or a status string
    (``"busy"``, ``"done"``, ``"failed"``, ``"idle"``, ``"capture"``,
    ``"search"``, ``"connecting"``). Never blocks or raises.
    """
    if isinstance(event_or_status, dict):
        return emit(event_or_status)
    resolved_session = session or _default_session_id(dcc_type or "dcc")
    norm = str(event_or_status).strip().lower()
    if norm == "session_start":
        return session_start(
            resolved_session,
            role=role,
            label=label,
            parent=parent,
            dcc_type=dcc_type,
            target=target,
        )
    if norm == "session_end":
        return session_end(resolved_session)
    return emit_status(
        resolved_session,
        norm,
        detail=detail,
        progress=progress,
        target=target,
    )


class BuddyBridgeHelper:
    """Adapter-facing facade exported as ``dcc_buddy``."""

    @property
    def is_connected(self) -> bool:
        try:
            if is_disabled_by_env():
                return False
            client = get_buddy_client()
            return bool(getattr(client, "is_connected", False))
        except Exception:
            return False

    def __call__(self, event_or_status: Any, **kwargs: Any) -> bool:
        return dcc_buddy_emit(event_or_status, **kwargs)

    def emit(self, event: dict[str, Any]) -> bool:
        return emit(event)

    def session_start(
        self,
        session: str,
        *,
        role: str = "lead",
        label: str | None = None,
        parent: str | None = None,
        dcc_type: str | None = None,
        target: dict[str, Any] | None = None,
    ) -> bool:
        return session_start(
            session,
            role=role,
            label=label,
            parent=parent,
            dcc_type=dcc_type,
            target=target,
        )

    def session_end(self, session: str) -> bool:
        return session_end(session)

    def status(
        self,
        session: str,
        status: str,
        *,
        detail: str | None = None,
        progress: float | None = None,
        target: dict[str, Any] | None = None,
    ) -> bool:
        return emit_status(session, status, detail=detail, progress=progress, target=target)

    def orav(
        self,
        session: str,
        phase: str,
        *,
        ok: bool | None = None,
        detail: str | None = None,
        target: dict[str, Any] | None = None,
    ) -> bool:
        return emit_orav(session, phase, ok=ok, detail=detail, target=target)

    def focus(self, session: str, target: dict[str, Any]) -> bool:
        return focus(session, target)


dcc_buddy = BuddyBridgeHelper()

__all__ = [
    "DEFAULT_ENDPOINT",
    "ENV_DISABLE",
    "ENV_ENDPOINT",
    "PROTOCOL_VERSION",
    "VALID_ORAV_PHASES",
    "VALID_ROLES",
    "VALID_STATUSES",
    "BuddyBridgeHelper",
    "dcc_buddy",
    "dcc_buddy_emit",
    "emit",
    "emit_orav",
    "emit_status",
    "focus",
    "get_buddy_client",
    "is_disabled_by_env",
    "reset_buddy_client_for_tests",
    "resolve_endpoint",
    "session_end",
    "session_start",
    "set_buddy_client_for_tests",
]
