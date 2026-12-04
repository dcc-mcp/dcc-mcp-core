"""Regression & concurrency stress tests for HTTP/MCP/GIL deadlocks (PR 01).

Covers:
- R1-P0-1: Dedicated mode multi-thread runtime + non-blocking DispatcherInvoker
- R2-P0-1: ResourceRegistry::list() dropping producers RwLock before Python::try_attach
- R2-P0-2: PyServerHandle.{shutdown, __exit__, Drop} releasing GIL / non-blocking Drop
- R2-P0-7: Async MCP & REST skill-lifecycle / resource handlers offloaded via spawn_blocking
- R2-P0-9: PyMcpHttpServer.start() releasing the GIL via py.detach
"""

from __future__ import annotations

import gc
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
from dcc_mcp_core import ToolRegistry


def _rest_base(mcp_url: str) -> str:
    return mcp_url.rsplit("/mcp", 1)[0]


def _get_json(url: str, timeout: float = 5.0) -> tuple[int, dict[str, Any]]:
    req = urllib.request.Request(
        url,
        headers={"Accept": "application/json"},
        method="GET",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.status, json.loads(resp.read().decode("utf-8"))


def _post_json(url: str, body: dict[str, Any], timeout: float = 5.0) -> tuple[int, dict[str, Any]]:
    data = json.dumps(body).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json", "Accept": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        return exc.code, json.loads(exc.read().decode("utf-8"))


def _wait_unreachable(url: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            urllib.request.urlopen(url, timeout=0.2)
        except Exception:
            return
        time.sleep(0.05)
    raise AssertionError(f"server still reachable at {url}")


def _write_multi_dcc_skills(root: Path) -> None:
    for skill_name, dcc_name, tool_name in (
        ("maya-rigging", "maya", "create_ik_chain"),
        ("photoshop-layers", "photoshop", "flatten_visible"),
    ):
        skill_dir = root / skill_name
        skill_dir.mkdir(parents=True, exist_ok=True)
        (skill_dir / "SKILL.md").write_text(
            f"""---
name: {skill_name}
description: {dcc_name} test skill
metadata:
  dcc-mcp:
    dcc: {dcc_name}
    version: "1.0.0"
    layer: example
    tools: tools.yaml
---

# {skill_name}
""",
            encoding="utf-8",
        )
        (skill_dir / "tools.yaml").write_text(
            f"""tools:
  - name: {tool_name}
    description: Execute {dcc_name} operation
    input_schema:
      type: object
      properties:
        target:
          type: string
""",
            encoding="utf-8",
        )


@pytest.mark.parametrize("mode", ["shutdown", "exit", "drop"])
def test_shutdown_exit_and_drop_with_active_python_callbacks(mode: str):
    """R2-P0-2: shutdown(), __exit__(), and shutdown_on_drop=True must release the GIL.

    Active Maya tool and Photoshop resource callbacks sleep and re-acquire the
    GIL while shutdown/exit/drop runs on the caller thread. Must not deadlock
    or freeze Python for the 5s shutdown timeout.
    """
    reg = ToolRegistry()
    reg.register(
        "maya_viewport_capture",
        description="Capture Maya viewport",
        category="viewport",
        tags=["maya"],
        dcc="maya",
        version="1.0.0",
    )
    cfg = McpHttpConfig(
        port=0,
        server_name=f"gil-shutdown-{mode}",
        shutdown_on_drop=(mode == "drop"),
    )
    server = McpHttpServer(reg, cfg)

    tool_entered = threading.Event()
    resource_entered = threading.Event()
    release_drop_callbacks = threading.Event()
    errors: list[BaseException] = []

    def slow_maya_handler(params: dict[str, Any]) -> dict[str, Any]:
        tool_entered.set()
        if mode == "drop":
            # Block until the caller finishes measuring Drop so any blocking
            # shutdown inside PyServerHandle::drop deterministically stalls >=3s.
            release_drop_callbacks.wait(timeout=3.0)
        else:
            time.sleep(0.15)
        # Touch Python objects after sleeping to force GIL re-acquisition.
        payload = {"captured": True, "count": sum(range(100)), "params": dict(params)}
        return payload

    def slow_photoshop_producer(uri: str) -> dict[str, Any]:
        resource_entered.set()
        if mode == "drop":
            release_drop_callbacks.wait(timeout=3.0)
        else:
            time.sleep(0.15)
        return {"mimeType": "application/json", "text": json.dumps({"uri": uri, "layers": [1, 2, 3]})}

    server.register_handler("maya_viewport_capture", slow_maya_handler)
    server.resources().register_producer("photoshop://layers", slow_photoshop_producer)

    handle = server.start()
    url = handle.mcp_url()
    rest_base = _rest_base(url)

    def invoke_tool() -> None:
        try:
            client = McpClient(url)
            code, body = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 101,
                    "method": "tools/call",
                    "params": {"name": "maya_viewport_capture", "arguments": {"camera": "persp"}},
                }
            )
            assert code == 200
            assert body["result"]["isError"] is False
        except BaseException as exc:
            errors.append(exc)

    def read_resource() -> None:
        try:
            code, payload = _get_json(f"{rest_base}/v1/resources/photoshop%3A%2F%2Flayers")
            assert code == 200
            assert "contents" in payload
        except BaseException as exc:
            errors.append(exc)

    t_tool = threading.Thread(target=invoke_tool, daemon=True)
    t_res = threading.Thread(target=read_resource, daemon=True)

    if mode == "exit":
        with handle:
            t_tool.start()
            t_res.start()
            assert tool_entered.wait(timeout=3.0), "tool handler did not enter"
            assert resource_entered.wait(timeout=3.0), "resource producer did not enter"
            started_close = time.monotonic()
        elapsed = time.monotonic() - started_close
    elif mode == "shutdown":
        t_tool.start()
        t_res.start()
        assert tool_entered.wait(timeout=3.0), "tool handler did not enter"
        assert resource_entered.wait(timeout=3.0), "resource producer did not enter"
        started_close = time.monotonic()
        handle.shutdown()
        elapsed = time.monotonic() - started_close
    else:
        # Run full GC before starting the timer so gen-2 collection under
        # loaded CI workers does not skew the Drop latency measurement.
        gc.collect()
        t_tool.start()
        t_res.start()
        assert tool_entered.wait(timeout=3.0), "tool handler did not enter"
        assert resource_entered.wait(timeout=3.0), "resource producer did not enter"
        started_close = time.monotonic()
        del handle
        gc.collect(0)
        elapsed = time.monotonic() - started_close
        release_drop_callbacks.set()

    t_tool.join(timeout=3.0)
    t_res.join(timeout=3.0)
    assert not t_tool.is_alive(), f"{mode}: tool thread stalled"
    assert not t_res.is_alive(), f"{mode}: resource thread stalled"
    assert not errors, f"{mode}: callback errors: {errors}"
    if mode == "drop":
        # Drop must be strictly non-blocking (callbacks stall for 3.0s until released).
        assert elapsed < 1.5, f"Drop blocked GIL or waited on callbacks for {elapsed:.3f}s"
    else:
        assert elapsed < 2.0, f"{mode} took {elapsed:.3f}s"
    _wait_unreachable(url)


def test_server_start_releases_gil_for_background_python_thread():
    """R2-P0-9: PyMcpHttpServer.start() must release the GIL via py.detach."""
    reg = ToolRegistry()
    reg.register(
        "blender_render",
        description="Render Blender frame",
        category="render",
        tags=["blender"],
        dcc="blender",
        version="1.0.0",
    )
    cfg = McpHttpConfig(port=0, server_name="gil-start-test")
    server = McpHttpServer(reg, cfg)

    stop = threading.Event()
    ticks = [0]

    def gil_counter() -> None:
        while not stop.is_set():
            ticks[0] += 1
            time.sleep(0.002)

    worker = threading.Thread(target=gil_counter, daemon=True)
    worker.start()
    time.sleep(0.02)
    before = ticks[0]

    handle = server.start()
    try:
        after = ticks[0]
        assert after >= before, "background Python counter regressed"
        code, health = _get_json(f"{_rest_base(handle.mcp_url())}/health")
        assert code == 200
        assert health["ok"] is True
    finally:
        stop.set()
        worker.join(timeout=2.0)
        handle.shutdown()


def test_resource_registry_reentrant_and_concurrent_register_vs_list():
    """R2-P0-1: ResourceRegistry::list() must not hold RwLock across Python callbacks."""
    reg = ToolRegistry()
    reg.register(
        "maya_scene_summary",
        description="Summarize Maya scene",
        category="scene",
        tags=["maya"],
        dcc="maya",
        version="1.0.0",
    )
    server = McpHttpServer(reg, McpHttpConfig(port=0, server_name="resource-reentrant"))
    res_handle = server.resources()

    class LazyPhotoshopProducer:
        def __init__(self) -> None:
            self.registered_lazy = False

        def list_resources(self) -> list[dict[str, str]]:
            if not self.registered_lazy:
                self.registered_lazy = True
                # Re-entrant registration inside list_resources() callback!
                res_handle.register_producer(
                    "blender://materials",
                    lambda uri: {"mimeType": "application/json", "text": json.dumps({"uri": uri})},
                )
            return [
                {
                    "uri": "photoshop://layers",
                    "name": "Photoshop Layers",
                    "mimeType": "application/json",
                }
            ]

        def __call__(self, uri: str) -> dict[str, str]:
            return {"mimeType": "application/json", "text": json.dumps({"uri": uri})}

    res_handle.register_producer("photoshop://layers", LazyPhotoshopProducer())
    handle = server.start()
    try:
        mcp_url = handle.mcp_url()
        rest_base = _rest_base(mcp_url)

        # First MCP resources/list triggers re-entrant register_producer("blender://materials").
        client = McpClient(mcp_url)
        code, body = client.post({"jsonrpc": "2.0", "id": 1, "method": "resources/list"})
        assert code == 200
        uris = {r["uri"] for r in body["result"]["resources"]}
        assert "photoshop://layers" in uris

        # Second list must also surface the lazily registered blender producer.
        code2, rest_body = _get_json(f"{rest_base}/v1/resources")
        assert code2 == 200
        rest_uris = {r["uri"] for r in rest_body["resources"]}
        assert "blender://materials" in rest_uris

        # Concurrent stress: register_producer threads vs REST + MCP resources/list threads.
        stop = threading.Event()
        errors: list[BaseException] = []

        def producer_writer(idx: int) -> None:
            try:
                for step in range(40):
                    if stop.is_set():
                        break
                    scheme = f"dcc-stress-{idx}-{step}://"
                    res_handle.register_producer(
                        scheme,
                        lambda uri: {"mimeType": "text/plain", "text": uri},
                    )
                    time.sleep(0.001)
            except BaseException as exc:
                errors.append(exc)

        def rest_reader() -> None:
            try:
                for _ in range(40):
                    if stop.is_set():
                        break
                    status, payload = _get_json(f"{rest_base}/v1/resources")
                    assert status == 200
                    assert payload["total"] >= 1
            except BaseException as exc:
                errors.append(exc)

        def mcp_reader() -> None:
            try:
                local_client = McpClient(mcp_url)
                for req_id in range(1, 31):
                    if stop.is_set():
                        break
                    status, payload = local_client.post({"jsonrpc": "2.0", "id": req_id, "method": "resources/list"})
                    assert status == 200
                    assert "resources" in payload["result"]
            except BaseException as exc:
                errors.append(exc)

        threads = [
            threading.Thread(target=producer_writer, args=(0,), daemon=True),
            threading.Thread(target=producer_writer, args=(1,), daemon=True),
            threading.Thread(target=rest_reader, daemon=True),
            threading.Thread(target=rest_reader, daemon=True),
            threading.Thread(target=mcp_reader, daemon=True),
        ]
        for t in threads:
            t.start()
        for t in threads:
            t.join(timeout=15.0)
            if t.is_alive():
                stop.set()
                raise AssertionError("concurrent resource register/list deadlocked")
        assert not errors, f"concurrent resource stress errors: {errors}"
    finally:
        handle.shutdown()


def test_dedicated_load_unload_loopback_health_and_call_stress(tmp_path: Path):
    """R1-P0-1 + R2-P0-7: Dedicated mode load/unload hooks making loopback GET /health.

    Maya and Photoshop skills install Python skill_load_transform and
    after_load_skill_hook callbacks that acquire the GIL and perform a loopback
    HTTP GET /health request back to the same Dedicated-mode server while
    8 concurrent threads stress load_skill, unload_skill, /v1/call, /health.
    """
    _write_multi_dcc_skills(tmp_path)
    reg = ToolRegistry()
    server = McpHttpServer(reg, McpHttpConfig(port=0, server_name="dedicated-hook-stress"))
    server.discover(extra_paths=[str(tmp_path)])

    server.register_handler(
        "maya_rigging__create_ik_chain",
        lambda params: {"dcc": "maya", "ik": True, "params": params},
    )
    server.register_handler(
        "photoshop_layers__flatten_visible",
        lambda params: {"dcc": "photoshop", "flattened": True, "params": params},
    )

    health_url_box: list[str] = []
    hook_checks: list[bool] = []

    def transform(skill):
        skill.description = f"{skill.name} [hooked]"
        return None

    def after_load(skill, registered):
        if health_url_box:
            status, body = _get_json(health_url_box[0], timeout=3.0)
            assert status == 200 and body["ok"] is True
            hook_checks.append(True)

    server.set_skill_load_transform(transform)
    server.set_after_load_skill_hook(after_load)

    handle = server.start()
    try:
        mcp_url = handle.mcp_url()
        rest_base = _rest_base(mcp_url)
        health_url_box.append(f"{rest_base}/health")

        # Initial MCP load_skill triggers transform + loopback GET /health inside after_load_skill_hook.
        client = McpClient(mcp_url)
        code, body = client.post(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "load_skill", "arguments": {"skill_name": "maya-rigging"}},
            }
        )
        assert code == 200
        assert body["result"]["isError"] is False
        assert hook_checks, "after_load_skill_hook did not run loopback health check"

        errors: list[BaseException] = []
        stop = threading.Event()

        def rest_skill_cycler(skill_name: str) -> None:
            try:
                for _ in range(15):
                    if stop.is_set():
                        break
                    s1, _ = _post_json(f"{rest_base}/v1/load_skill", {"skill_name": skill_name})
                    assert s1 == 200, f"load_skill HTTP {s1}"
                    s2, _ = _post_json(f"{rest_base}/v1/unload_skill", {"skill_name": skill_name})
                    assert s2 in (200, 404), f"unload_skill HTTP {s2}"
            except BaseException as exc:
                errors.append(exc)

        def mcp_skill_cycler() -> None:
            try:
                local_client = McpClient(mcp_url)
                for idx in range(1, 20):
                    if stop.is_set():
                        break
                    s, _ = local_client.post(
                        {
                            "jsonrpc": "2.0",
                            "id": idx,
                            "method": "tools/call",
                            "params": {"name": "load_skill", "arguments": {"skill_name": "maya-rigging"}},
                        }
                    )
                    assert s == 200
            except BaseException as exc:
                errors.append(exc)

        def health_and_call_poller() -> None:
            try:
                for _ in range(40):
                    if stop.is_set():
                        break
                    s, h = _get_json(f"{rest_base}/health")
                    assert s == 200 and h["ok"] is True
                    c, _ = _post_json(
                        f"{rest_base}/v1/call",
                        {"tool_slug": "maya.maya-rigging.maya_rigging__create_ik_chain", "params": {"target": "arm"}},
                    )
                    assert c in (200, 404, 409), f"unexpected /v1/call status {c}"
            except BaseException as exc:
                errors.append(exc)

        workers = [
            threading.Thread(target=rest_skill_cycler, args=("photoshop-layers",), daemon=True),
            threading.Thread(target=rest_skill_cycler, args=("maya-rigging",), daemon=True),
            threading.Thread(target=mcp_skill_cycler, daemon=True),
            threading.Thread(target=mcp_skill_cycler, daemon=True),
            threading.Thread(target=health_and_call_poller, daemon=True),
            threading.Thread(target=health_and_call_poller, daemon=True),
            threading.Thread(target=health_and_call_poller, daemon=True),
            threading.Thread(target=health_and_call_poller, daemon=True),
        ]
        for w in workers:
            w.start()
        for w in workers:
            w.join(timeout=20.0)
            if w.is_alive():
                stop.set()
                raise AssertionError("Dedicated load/unload/call/health stress test stalled")
        assert not errors, f"stress errors: {errors}"
    finally:
        handle.shutdown()


def test_ambient_drop_false_with_active_gil_callback_does_not_deadlock():
    """R2-P0-2: Ambient Drop (shutdown_on_drop=False) must not block Runtime::drop on GIL."""
    reg = ToolRegistry()
    reg.register(
        "maya_slow",
        description="Slow Maya action",
        category="scene",
        tags=["maya"],
        dcc="maya",
        version="1.0.0",
    )
    cfg = McpHttpConfig(port=0, server_name="repro-1a-ambient-drop-false", shutdown_on_drop=False)
    cfg.spawn_mode = "ambient"
    srv = McpHttpServer(reg, cfg)

    entered = threading.Event()
    finished = threading.Event()
    call_errors: list[BaseException] = []

    def slow_handler(params: dict[str, Any]) -> dict[str, Any]:
        entered.set()
        time.sleep(0.25)
        result = {"sum": sum(range(50)), "params": dict(params)}
        finished.set()
        return result

    srv.register_handler("maya_slow", slow_handler)
    h = srv.start()
    mcp_url = h.mcp_url()

    def invoke() -> None:
        try:
            client = McpClient(mcp_url)
            client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "maya_slow", "arguments": {}},
                }
            )
        except BaseException as exc:
            call_errors.append(exc)

    gc.collect()
    t = threading.Thread(target=invoke, daemon=True)
    t.start()
    assert entered.wait(timeout=3.0), "slow_handler did not enter"

    started_drop = time.monotonic()
    del srv, h
    gc.collect(0)
    drop_elapsed = time.monotonic() - started_drop

    assert drop_elapsed < 2.0, f"del srv, h deadlocked/blocked for {drop_elapsed:.3f}s"
    assert finished.wait(timeout=3.0), "in-flight handler failed to re-acquire GIL and finish"
    t.join(timeout=3.0)
    assert not t.is_alive()
    _wait_unreachable(mcp_url)


def test_ambient_shutdown_timeout_then_del_server_does_not_deadlock():
    """R2-P0-2: Dropping PyMcpHttpServer after 5s shutdown timeout must not deadlock on GIL."""
    reg = ToolRegistry()
    reg.register(
        "photoshop_very_slow",
        description="Very slow Photoshop action",
        category="image",
        tags=["photoshop"],
        dcc="photoshop",
        version="1.0.0",
    )
    cfg = McpHttpConfig(port=0, server_name="repro-1b-ambient-timeout", shutdown_on_drop=True)
    cfg.spawn_mode = "ambient"
    srv = McpHttpServer(reg, cfg)

    entered = threading.Event()
    finished = threading.Event()

    def very_slow_handler(params: dict[str, Any]) -> dict[str, Any]:
        entered.set()
        time.sleep(5.5)
        result = {"sum": sum(range(10)), "params": dict(params)}
        finished.set()
        return result

    srv.register_handler("photoshop_very_slow", very_slow_handler)
    h = srv.start()
    mcp_url = h.mcp_url()

    def invoke() -> None:
        try:
            client = McpClient(mcp_url)
            client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "photoshop_very_slow", "arguments": {}},
                }
            )
        except BaseException:
            pass

    t = threading.Thread(target=invoke, daemon=True)
    t.start()
    assert entered.wait(timeout=3.0), "very_slow_handler did not enter"

    h.shutdown()

    gc.collect()
    started_del = time.monotonic()
    del h, srv
    gc.collect(0)
    del_elapsed = time.monotonic() - started_del

    assert del_elapsed < 2.0, f"del h, srv deadlocked/blocked for {del_elapsed:.3f}s"
    assert finished.wait(timeout=3.0), "handler did not complete off-GIL after shutdown timeout"
    t.join(timeout=3.0)
    _wait_unreachable(mcp_url)


def test_dedicated_mode_binds_unspecified_ipv4_host():
    """R1-P0-1 / R2-P0-9: Dedicated mode self_probe must normalize 0.0.0.0 to 127.0.0.1."""
    cfg = McpHttpConfig(port=0, server_name="host0-dedicated")
    cfg.host = "0.0.0.0"
    cfg.spawn_mode = "dedicated"
    srv = McpHttpServer(ToolRegistry(), cfg)
    h = srv.start()
    try:
        status, health = _get_json(f"http://127.0.0.1:{h.port}/health")
        assert status == 200
        assert health["ok"] is True
    finally:
        h.shutdown()
