"""Regression and concurrency stress tests for PR 10 (HTTP & Host scaling).

Covers:
- Multi-thread ``SessionEventBuffer`` concurrent ``append``/``read(drain=True)`` ordering (R2-P1-11).
- Multi-DCC (``maya`` + ``houdini``) concurrent ``tools/call`` batching through ``host_bridge``
  in a single ``QueueDispatcher.tick(16)`` (R1-P1-8).
- ``McpHttpConfig.request_timeout_ms`` and ``ToolRegistry.register(..., timeout_hint_secs=...)``
  timeout enforcement on MCP ``tools/call`` (R1-P1-12).
- Paginated ``tools/list`` caching across pages, ``load_skill`` cache invalidation, and
  stateless ``initialize`` session non-allocation (R1-P1-13 & R1-Low-2).
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import threading
import time
from typing import Any
import urllib.error
import urllib.request

import pytest

from conftest import McpClient
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import SessionEventBuffer
from dcc_mcp_core import ToolRegistry
from dcc_mcp_core.host import QueueDispatcher


def _get_text(url: str) -> tuple[int, str]:
    req = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
        return exc.code, body


def _post_rest_call(
    base_url: str, tool_slug: str, arguments: dict[str, Any] | None = None
) -> tuple[int, dict[str, Any]]:
    payload = json.dumps({"tool_slug": tool_slug, "arguments": arguments or {}}).encode("utf-8")
    req = urllib.request.Request(
        f"{base_url}/v1/call",
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, json.loads(raw) if raw else {}
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
        return exc.code, json.loads(raw) if raw else {}


def _collect_all_tools(mcp_url: str) -> list[dict[str, Any]]:
    client = McpClient(mcp_url)
    collected: list[dict[str, Any]] = []
    cursor: str | None = None
    while True:
        params: dict[str, Any] = {}
        if cursor is not None:
            params["cursor"] = cursor
        code, resp = client.post({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": params})
        assert code == 200
        result = resp["result"]
        collected.extend(result["tools"])
        cursor = result.get("nextCursor")
        if not cursor:
            break
    return collected


def test_session_event_buffer_concurrent_append_monotonic_ids() -> None:
    """Concurrent multi-thread appends must maintain strictly monotonic IDs (R2-P1-11)."""
    writers = 8
    per_writer = 200
    total = writers * per_writer
    buf = SessionEventBuffer("maya-stress", maxlen=total + 64, max_message_bytes=1024)
    done = threading.Event()
    seen_ids: list[int] = []
    errors: list[BaseException] = []

    def _reader() -> None:
        cursor = 0
        try:
            while True:
                page = buf.read(cursor=cursor, limit=50, drain=True)
                oldest = page.get("oldest_cursor")
                newest = page.get("newest_cursor")
                if oldest is not None and newest is not None:
                    assert oldest <= newest
                for evt in page["events"]:
                    if seen_ids:
                        assert evt["id"] > seen_ids[-1], (seen_ids[-1], evt["id"])
                    seen_ids.append(evt["id"])
                cursor = page["next_cursor"]
                if not page["events"] and done.is_set():
                    break
                if not page["events"]:
                    time.sleep(0.001)
        except BaseException as exc:
            errors.append(exc)

    def _writer(wid: int) -> None:
        try:
            for i in range(per_writer):
                buf.append("python", "stdout", f"w{wid}-{i}")
        except BaseException as exc:
            errors.append(exc)

    reader_thread = threading.Thread(target=_reader, daemon=True)
    reader_thread.start()
    writer_threads = [threading.Thread(target=_writer, args=(w,)) for w in range(writers)]
    for t in writer_threads:
        t.start()
    for t in writer_threads:
        t.join(timeout=15)
    done.set()
    reader_thread.join(timeout=15)

    assert not errors
    assert len(seen_ids) == total
    assert seen_ids == list(range(1, total + 1))


def test_multi_dcc_bridge_batches_concurrent_calls_in_single_tick() -> None:
    """16 concurrent Maya+Houdini main-thread tools/call batch into one tick(16) (R1-P1-8)."""
    reg = ToolRegistry()
    reg.register(
        "maya_xform",
        description="Maya transform probe",
        category="rigging",
        dcc="maya",
        version="1.0.0",
        thread_affinity="main",
        enforce_thread_affinity=True,
    )
    reg.register(
        "houdini_cook",
        description="Houdini cook probe",
        category="sop",
        dcc="houdini",
        version="1.0.0",
        thread_affinity="main",
        enforce_thread_affinity=True,
    )
    server = McpHttpServer(reg, McpHttpConfig(port=0, server_name="multi-dcc-bridge"))
    server.register_handler("maya_xform", lambda params: {"dcc": "maya", "i": params["i"]}, thread_affinity="main")
    server.register_handler(
        "houdini_cook",
        lambda params: {"dcc": "houdini", "i": params["i"]},
        thread_affinity="main",
    )

    dispatcher = QueueDispatcher()
    server.attach_dispatcher(dispatcher)
    handle = server.start()
    try:
        mcp_url = handle.mcp_url()

        def _invoke(idx: int) -> dict[str, Any]:
            tool = "maya_xform" if idx % 2 == 0 else "houdini_cook"
            client = McpClient(mcp_url)
            code, resp = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": idx + 1,
                    "method": "tools/call",
                    "params": {"name": tool, "arguments": {"i": idx}},
                }
            )
            assert code == 200
            return resp

        with ThreadPoolExecutor(max_workers=16) as pool:
            futures = [pool.submit(_invoke, idx) for idx in range(16)]
            deadline = time.monotonic() + 5.0
            while dispatcher.pending() < 16 and time.monotonic() < deadline:
                time.sleep(0.005)
            assert dispatcher.pending() == 16, f"expected 16 batched jobs, saw {dispatcher.pending()}"

            outcome = dispatcher.tick(max_jobs=16)
            assert outcome.jobs_executed == 16

            results = [fut.result(timeout=5.0) for fut in futures]

        for idx, resp in enumerate(results):
            assert resp.get("error") is None, resp
            result = resp["result"]
            assert result["isError"] is False, result
            payload = json.loads(result["content"][0]["text"])
            assert payload["i"] == idx
            assert payload["dcc"] == ("maya" if idx % 2 == 0 else "houdini")
    finally:
        handle.shutdown()
        dispatcher.shutdown()


def test_request_timeout_and_timeout_hint_secs() -> None:
    """request_timeout_ms bounds worker/main calls and timeout_hint_secs overrides it (R1-P1-12)."""
    reg = ToolRegistry()
    reg.register(
        "slow_default",
        description="Uses server request_timeout_ms",
        category="test",
        dcc="maya",
        version="1.0.0",
    )
    reg.register(
        "hint_override",
        description="Overrides request_timeout_ms with timeout_hint_secs=1",
        category="test",
        dcc="blender",
        version="1.0.0",
        timeout_hint_secs=1,
    )
    cfg = McpHttpConfig(port=0, server_name="timeout-test", request_timeout_ms=200)
    server = McpHttpServer(reg, cfg)

    release = threading.Event()

    def _slow_default(_params: dict) -> dict:
        release.wait(timeout=2.0)
        return {"ok": True}

    def _hint_override(params: dict) -> dict:
        time.sleep(float(params.get("sleep_s", 0.35)))
        return {"ok": True}

    server.register_handler("slow_default", _slow_default)
    server.register_handler("hint_override", _hint_override)
    handle = server.start()
    try:
        client = McpClient(handle.mcp_url())

        started = time.monotonic()
        code, resp = client.post(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "slow_default", "arguments": {}},
            }
        )
        elapsed = time.monotonic() - started
        assert code == 200
        assert elapsed < 1.5
        result = resp["result"]
        assert result["isError"] is True
        text = result["content"][0]["text"]
        assert "TIMEOUT" in text

        # timeout_hint_secs=1 must allow a 0.35s call even when request_timeout_ms=200.
        code_ok, resp_ok = client.post(
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "hint_override", "arguments": {"sleep_s": 0.35}},
            }
        )
        assert code_ok == 200
        assert resp_ok["result"]["isError"] is False, resp_ok
    finally:
        release.set()
        handle.shutdown()


def test_paginated_tools_list_cache_and_stateless_initialize(tmp_path: Path) -> None:
    """Cached paginated tools/list invalidates on load_skill and stateless initialize leaks 0 sessions."""
    skill_dir = tmp_path / "maya-cache-probe"
    (skill_dir / "scripts").mkdir(parents=True)
    (skill_dir / "SKILL.md").write_text(
        "---\n"
        "name: maya-cache-probe\n"
        "description: Cache invalidation skill\n"
        "metadata:\n"
        "  dcc-mcp:\n"
        "    dcc: maya\n"
        "---\n\nProbe.\n",
        encoding="utf-8",
    )
    (skill_dir / "scripts" / "ping_probe.py").write_text(
        "def main(**kwargs):\n    return {'ok': True}\n",
        encoding="utf-8",
    )

    reg = ToolRegistry()
    for i in range(36):
        dcc = "maya" if i % 2 == 0 else "blender"
        reg.register(
            f"base_op_{i:02d}",
            description=f"Base op {i}",
            category="test",
            dcc=dcc,
            version="1.0.0",
        )

    cfg = McpHttpConfig(port=0, server_name="cache-test", enable_prometheus=True)
    cfg.enable_tool_cache = True
    server = McpHttpServer(reg, cfg)
    server.discover(extra_paths=[str(tmp_path)], dcc_name="maya")
    handle = server.start()
    try:
        mcp_url = handle.mcp_url()

        first_tools = _collect_all_tools(mcp_url)
        second_tools = _collect_all_tools(mcp_url)
        first_names = [t["name"] for t in first_tools]
        second_names = [t["name"] for t in second_tools]
        assert first_names == second_names
        assert len(first_names) >= 36
        assert "__skill__maya-cache-probe" in first_names
        assert not any("ping_probe" in name for name in first_names)

        # Load the skill over MCP; cache must invalidate immediately via generation counters.
        client = McpClient(mcp_url)
        code, load_resp = client.post(
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "load_skill", "arguments": {"skill_name": "maya-cache-probe"}},
            }
        )
        assert code == 200
        assert load_resp["result"]["isError"] is False, load_resp

        refreshed_tools = _collect_all_tools(mcp_url)
        refreshed_names = [t["name"] for t in refreshed_tools]
        assert any("ping_probe" in name for name in refreshed_names), refreshed_names
        assert "__skill__maya-cache-probe" not in refreshed_names

        # 50 stateless initialize handshakes must not leak active sessions.
        for _ in range(50):
            McpClient(mcp_url).initialize()

        metrics_status, metrics_body = _get_text(f"http://{handle.bind_addr}/metrics")
        if metrics_status == 200:
            assert "dcc_mcp_active_sessions 0" in metrics_body, metrics_body
    finally:
        handle.shutdown()


def test_bridge_overload_depth_matches_capacity_after_drain() -> None:
    """After draining bridged tasks, 503 host-busy depth must stay <= bridge_queue_depth."""
    cap = 4
    reg = ToolRegistry()
    reg.register(
        "maya_bridge_probe",
        description="Maya main-thread probe",
        category="rigging",
        dcc="maya",
        version="1.0.0",
        thread_affinity="main",
        enforce_thread_affinity=True,
    )
    cfg = McpHttpConfig(port=0, server_name="bridge-depth-test", request_timeout_ms=5_000)
    cfg.bridge_queue_depth = cap
    server = McpHttpServer(reg, cfg)
    server.register_handler("maya_bridge_probe", lambda params: {"i": params.get("i", 0)}, thread_affinity="main")
    dispatcher = QueueDispatcher()
    server.attach_dispatcher(dispatcher)
    handle = server.start()
    try:
        base_url = f"http://{handle.bind_addr}"

        # Phase 1: Complete 16 calls cleanly through the bridge so any missing
        # record_dequeue() would have permanently inflated pending() to 16+.
        stop_ticker = threading.Event()

        def _tick_loop() -> None:
            while not stop_ticker.is_set():
                if dispatcher.tick(max_jobs=16).jobs_executed == 0:
                    time.sleep(0.002)

        ticker = threading.Thread(target=_tick_loop, daemon=True)
        ticker.start()
        try:
            for i in range(16):
                code, body = _post_rest_call(base_url, "maya_bridge_probe", {"i": i})
                assert code == 200, (code, body)
        finally:
            stop_ticker.set()
            ticker.join(timeout=5.0)

        # Phase 2: Stall the dispatcher and saturate in_flight (cap) + mpsc (cap) + 1 overload.
        with ThreadPoolExecutor(max_workers=cap * 2 + 2) as pool:
            fillers = [
                pool.submit(_post_rest_call, base_url, "maya_bridge_probe", {"i": idx}) for idx in range(cap * 2)
            ]
            deadline = time.monotonic() + 5.0
            while dispatcher.pending() < cap and time.monotonic() < deadline:
                time.sleep(0.005)
            # Let the remaining `cap` requests enter the mpsc channel.
            time.sleep(0.05)

            code_over, body_over = _post_rest_call(base_url, "maya_bridge_probe", {"i": 999})
            assert code_over == 503, (code_over, body_over)
            msg = body_over.get("message", "")
            assert f"/{cap})" in msg, body_over
            assert f"depth={cap}/{cap}" in msg, f"expected depth={cap}/{cap}, got {body_over}"

            dispatcher.shutdown()
            for fut in fillers:
                fut.result(timeout=5.0)
    finally:
        handle.shutdown()
        dispatcher.shutdown()


def test_saturated_stalled_rest_call_burst_respects_request_timeout_ms() -> None:
    """Concurrent REST POST /v1/call bursts over queue depth must honor request_timeout_ms."""
    cap = 4
    reg = ToolRegistry()
    reg.register(
        "houdini_stalled_probe",
        description="Houdini main-thread stall probe",
        category="sop",
        dcc="houdini",
        version="1.0.0",
        thread_affinity="main",
        enforce_thread_affinity=True,
    )
    cfg = McpHttpConfig(port=0, server_name="rest-timeout-burst", request_timeout_ms=200)
    cfg.bridge_queue_depth = cap
    server = McpHttpServer(reg, cfg)
    server.register_handler("houdini_stalled_probe", lambda _params: {"ok": True}, thread_affinity="main")
    dispatcher = QueueDispatcher()
    server.attach_dispatcher(dispatcher)
    handle = server.start()
    try:
        base_url = f"http://{handle.bind_addr}"
        burst = 16  # > 2 * cap so some callers hit full mpsc enqueue wait

        def _timed_call(idx: int) -> tuple[float, int, dict[str, Any]]:
            t0 = time.monotonic()
            code, body = _post_rest_call(base_url, "houdini_stalled_probe", {"i": idx})
            return time.monotonic() - t0, code, body

        with ThreadPoolExecutor(max_workers=burst) as pool:
            outcomes = [fut.result(timeout=5.0) for fut in [pool.submit(_timed_call, i) for i in range(burst)]]

        for elapsed, code, body in outcomes:
            # request_timeout_ms is 200ms; allow generous wall-clock headroom
            # for scheduling jitter under parallel xdist workers. The response
            # contract below (non-200 + TIMEOUT body) is the real timeout
            # assertion; this bound only catches a genuine hang, and stays well
            # under both the 5s future timeout and the 10s HTTP client timeout.
            assert elapsed < 2.0, f"REST call stalled {elapsed:.3f}s (expected ~0.2s): {code} {body}"
            assert code != 200, (code, body)
            assert "TIMEOUT" in json.dumps(body), (code, body)
    finally:
        dispatcher.shutdown()
        handle.shutdown()
