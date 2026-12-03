r"""Universal in-DCC JSON-line TCP dispatcher driven by the Qt event loop.

The same module installs into Maya, Houdini, 3ds Max, Nuke, Cinema 4D,
Substance Painter, Mari — any DCC that ships a Qt binding (PySide2 /
PySide6 / PyQt5 / PyQt6 are all probed). The Rust sidecar speaks to
this server over the ``qtserver://`` URI scheme defined in
``dcc_mcp_host_rpc::qtserver``.

Why this design solves the in-DCC fragility problems
====================================================

The previous baseline (``commandPort`` + line-oriented Python eval) had
three structural failure modes that no amount of plug-in hardening
could fully paper over:

1. **Single-flight** — one in-flight request at a time per port; a
   slow request blocks every other gateway caller.
2. **Modal dialog leak** — any uncaught Python exception inside the
   eval bubbles up to ``maya.utils.executeDeferred`` / DCC dialog
   code, freezing the UI on a "File error" or "Stack trace" modal.
3. **PyO3-tokio runtime contention** — the embedded MCP HTTP server
   competes with the DCC's main thread for scheduler attention.

Running an in-DCC ``QTcpServer`` cooperatively on the host's Qt event
loop addresses all three:

* ``QTcpServer`` accepts many concurrent connections; each connection
  is a small per-socket state machine driven by ``readyRead`` signals.
* Every request is wrapped in a single per-handler ``try/except`` —
  failures return a structured JSON envelope, never propagate to
  dialog code.
* The dispatcher runs on the DCC's own main thread (the only thread
  that can safely touch the host scene), but it gives that thread
  *up* between requests via the standard Qt event-loop tick. The
  Rust sidecar has its own tokio runtime and never competes.

Wire protocol
=============

One JSON object per ``\\n``-terminated line in each direction.

Request::

    {"id": "req-1", "method": "execute", "params": {"code": "1+2"}}

Successful response::

    {"id": "req-1", "result": {"value": 3}}

Error response::

    {"id": "req-1",
     "error": {"code": "handler-exception",
               "message": "ZeroDivisionError: division by zero",
               "traceback": "Traceback (...)"}}

Built-in handlers
=================

``ping``
    Cheap health check. Returns ``{"pong": True, "version": ...}``.

``execute``
    Runs arbitrary Python via :func:`ast.parse` + :func:`compile`. If
    the source ends in an expression statement, that expression is
    evaluated as the result; everything before runs as a side-effect
    body. ``params.result_type`` selects between ``"value"`` (default,
    JSON-serialisable representation) and ``"repr"`` (``repr(value)``)
    for non-JSON-serialisable objects.

``get_session_info``
    Returns Python version, executable path, Qt binding name, and the
    dispatcher version string.

``install_stream_capture`` / ``get_buffered_output``
    Tee ``sys.stdout`` / ``sys.stderr`` into an internal buffer so
    follow-up calls can read everything the DCC printed (Maya
    "Script Editor" output, ``print`` statements, etc.).

``create_module``
    Synthesise a Python module from a source string. Used so the
    sidecar can install per-DCC dispatcher extensions (Maya-specific
    helpers, Houdini ``hou`` wrappers, …) without requiring a
    ``.py`` file on disk. Idempotent on ``version`` match.
"""


# JSON envelope; broad ``except`` is the whole point of this dispatcher.

import ast
from collections import deque
import contextlib
import json
import sys
import threading
import traceback
import types

DISPATCHER_VERSION = "1"
DEFAULT_CAPTURE_BUFFER_CHARS = 1024 * 1024
MAX_CLIENT_BUFFER_BYTES = 16 * 1024 * 1024

__all__ = [
    "DISPATCHER_VERSION",
    "QtCommandServer",
    "ServerHandle",
    "current_server",
    "start_qt_server",
    "stop_qt_server",
]

# Tracks the singleton server so :func:`start_qt_server` is idempotent
# and the bootstrap path can reconnect to an existing instance.
_singleton: dict = {"server": None}
_singleton_lock = threading.Lock()


class ServerHandle(dict):
    """Dict-compatible public handle returned by :func:`start_qt_server`.

    The Rust ``qtserver://`` bootstrap still serialises the return value with
    ``json.dumps`` inside legacy DCC command ports, so this handle intentionally
    remains a mapping. Adapter Python can use the richer property/``close``
    surface without forking the dispatcher implementation.
    """

    def __init__(self, server, reused=False):
        self._server = server
        super().__init__(
            {
                "host": server.host,
                "port": server.port,
                "url": server.url,
                "qt_binding": server.qt_binding,
                "dispatcher_version": DISPATCHER_VERSION,
                "reused": bool(reused),
            }
        )

    @property
    def host(self):
        return self["host"]

    @property
    def port(self):
        return self["port"]

    @property
    def url(self):
        return self["url"]

    @property
    def qt_binding(self):
        return self["qt_binding"]

    @property
    def reused(self):
        return self["reused"]

    @property
    def server(self):
        return self._server

    def close(self):
        """Stop the underlying singleton server if this handle owns it."""
        with _singleton_lock:
            if _singleton.get("server") is self._server:
                _singleton["server"] = None
        self._server.stop()
        self["closed"] = True


def _import_qt():
    """Return ``(QtCore, QtNetwork, binding_name)`` using the first Qt binding that loads.

    Order is PySide6 → PySide2 → PyQt6 → PyQt5 so newer DCCs (Maya
    2024+, Houdini 20+) prefer PySide6 while older ones (Maya
    2022/2023) fall back to PySide2.
    """
    last_error = None
    for module_name in ("PySide6", "PySide2", "PyQt6", "PyQt5"):
        try:
            qt_core = __import__(module_name + ".QtCore", fromlist=["QtCore"])
            qt_network = __import__(module_name + ".QtNetwork", fromlist=["QtNetwork"])
            return qt_core, qt_network, module_name
        except ImportError as exc:
            last_error = exc
            continue
    raise ImportError(f"no Qt binding available — tried PySide6/PySide2/PyQt6/PyQt5; last error: {last_error}")


class _BoundedTextBuffer:
    """Thread-safe ring buffer of captured output capped by character count."""

    def __init__(self, max_chars=DEFAULT_CAPTURE_BUFFER_CHARS):
        if max_chars <= 0:
            raise ValueError("max_chars must be > 0")
        self._max_chars = int(max_chars)
        self._chunks = deque()
        self._size = 0
        self._lock = threading.Lock()

    def write(self, data):
        if not data:
            return 0
        text = str(data)
        length = len(text)
        with self._lock:
            if length >= self._max_chars:
                self._chunks.clear()
                tail = text[-self._max_chars :]
                self._chunks.append(tail)
                self._size = len(tail)
                return length
            self._chunks.append(text)
            self._size += length
            while self._size > self._max_chars and self._chunks:
                overflow = self._size - self._max_chars
                head = self._chunks[0]
                if len(head) <= overflow:
                    self._chunks.popleft()
                    self._size -= len(head)
                else:
                    self._chunks[0] = head[overflow:]
                    self._size -= overflow
        return length

    def flush(self):
        return None

    def getvalue(self):
        with self._lock:
            return "".join(self._chunks)

    def drain(self):
        with self._lock:
            text = "".join(self._chunks)
            self._chunks.clear()
            self._size = 0
            return text


class _Tee:
    """Tee a write stream to many sinks.

    Tolerates broken sinks so a closed DCC console can never break a
    buffered-output read.
    """

    def __init__(self, *streams):
        self._streams = streams

    def write(self, data):
        for stream in self._streams:
            with contextlib.suppress(Exception):
                stream.write(data)

    def flush(self):
        for stream in self._streams:
            with contextlib.suppress(Exception):
                stream.flush()

    def isatty(self):
        return False


class _DispatchRegistry:
    """Mutable per-server registry of method handlers.

    Lives outside :class:`QtCommandServer` so the dispatch table can be
    unit-tested in isolation (no Qt event loop required) and so a
    fresh server instance always starts from a deterministic baseline.
    """

    def __init__(
        self,
        dispatch_handler=None,
        session_info_provider=None,
        stream_capture=None,
        logger=None,
        max_capture_chars=DEFAULT_CAPTURE_BUFFER_CHARS,
    ):
        self._dispatch_handler = dispatch_handler
        self._session_info_provider = session_info_provider
        self._stream_capture = stream_capture
        self._logger = logger
        self._handlers = {
            "ping": self._ping,
            "dispatch": self._dispatch,
            "execute": self._execute,
            "get_session_info": self._get_session_info,
            "install_stream_capture": self._install_stream_capture,
            "get_buffered_output": self._get_buffered_output,
            "create_module": self._create_module,
        }
        self._exec_globals: dict = {"__name__": "__dcc_qt_dispatcher__"}
        self._captured = _BoundedTextBuffer(max_chars=max_capture_chars)
        self._capture_active = False
        self._stdout_orig = sys.stdout
        self._stderr_orig = sys.stderr
        self._stdout_tee = None
        self._stderr_tee = None

    def register(self, method, handler):
        """Install an extension handler.

        Used by tests and adapter bootstrap so DCC-specific methods
        can ride the same wire.
        """
        self._handlers[method] = handler
        if method == "dispatch":
            self._dispatch_handler = handler

    def configure(
        self,
        dispatch_handler=None,
        session_info_provider=None,
        stream_capture=None,
        logger=None,
    ):
        """Refresh optional adapter hooks on an already-running server."""
        if dispatch_handler is not None:
            self.register("dispatch", dispatch_handler)
        if session_info_provider is not None:
            self._session_info_provider = session_info_provider
        if stream_capture is not None:
            self._stream_capture = stream_capture
        if logger is not None:
            self._logger = logger

    def dispatch(self, method, params):
        """Look up ``method``, invoke its handler with ``params``, return an envelope.

        The outcome is wrapped in a ``{"result": ...}`` or
        ``{"error": ...}`` envelope. Never raises.
        """
        handler = self._handlers.get(method)
        if handler is None:
            return {
                "error": {
                    "code": "unknown-method",
                    "message": f"unknown method {method!r}",
                }
            }
        try:
            return {"result": handler(params or {})}
        except Exception as exc:
            return {
                "error": {
                    "code": "handler-exception",
                    "message": f"{exc.__class__.__name__}: {exc}",
                    "traceback": traceback.format_exc(),
                }
            }

    # ── builtin handlers ───────────────────────────────────────────

    def _ping(self, _params):
        return {"pong": True, "version": DISPATCHER_VERSION}

    def _dispatch(self, params):
        if self._dispatch_handler is None:
            raise RuntimeError("no dispatch_handler registered")
        return self._dispatch_handler(params or {})

    def _execute_core(self, params):
        code = params.get("code", "")
        if not isinstance(code, str):
            raise TypeError("`code` must be a string")
        result_type = (params.get("result_type") or "value").lower()
        tree = ast.parse(code, filename="<dcc-execute>", mode="exec")
        last_expr = None
        if tree.body and isinstance(tree.body[-1], ast.Expr):
            last_expr = tree.body[-1].value
            tree.body = tree.body[:-1]
        exec(
            compile(tree, "<dcc-execute>", "exec"),
            self._exec_globals,
        )
        if last_expr is None:
            return None, "void", True
        value = eval(
            compile(ast.Expression(body=last_expr), "<dcc-execute>", "eval"),
            self._exec_globals,
        )
        return value, result_type, False

    def _execute(self, params):
        value, result_type, is_void = self._execute_core(params)
        if is_void:
            return {"value": None, "result_type": "void"}
        if result_type == "repr":
            return {"value": repr(value), "result_type": "repr"}
        if isinstance(value, (type(None), bool, int, float, str)):
            return {"value": value, "result_type": "value"}
        # default "value": be liberal — fall back to repr for objects
        # that aren't JSON-serialisable so the gateway never sees a
        # serialisation error from this surface.
        try:
            json.dumps(value)
            serialised = value
        except (TypeError, ValueError):
            serialised = repr(value)
        return {"value": serialised, "result_type": "value"}

    def dispatch_wire_bytes(self, request_id, method, params):
        """Dispatch *method* and return a single-encoded JSON-line ``bytes`` frame."""
        if method == "execute" and self._handlers.get("execute") == self._execute:
            try:
                value, result_type, is_void = self._execute_core(params or {})
                if is_void:
                    payload = {"id": request_id, "result": {"value": None, "result_type": "void"}}
                    return json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
                if result_type == "repr":
                    payload = {"id": request_id, "result": {"value": repr(value), "result_type": "repr"}}
                    return json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
                if isinstance(value, (type(None), bool, int, float, str)):
                    payload = {"id": request_id, "result": {"value": value, "result_type": "value"}}
                    return json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
                try:
                    value_json = json.dumps(value, ensure_ascii=False)
                except (TypeError, ValueError):
                    value_json = json.dumps(repr(value), ensure_ascii=False)
                id_json = json.dumps(request_id, ensure_ascii=False)
                envelope = '{"id":' + id_json + ',"result":{"value":' + value_json + ',"result_type":"value"}}'
                return envelope.encode("utf-8") + b"\n"
            except Exception as exc:
                outcome = {
                    "error": {
                        "code": "handler-exception",
                        "message": f"{exc.__class__.__name__}: {exc}",
                        "traceback": traceback.format_exc(),
                    }
                }
                payload = {"id": request_id}
                payload.update(outcome)
                return json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
        outcome = self.dispatch(method, params)
        payload = {"id": request_id}
        payload.update(outcome)
        return json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"

    def _get_session_info(self, _params):
        info = {
            "python_version": sys.version,
            "executable": sys.executable,
            "platform": sys.platform,
            "dispatcher_version": DISPATCHER_VERSION,
        }
        if self._session_info_provider is not None:
            extra = self._session_info_provider()
            if not isinstance(extra, dict):
                raise TypeError("session_info_provider must return a dict")
            info.update(extra)
        return info

    def _install_stream_capture(self, _params):
        if self._stream_capture is not None:
            installer = getattr(self._stream_capture, "install", None)
            if installer is None:
                raise TypeError("stream_capture must expose install()")
            return installer()
        if self._capture_active:
            return {"installed": False, "reused": True}
        self._stdout_orig = sys.stdout
        self._stderr_orig = sys.stderr
        self._captured.drain()
        self._stdout_tee = _Tee(self._stdout_orig, self._captured)
        self._stderr_tee = _Tee(self._stderr_orig, self._captured)
        sys.stdout = self._stdout_tee
        sys.stderr = self._stderr_tee
        self._capture_active = True
        return {"installed": True}

    def restore_stream_capture(self):
        """Restore ``sys.stdout`` / ``sys.stderr`` if installed by this registry."""
        if not self._capture_active:
            return False
        if sys.stdout is self._stdout_tee:
            sys.stdout = self._stdout_orig
        if sys.stderr is self._stderr_tee:
            sys.stderr = self._stderr_orig
        self._stdout_tee = None
        self._stderr_tee = None
        self._capture_active = False
        return True

    def _get_buffered_output(self, params):
        if self._stream_capture is not None:
            getter = getattr(self._stream_capture, "get_buffered_output", None)
            if getter is None:
                raise TypeError("stream_capture must expose get_buffered_output(params)")
            return getter(params or {})
        text = self._captured.drain() if params.get("drain", True) else self._captured.getvalue()
        return {"output": text}

    def _create_module(self, params):
        name = params.get("name")
        source = params.get("source")
        if not isinstance(name, str) or not name:
            raise ValueError("`name` must be a non-empty string")
        if not isinstance(source, str):
            raise TypeError("`source` must be a string")
        version = params.get("version") or ""
        existing = sys.modules.get(name)
        if existing is not None and getattr(existing, "__dcc_mcp_module_version__", None) == version and version:
            return {"installed": False, "reused": True, "name": name, "version": version}
        module = types.ModuleType(name)
        module.__file__ = f"<dcc-mcp-create-module:{name}>"
        if version:
            module.__dcc_mcp_module_version__ = version
        exec(
            compile(source, module.__file__, "exec"),
            module.__dict__,
        )
        sys.modules[name] = module
        return {"installed": True, "name": name, "version": version}


class QtCommandServer:
    r"""JSON-line ``QTcpServer`` cooperatively scheduled on the Qt main thread.

    Multi-client; per-connection ``bytearray`` buffers accumulate
    incoming bytes until a ``\n`` boundary, at which point one full
    request is dispatched.
    """

    def __init__(
        self,
        port=0,
        host="127.0.0.1",
        dispatch_handler=None,
        session_info_provider=None,
        stream_capture=None,
        logger=None,
        max_client_buffer_bytes=MAX_CLIENT_BUFFER_BYTES,
    ):
        if max_client_buffer_bytes <= 0:
            raise ValueError("max_client_buffer_bytes must be > 0")
        qt_core, qt_network, binding = _import_qt()
        self._QtCore = qt_core
        self._QtNetwork = qt_network
        self._qt_binding = binding
        self._logger = logger
        self._max_client_buffer_bytes = int(max_client_buffer_bytes)
        self._server = qt_network.QTcpServer()
        addr = qt_network.QHostAddress(host)
        if not self._server.listen(addr, port):
            raise RuntimeError(f"QTcpServer.listen({host}:{port}) failed: {self._server.errorString()}")
        self._actual_host = host
        self._actual_port = int(self._server.serverPort())
        self._registry = _DispatchRegistry(
            dispatch_handler=dispatch_handler,
            session_info_provider=session_info_provider,
            stream_capture=stream_capture,
            logger=logger,
        )
        self._clients: dict = {}
        self._server.newConnection.connect(self._on_new_connection)
        self._timer = qt_core.QTimer()
        self._timer.timeout.connect(self._drain_all)
        self._timer.start(50)

    @property
    def host(self):
        return self._actual_host

    @property
    def port(self):
        return self._actual_port

    @property
    def url(self):
        return f"qtserver://{self.host}:{self.port}"

    @property
    def qt_binding(self):
        return self._qt_binding

    @property
    def registry(self):
        return self._registry

    def stop(self):
        with contextlib.suppress(Exception):
            self._timer.stop()
        with contextlib.suppress(Exception):
            self._registry.restore_stream_capture()
        for sock in list(self._clients):
            with contextlib.suppress(Exception):
                sock.disconnectFromHost()
        self._clients.clear()
        with contextlib.suppress(Exception):
            self._server.close()

    def _on_new_connection(self):
        while self._server.hasPendingConnections():
            sock = self._server.nextPendingConnection()
            self._clients[sock] = bytearray()
            sock.readyRead.connect(lambda bound=sock: self._on_ready_read(bound))
            sock.disconnected.connect(lambda bound=sock: self._on_disconnected(bound))

    def _on_disconnected(self, sock):
        self._clients.pop(sock, None)
        with contextlib.suppress(Exception):
            sock.deleteLater()

    def _on_ready_read(self, sock):
        if sock not in self._clients:
            return
        try:
            chunk = bytes(sock.readAll())
        except Exception:
            return
        if not chunk:
            return
        buffer = self._clients[sock]
        if len(buffer) + len(chunk) > self._max_client_buffer_bytes:
            buffer.clear()
            self._send(
                sock,
                {
                    "id": None,
                    "error": {
                        "code": "buffer-overflow",
                        "message": (
                            f"client read buffer exceeded {self._max_client_buffer_bytes} bytes "
                            "without a newline delimiter"
                        ),
                    },
                },
            )
            with contextlib.suppress(Exception):
                sock.disconnectFromHost()
            return
        buffer.extend(chunk)
        while True:
            try:
                idx = buffer.index(0x0A)  # newline byte
            except ValueError:
                break
            line = bytes(buffer[:idx])
            del buffer[: idx + 1]
            if line.endswith(b"\r"):
                line = line[:-1]
            self._handle_line(sock, line)

    def _drain_all(self):
        for sock in list(self._clients):
            try:
                if sock.bytesAvailable() > 0:
                    self._on_ready_read(sock)
            except Exception:
                pass

    def _handle_line(self, sock, raw):
        try:
            request = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            self._send(
                sock,
                {
                    "id": None,
                    "error": {
                        "code": "parse-error",
                        "message": f"{exc.__class__.__name__}: {exc}",
                    },
                },
            )
            return
        request_id = request.get("id")
        method = request.get("method", "")
        params = request.get("params") or {}
        try:
            encoded = self._registry.dispatch_wire_bytes(request_id, method, params)
        except (TypeError, ValueError) as exc:
            self._send(
                sock,
                {
                    "id": request_id,
                    "error": {
                        "code": "encode-error",
                        "message": f"{exc.__class__.__name__}: {exc}",
                    },
                },
            )
            return
        self._send_bytes(sock, encoded)

    def _send_bytes(self, sock, encoded):
        try:
            sock.write(encoded)
            sock.flush()
        except Exception:
            # Best-effort write — a closed socket is removed by the
            # ``disconnected`` signal handler and we should not poison
            # the dispatcher with a console traceback.
            pass

    def _send(self, sock, payload):
        try:
            encoded = json.dumps(payload, ensure_ascii=False).encode("utf-8") + b"\n"
        except (TypeError, ValueError) as exc:
            # Re-encode failure to a parse-error so the wire never
            # gets stuck mid-message.
            encoded = (
                json.dumps(
                    {
                        "id": payload.get("id"),
                        "error": {
                            "code": "encode-error",
                            "message": f"{exc.__class__.__name__}: {exc}",
                        },
                    }
                ).encode("utf-8")
                + b"\n"
            )
        self._send_bytes(sock, encoded)


def start_qt_server(
    port=0,
    host="127.0.0.1",
    *,
    dispatch_handler=None,
    session_info_provider=None,
    stream_capture=None,
    logger=None,
):
    """Start (or reuse) the singleton :class:`QtCommandServer`.

    Returns a dict-compatible :class:`ServerHandle` exposing ``port``, ``url``
    and ``close()`` while preserving the historical JSON-serialisable mapping
    shape consumed by the Rust ``qtserver://`` bootstrap.
    """
    with _singleton_lock:
        server = _singleton["server"]
        reused = server is not None
        if not reused:
            server = QtCommandServer(
                port=port,
                host=host,
                dispatch_handler=dispatch_handler,
                session_info_provider=session_info_provider,
                stream_capture=stream_capture,
                logger=logger,
            )
            _singleton["server"] = server
        elif any(hook is not None for hook in (dispatch_handler, session_info_provider, stream_capture, logger)):
            server.registry.configure(
                dispatch_handler=dispatch_handler,
                session_info_provider=session_info_provider,
                stream_capture=stream_capture,
                logger=logger,
            )
            if logger is not None:
                server._logger = logger
    return ServerHandle(server, reused=reused)


def stop_qt_server():
    """Tear down the singleton server, if any. Idempotent."""
    with _singleton_lock:
        server = _singleton.get("server")
        _singleton["server"] = None
    if server is not None:
        server.stop()
    return {"stopped": server is not None}


def current_server():
    """Return the singleton server instance, or ``None``.

    Public so Maya plug-ins can introspect runtime state for
    diagnostics.
    """
    return _singleton.get("server")
