"""Tests for DCC-Link adapter Python bindings (DccLinkFrame, IpcChannelAdapter, etc.)."""

from __future__ import annotations

import os
import pathlib
import socket
import struct
import tempfile
import threading
import time

import pytest

from dcc_mcp_core import DccLinkFrame
from dcc_mcp_core import GracefulIpcChannelAdapter
from dcc_mcp_core import IpcChannelAdapter
from dcc_mcp_core import SocketServerAdapter

# ── DccLinkFrame ──────────────────────────────────────────────────────────────


class TestDccLinkFrame:
    """Tests for DccLinkFrame construction, encode/decode round-trip."""

    def test_create_with_body(self) -> None:
        frame = DccLinkFrame(msg_type=1, seq=42, body=b"hello")
        assert frame.version == 1
        assert frame.msg_type == 1
        assert frame.seq == 42
        assert frame.body == b"hello"

    def test_create_without_body(self) -> None:
        frame = DccLinkFrame(msg_type=2, seq=0)
        assert frame.body == b""

    def test_rejects_invalid_msg_type(self) -> None:
        with pytest.raises(ValueError, match="unknown DccLinkType"):
            DccLinkFrame(msg_type=255, seq=0)

    def test_rejects_unsupported_protocol_version(self) -> None:
        with pytest.raises(ValueError, match="unsupported DCC-Link protocol version"):
            DccLinkFrame(msg_type=1, seq=0, version=2)

    def test_encode_decode_roundtrip(self) -> None:
        frame = DccLinkFrame(msg_type=1, seq=99, body=b"\x01\x02\x03")
        encoded = frame.encode()
        assert isinstance(encoded, bytes)
        decoded = DccLinkFrame.decode(encoded)
        assert decoded.msg_type == 1
        assert decoded.version == 1
        assert decoded.seq == 99
        assert decoded.body == b"\x01\x02\x03"

    def test_legacy_frame_roundtrip(self) -> None:
        frame = DccLinkFrame(msg_type=2, seq=7, body=b"legacy", version=0)
        encoded = frame.encode()
        assert encoded[4] == 2
        decoded = DccLinkFrame.decode(encoded)
        assert decoded.version == 0
        assert decoded.encode() == encoded

    def test_repr(self) -> None:
        frame = DccLinkFrame(msg_type=1, seq=0, body=b"abc")
        assert "DccLinkFrame" in repr(frame)
        assert "3 bytes" in repr(frame)


# ── IpcChannelAdapter ─────────────────────────────────────────────────────────


class TestIpcChannelAdapter:
    """Tests for IpcChannelAdapter create/connect/send/recv."""

    def test_create(self) -> None:
        name = f"test-ipc-create-{os.getpid()}-{id(object())}"
        server = IpcChannelAdapter.create(name)
        assert server is not None

    def test_send_recv_roundtrip(self) -> None:
        name = f"test-ipc-send-{os.getpid()}-{id(object())}"
        server = IpcChannelAdapter.create(name)
        clients: list[IpcChannelAdapter] = []

        def client_connect() -> None:
            clients.append(IpcChannelAdapter.connect(name))

        t = threading.Thread(target=client_connect, daemon=True)
        t.start()

        server.wait_for_client()
        t.join(timeout=5)
        assert len(clients) == 1
        client = clients[0]

        call_frame = DccLinkFrame(msg_type=1, seq=1, body=b"maya.create_sphere")
        client.send_frame(call_frame)
        got_call = server.recv_frame()
        assert got_call is not None
        assert got_call.seq == 1
        assert got_call.body == b"maya.create_sphere"

        reply_frame = DccLinkFrame(msg_type=2, seq=1, body=b"houdini.ok")
        server.send_frame(reply_frame)
        got_reply = client.recv_frame()
        assert got_reply is not None
        assert got_reply.seq == 1
        assert got_reply.body == b"houdini.ok"

    def test_full_duplex_concurrent_send_recv_and_gil_release(self) -> None:
        name = f"test-ipc-duplex-{os.getpid()}-{id(object())}"
        server = IpcChannelAdapter.create(name)
        clients: list[IpcChannelAdapter] = []

        gil_ticks = 0
        stop_ticks = threading.Event()

        def ticker() -> None:
            nonlocal gil_ticks
            while not stop_ticks.is_set():
                gil_ticks += 1
                time.sleep(0.002)

        ticker_thread = threading.Thread(target=ticker, daemon=True)
        ticker_thread.start()

        def client_connect() -> None:
            time.sleep(0.04)
            clients.append(IpcChannelAdapter.connect(name))

        t = threading.Thread(target=client_connect, daemon=True)
        ticks_before_wait = gil_ticks
        t.start()
        server.wait_for_client()
        t.join(timeout=5)
        assert gil_ticks > ticks_before_wait, "GIL must be released during wait_for_client"
        assert len(clients) == 1
        client = clients[0]

        recv_results: list[DccLinkFrame | None] = []
        recv_ready = threading.Event()

        def server_recv() -> None:
            recv_ready.set()
            recv_results.append(server.recv_frame())

        recv_thread = threading.Thread(target=server_recv, daemon=True)
        recv_thread.start()

        assert recv_ready.wait(timeout=2)
        time.sleep(0.03)
        ticks_before = gil_ticks
        time.sleep(0.05)
        assert gil_ticks > ticks_before, "GIL must be released while recv_frame is blocked"

        # Send concurrently on server while server.recv_frame() is blocked.
        push_frame = DccLinkFrame(msg_type=6, seq=42, body=b"blender-scene-sync")
        server.send_frame(push_frame)
        got_push = client.recv_frame()
        assert got_push is not None
        assert got_push.seq == 42
        assert got_push.body == b"blender-scene-sync"

        # Now send from client to unblock server.recv_frame().
        client.send_frame(DccLinkFrame(msg_type=1, seq=43, body=b"maya-eval"))
        recv_thread.join(timeout=5)
        stop_ticks.set()
        ticker_thread.join(timeout=2)

        assert not recv_thread.is_alive()
        assert len(recv_results) == 1
        assert recv_results[0] is not None
        assert recv_results[0].seq == 43
        assert recv_results[0].body == b"maya-eval"

        # Concurrent bidirectional stress burst (50 frames each way).
        count = 50
        server_received: list[int] = []
        client_received: list[int] = []
        errors: list[Exception] = []

        def server_writer() -> None:
            try:
                for i in range(count):
                    server.send_frame(DccLinkFrame(msg_type=6, seq=i, body=b"s2c"))
            except Exception as exc:
                errors.append(exc)

        def client_writer() -> None:
            try:
                for i in range(count):
                    client.send_frame(DccLinkFrame(msg_type=1, seq=1000 + i, body=b"c2s"))
            except Exception as exc:
                errors.append(exc)

        def server_reader() -> None:
            try:
                for _ in range(count):
                    f = server.recv_frame()
                    if f is not None:
                        server_received.append(f.seq)
            except Exception as exc:
                errors.append(exc)

        def client_reader() -> None:
            try:
                for _ in range(count):
                    f = client.recv_frame()
                    if f is not None:
                        client_received.append(f.seq)
            except Exception as exc:
                errors.append(exc)

        threads = [
            threading.Thread(target=server_writer),
            threading.Thread(target=client_writer),
            threading.Thread(target=server_reader),
            threading.Thread(target=client_reader),
        ]
        for th in threads:
            th.start()
        for th in threads:
            th.join(timeout=10)
            assert not th.is_alive()

        assert not errors, f"unexpected concurrent IPC errors: {errors}"
        assert server_received == [1000 + i for i in range(count)]
        assert client_received == list(range(count))

    @pytest.mark.skipif(os.name != "posix", reason="Unix filesystem socket endpoint")
    def test_legacy_wire_format_and_filesystem_endpoint(self) -> None:
        """A released peer using /tmp/{name}.sock and a 4-byte LE outer
        length prefix must interoperate with the upgraded adapter.
        """
        name = f"test-ipc-legacy-{os.getpid()}-{id(object())}"
        server = IpcChannelAdapter.create(name)
        got: list[DccLinkFrame | None] = []

        def raw_peer() -> None:
            sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            sock.connect(f"/tmp/{name}.sock")
            frame = DccLinkFrame(msg_type=1, seq=77, body=b"legacy-peer")
            inner = frame.encode()
            sock.sendall(struct.pack("<I", len(inner)) + inner)
            sock.close()

        t = threading.Thread(target=raw_peer, daemon=True)
        t.start()
        server.wait_for_client()
        t.join(timeout=5)
        got.append(server.recv_frame())
        assert got[0] is not None
        assert got[0].seq == 77
        assert got[0].body == b"legacy-peer"


# ── GracefulIpcChannelAdapter ─────────────────────────────────────────────────


class TestGracefulIpcChannelAdapter:
    """Tests for GracefulIpcChannelAdapter create/connect/shutdown."""

    def test_create(self) -> None:
        name = f"test-graceful-create-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        assert server is not None

    def test_shutdown(self) -> None:
        name = f"test-graceful-shutdown-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        server.shutdown()

    def test_bind_affinity_thread(self) -> None:
        name = f"test-graceful-affinity-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        server.bind_affinity_thread()

    def test_pump_pending(self) -> None:
        name = f"test-graceful-pump-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        count = server.pump_pending(budget_ms=10)
        assert isinstance(count, int)
        assert count == 0  # Nothing queued

    def test_send_recv_roundtrip(self) -> None:
        name = f"test-graceful-send-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        clients: list[GracefulIpcChannelAdapter] = []

        def client_connect() -> None:
            clients.append(GracefulIpcChannelAdapter.connect(name))

        t = threading.Thread(target=client_connect, daemon=True)
        t.start()

        server.wait_for_client()
        t.join(timeout=5)
        assert len(clients) == 1
        client = clients[0]

        try:
            client.send_frame(DccLinkFrame(msg_type=1, seq=7, body=b"houdini.cook"))
            got = server.recv_frame()
            assert got is not None
            assert got.seq == 7
            assert got.body == b"houdini.cook"

            server.send_frame(DccLinkFrame(msg_type=2, seq=7, body=b"maya.done"))
            reply = client.recv_frame()
            assert reply is not None
            assert reply.seq == 7
            assert reply.body == b"maya.done"
        finally:
            server.shutdown()
            client.shutdown()

    def test_full_duplex_and_shutdown_unblocks_recv(self) -> None:
        name = f"test-graceful-unblock-{os.getpid()}-{id(object())}"
        server = GracefulIpcChannelAdapter.create(name)
        clients: list[GracefulIpcChannelAdapter] = []

        def client_connect() -> None:
            clients.append(GracefulIpcChannelAdapter.connect(name))

        t = threading.Thread(target=client_connect, daemon=True)
        t.start()
        server.wait_for_client()
        t.join(timeout=5)
        client = clients[0]

        recv_results: list[DccLinkFrame | None] = []
        recv_started = threading.Event()

        def server_recv() -> None:
            recv_started.set()
            recv_results.append(server.recv_frame())

        recv_thread = threading.Thread(target=server_recv, daemon=True)
        recv_thread.start()
        assert recv_started.wait(timeout=2)
        time.sleep(0.05)

        # Send concurrently while server.recv_frame() is blocked.
        server.send_frame(DccLinkFrame(msg_type=6, seq=9, body=b"ping-while-recv"))
        got = client.recv_frame()
        assert got is not None
        assert got.body == b"ping-while-recv"

        # Shutdown must unblock recv_frame() promptly and return None.
        start = time.monotonic()
        server.shutdown()
        recv_thread.join(timeout=2)
        elapsed = time.monotonic() - start
        client.shutdown()

        assert not recv_thread.is_alive()
        assert elapsed < 1.0
        assert recv_results == [None]


# ── SocketServerAdapter ───────────────────────────────────────────────────────


class TestSocketServerAdapter:
    """Tests for SocketServerAdapter construction and properties."""

    def test_create_and_properties(self) -> None:
        if os.name == "nt":
            path = f"dcc-mcp-test-{os.getpid()}-{id(object())}"
        else:
            path = str(pathlib.Path(tempfile.gettempdir()) / f"dcc-mcp-test-{os.getpid()}.sock")
        server = SocketServerAdapter(path=path)
        assert server.socket_path == path
        assert server.connection_count == 0
        assert "SocketServerAdapter" in repr(server)
        assert path in repr(server)
