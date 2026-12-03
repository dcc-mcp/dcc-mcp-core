"""E2E tests for HTTP request body size limits on McpHttpServer (/v1/call and /mcp)."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import json
import socket
from typing import Any
import urllib.error
import urllib.parse
import urllib.request

import pytest

from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry

FOUR_MIB = 4 * 1024 * 1024
OVER_TWO_MIB = 2 * 1024 * 1024 + 512 * 1024


def _rest_base(mcp_url: str) -> str:
    return mcp_url.rsplit("/mcp", 1)[0]


def _post_json(url: str, payload: bytes, headers: dict[str, str] | None = None) -> tuple[int, bytes]:
    req_headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
    }
    if headers:
        req_headers.update(headers)
    req = urllib.request.Request(url, data=payload, headers=req_headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            return resp.status, resp.read()
    except urllib.error.HTTPError as exc:
        return exc.code, exc.read()


def _post_oversized_raw(url: str, payload: bytes, headers: dict[str, str] | None = None) -> int:
    """Send an oversized HTTP/1.1 request and read the status line safely on Windows.

    When the server immediately responds with 413 and closes the socket upon
    inspecting ``Content-Length``, writing a 4 MiB+ body synchronously in
    ``urllib`` can hit ``WSAECONNABORTED`` (10053) before the response is read.
    Writing headers first and draining the response after stopping on early
    close reads the real 413 status deterministically.
    """
    parsed = urllib.parse.urlparse(url)
    host = parsed.hostname or "127.0.0.1"
    port = parsed.port or 80
    path = parsed.path or "/"
    if parsed.query:
        path = f"{path}?{parsed.query}"

    header_lines = [
        f"POST {path} HTTP/1.1",
        f"Host: {host}:{port}",
        "Content-Type: application/json",
        "Accept: application/json, text/event-stream",
        f"Content-Length: {len(payload)}",
        "Connection: close",
    ]
    if headers:
        for k, v in headers.items():
            header_lines.append(f"{k}: {v}")
    raw_head = ("\r\n".join(header_lines) + "\r\n\r\n").encode("ascii")

    with socket.create_connection((host, port), timeout=20) as sock:
        # Send headers (with Content-Length > 4 MiB) + small initial prefix; do
        # NOT keep blasting megabytes after the server closes, or Windows TCP
        # RST can discard the 413 response from the client receive buffer.
        sock.sendall(raw_head + payload[:1024])
        chunks: list[bytes] = []
        while True:
            try:
                data = sock.recv(4096)
            except OSError:
                break
            if not data:
                break
            chunks.append(data)
            if b"\r\n" in b"".join(chunks):
                break
    raw_resp = b"".join(chunks).decode("latin-1")
    status_line = raw_resp.split("\r\n", 1)[0]
    parts = status_line.split(" ", 2)
    assert len(parts) >= 2 and parts[0].startswith("HTTP/1."), f"invalid HTTP response: {status_line!r}"
    return int(parts[1])


def _padded_rest_call(tool_slug: str, target_bytes: int) -> bytes:
    obj: dict[str, Any] = {
        "tool_slug": tool_slug,
        "params": {"padding": ""},
    }
    overhead = len(json.dumps(obj, separators=(",", ":")).encode("utf-8"))
    pad_len = target_bytes - overhead
    assert pad_len >= 0
    obj["params"]["padding"] = "x" * pad_len
    raw = json.dumps(obj, separators=(",", ":")).encode("utf-8")
    assert len(raw) == target_bytes
    return raw


def _padded_mcp_ping(req_id: int, target_bytes: int) -> bytes:
    obj: dict[str, Any] = {
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "ping",
        "params": {"padding": ""},
    }
    overhead = len(json.dumps(obj, separators=(",", ":")).encode("utf-8"))
    pad_len = target_bytes - overhead
    assert pad_len >= 0
    obj["params"]["padding"] = "x" * pad_len
    raw = json.dumps(obj, separators=(",", ":")).encode("utf-8")
    assert len(raw) == target_bytes
    return raw


@pytest.fixture(scope="module")
def http_server_url():
    reg = ToolRegistry()
    reg.register(
        "create_sphere",
        description="Create sphere in Maya",
        category="geometry",
        tags=["poly"],
        dcc="maya",
        version="1.0.0",
    )
    reg.register(
        "subdivide",
        description="Subdivide mesh in Blender",
        category="geometry",
        tags=["mesh"],
        dcc="blender",
        version="1.0.0",
    )
    config = McpHttpConfig(port=0, server_name="body-limit-e2e")
    server = McpHttpServer(reg, config)
    server.register_handler("create_sphere", lambda params: {"dcc": "maya", "ok": True})
    server.register_handler("subdivide", lambda params: {"dcc": "blender", "ok": True})
    with server.start() as handle:
        yield handle.mcp_url()


def test_rest_and_mcp_accept_over_2mib_and_reject_over_4mib(http_server_url: str) -> None:
    base_url = _rest_base(http_server_url)
    call_url = f"{base_url}/v1/call"

    # 2.5 MiB valid JSON payload must succeed (DefaultBodyLimit::disable() active).
    status_ok, _ = _post_json(call_url, _padded_rest_call("maya.core.create_sphere", OVER_TWO_MIB))
    assert status_ok == 200

    # 4 MiB + 1 byte must be rejected with HTTP 413 Payload Too Large.
    status_413 = _post_oversized_raw(call_url, _padded_rest_call("maya.core.create_sphere", FOUR_MIB + 1))
    assert status_413 == 413

    # /mcp enforces the exact same 4 MiB boundary.
    mcp_headers = {"MCP-Protocol-Version": "2025-06-18"}
    mcp_ok, _ = _post_json(http_server_url, _padded_mcp_ping(1, OVER_TWO_MIB), headers=mcp_headers)
    assert mcp_ok == 200

    mcp_413 = _post_oversized_raw(http_server_url, _padded_mcp_ping(2, FOUR_MIB + 1), headers=mcp_headers)
    assert mcp_413 == 413


def test_concurrent_multi_dcc_normal_and_oversized_requests(http_server_url: str) -> None:
    base_url = _rest_base(http_server_url)
    call_url = f"{base_url}/v1/call"
    slugs = ["maya.core.create_sphere", "blender.core.subdivide"]

    def _run_one(idx: int) -> tuple[bool, int]:
        oversized = idx % 2 == 1
        slug = slugs[idx % len(slugs)]
        if oversized:
            status = _post_oversized_raw(call_url, _padded_rest_call(slug, FOUR_MIB + 64))
        else:
            status, _ = _post_json(call_url, _padded_rest_call(slug, 512))
        return oversized, status

    with ThreadPoolExecutor(max_workers=12) as pool:
        results = list(pool.map(_run_one, range(24)))

    for oversized, status in results:
        if oversized:
            assert status == 413
        else:
            assert status == 200
