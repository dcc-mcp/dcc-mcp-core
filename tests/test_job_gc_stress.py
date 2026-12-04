"""End-to-end stress & parity tests for JobManager automatic GC and Arc<Value> results."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import contextlib
import json
from pathlib import Path
import shutil
import tempfile
import threading
import time
from typing import Any
from typing import Iterator
import urllib.request

import pytest

from conftest import McpClient
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry


@contextlib.contextmanager
def _temp_dir_ignore_cleanup_errors() -> Iterator[str]:
    path = tempfile.mkdtemp()
    try:
        yield path
    finally:
        shutil.rmtree(path, ignore_errors=True)


def _post(url: str, body: dict[str, Any], sid: str | None = None) -> dict[str, Any]:
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
    }
    if sid is not None:
        headers["Mcp-Session-Id"] = sid
    req = urllib.request.Request(
        url,
        data=json.dumps(body).encode(),
        headers=headers,
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read())


def _init_session(url: str) -> str:
    client = McpClient(url, auto_init=False)
    client.initialize()
    return client.session_id or ""


def _call_tool(url: str, sid: str, req_id: int, name: str, arguments: dict[str, Any]) -> dict[str, Any]:
    return _post(
        url,
        {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        },
        sid=sid,
    )


def _get_job_status(url: str, sid: str, job_id: str, include_result: bool = True) -> tuple[bool, dict[str, Any]]:
    resp = _call_tool(
        url,
        sid,
        9000,
        "jobs_get_status",
        {"job_id": job_id, "include_result": include_result},
    )
    result = resp["result"]
    if result.get("isError"):
        return True, result
    return False, result["structuredContent"]


def _poll_until_terminal(url: str, sid: str, job_id: str, timeout: float = 5.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        is_err, env = _get_job_status(url, sid, job_id, include_result=True)
        if not is_err and env["status"] in {"completed", "failed", "cancelled", "interrupted"}:
            return env
        time.sleep(0.02)
    raise AssertionError(f"job {job_id} did not reach terminal status within {timeout}s")


def _register_multi_dcc_tools(reg: ToolRegistry) -> None:
    for name, dcc in [
        ("maya_rigging__bake_animation", "maya"),
        ("houdini_sim__cook_pyro", "houdini"),
        ("unreal_render__movie_queue", "unreal"),
        ("slow_active_sim", "houdini"),
    ]:
        reg.register(
            name,
            description=f"Async test tool for {dcc}",
            category="test",
            tags=[dcc],
            dcc=dcc,
            version="1.0.0",
            execution="async",
            timeout_hint_secs=60,
        )


def _sqlite_feature_enabled() -> bool:
    cfg = McpHttpConfig(port=0, server_name="sqlite-gc-probe")
    with _temp_dir_ignore_cleanup_errors() as d:
        cfg.job_storage_path = str(Path(d) / "probe.sqlite3")
        reg = ToolRegistry()
        server = McpHttpServer(reg, cfg)
        try:
            handle = server.start()
        except Exception as exc:
            msg = str(exc).lower()
            if "job-persist-sqlite" in msg or "feature" in msg:
                return False
            raise
        try:
            return True
        finally:
            handle.shutdown()


def test_multi_dcc_high_throughput_cap_gc_and_result_parity() -> None:
    reg = ToolRegistry()
    _register_multi_dcc_tools(reg)

    cfg = McpHttpConfig(port=0, server_name="multi-dcc-gc-stress")
    cfg.job_ttl_secs = 60
    cfg.job_max_terminal_jobs = 8

    release_active = threading.Event()
    started_active = threading.Event()

    server = McpHttpServer(reg, cfg)
    server.register_handler(
        "maya_rigging__bake_animation",
        lambda p: {"dcc": "maya", "rig": p.get("rig"), "frames": [101, 102, 103], "ok": True},
    )
    server.register_handler(
        "houdini_sim__cook_pyro",
        lambda p: {"dcc": "houdini", "voxels": 4096, "cache": p.get("cache"), "ok": True},
    )
    server.register_handler(
        "unreal_render__movie_queue",
        lambda p: {"dcc": "unreal", "sequence": p.get("sequence"), "exr_count": 24, "ok": True},
    )

    def _active_handler(params: dict[str, Any]) -> dict[str, Any]:
        started_active.set()
        release_active.wait(timeout=10.0)
        return {"dcc": "houdini", "active_done": True, "tag": params.get("tag")}

    server.register_handler("slow_active_sim", _active_handler)

    handle = server.start()
    url = handle.mcp_url()
    try:
        sid = _init_session(url)

        # Launch one long-running active job that must NEVER be evicted by GC.
        active_resp = _call_tool(url, sid, 1, "slow_active_sim", {"tag": "keep-alive"})
        active_sc = active_resp["result"]["structuredContent"]
        if "job_id" not in active_sc:
            pytest.skip("async dispatch unavailable in current rmcp mode")
        active_job_id = active_sc["job_id"]
        assert started_active.wait(timeout=3.0)

        tools = [
            ("maya_rigging__bake_animation", {"rig": "hero_biped"}),
            ("houdini_sim__cook_pyro", {"cache": "pyro_v04"}),
            ("unreal_render__movie_queue", {"sequence": "/Game/Shots/SH010"}),
        ]

        def _dispatch_one(idx: int) -> tuple[str, str]:
            tool_name, args = tools[idx % len(tools)]
            payload = dict(args)
            payload["batch_idx"] = idx
            resp = _call_tool(url, sid, 100 + idx, tool_name, payload)
            assert resp["result"]["isError"] is False, resp
            sc = resp["result"]["structuredContent"]
            return sc["job_id"], tool_name

        total_jobs = 32
        with ThreadPoolExecutor(max_workers=4) as pool:
            dispatched = list(pool.map(_dispatch_one, range(total_jobs)))

        # Wait for all 32 jobs to finish (note: early ones may already start getting evicted
        # by background GC once > 8 complete, so track how many we observed vs evicted).
        deadline = time.monotonic() + 5.0
        settled_ids: list[tuple[str, str]] = []
        pending_check = list(dispatched)
        while pending_check and time.monotonic() < deadline:
            next_pending: list[tuple[str, str]] = []
            for jid, tool_name in pending_check:
                is_err, env = _get_job_status(url, sid, jid, include_result=True)
                if is_err:
                    # Already completed and evicted by cap GC!
                    settled_ids.append((jid, tool_name))
                elif env["status"] == "completed":
                    settled_ids.append((jid, tool_name))
                    expected_dcc = tool_name.split("_", 1)[0]
                    assert env["result"]["dcc"] == expected_dcc
                    assert env["result"]["ok"] is True
                else:
                    next_pending.append((jid, tool_name))
            pending_check = next_pending
            if pending_check:
                time.sleep(0.02)

        assert not pending_check, f"jobs failed to settle: {pending_check}"

        # Wait for background cap GC to enforce <= 8 terminal jobs retained.
        gc_deadline = time.monotonic() + 3.0
        alive_count = total_jobs
        while time.monotonic() < gc_deadline:
            alive = 0
            for jid, _ in dispatched:
                is_err, _ = _get_job_status(url, sid, jid, include_result=False)
                if not is_err:
                    alive += 1
            alive_count = alive
            if alive_count <= 8:
                break
            time.sleep(0.05)

        assert alive_count <= 8, f"expected <= 8 retained terminal jobs, found {alive_count}"

        # Active running job must remain intact and un-evicted!
        is_err, active_env = _get_job_status(url, sid, active_job_id, include_result=False)
        assert is_err is False
        assert active_env["status"] == "running"

        release_active.set()
        done_active = _poll_until_terminal(url, sid, active_job_id, timeout=5.0)
        assert done_active["status"] == "completed"
        assert done_active["result"] == {"dcc": "houdini", "active_done": True, "tag": "keep-alive"}
    finally:
        release_active.set()
        handle.shutdown()


def test_short_ttl_background_gc_evicts_expired_terminal_jobs() -> None:
    reg = ToolRegistry()
    _register_multi_dcc_tools(reg)

    cfg = McpHttpConfig(port=0, server_name="ttl-gc-test")
    cfg.job_ttl_secs = 1
    cfg.job_max_terminal_jobs = 100

    server = McpHttpServer(reg, cfg)
    server.register_handler("maya_rigging__bake_animation", lambda p: {"ok": True, "dcc": "maya"})
    handle = server.start()
    url = handle.mcp_url()
    try:
        sid = _init_session(url)
        job_ids: list[str] = []
        for idx in range(4):
            resp = _call_tool(url, sid, 10 + idx, "maya_rigging__bake_animation", {"i": idx})
            sc = resp["result"]["structuredContent"]
            if "job_id" not in sc:
                pytest.skip("async dispatch unavailable in current rmcp mode")
            job_ids.append(sc["job_id"])

        for jid in job_ids:
            env = _poll_until_terminal(url, sid, jid, timeout=5.0)
            assert env["result"] == {"ok": True, "dcc": "maya"}

        deadline = time.monotonic() + 4.0
        while time.monotonic() < deadline:
            remaining = sum(1 for jid in job_ids if not _get_job_status(url, sid, jid, include_result=False)[0])
            if remaining == 0:
                break
            time.sleep(0.1)

        for jid in job_ids:
            is_err, _ = _get_job_status(url, sid, jid, include_result=False)
            assert is_err is True, f"expired job {jid} should have been TTL-evicted"
    finally:
        handle.shutdown()


def test_sqlite_cap_gc_persists_eviction_and_recovers_survivors_across_restart() -> None:
    if not _sqlite_feature_enabled():
        pytest.skip("dcc-mcp-core wheel was built without the job-persist-sqlite feature")

    with _temp_dir_ignore_cleanup_errors() as d:
        db = str(Path(d) / "jobs_gc.sqlite3")
        release_active = threading.Event()
        started_active = threading.Event()

        def _build_server(max_terminal_jobs: int) -> tuple[McpHttpServer, Any, str]:
            reg = ToolRegistry()
            _register_multi_dcc_tools(reg)
            cfg = McpHttpConfig(port=0, server_name="sqlite-gc-restart")
            cfg.job_storage_path = db
            cfg.job_ttl_secs = 3600
            cfg.job_max_terminal_jobs = max_terminal_jobs
            srv = McpHttpServer(reg, cfg)
            srv.register_handler(
                "unreal_render__movie_queue",
                lambda p: {"dcc": "unreal", "shot": p.get("shot"), "ok": True},
            )

            def _slow(_p: dict[str, Any]) -> dict[str, Any]:
                started_active.set()
                release_active.wait(timeout=10.0)
                return {"ok": True}

            srv.register_handler("slow_active_sim", _slow)
            hdl = srv.start()
            return srv, hdl, hdl.mcp_url()

        _srv1, hdl1, url1 = _build_server(4)
        ordered_ids: list[str] = []
        active_id: str
        try:
            sid1 = _init_session(url1)
            active_resp = _call_tool(url1, sid1, 1, "slow_active_sim", {})
            active_sc = active_resp["result"]["structuredContent"]
            if "job_id" not in active_sc:
                pytest.skip("async dispatch unavailable in current rmcp mode")
            active_id = active_sc["job_id"]
            assert started_active.wait(timeout=3.0)

            for idx in range(10):
                resp = _call_tool(
                    url1,
                    sid1,
                    20 + idx,
                    "unreal_render__movie_queue",
                    {"shot": f"SH_{idx:03d}"},
                )
                jid = resp["result"]["structuredContent"]["job_id"]
                ordered_ids.append(jid)
                _poll_until_terminal(url1, sid1, jid, timeout=5.0)
                time.sleep(0.02)

            # Wait until cap GC (max 4 terminal jobs) evicts the 6 oldest jobs.
            deadline = time.monotonic() + 4.0
            while time.monotonic() < deadline:
                evicted_old = sum(
                    1 for jid in ordered_ids[:6] if _get_job_status(url1, sid1, jid, include_result=False)[0]
                )
                kept_new = sum(
                    1 for jid in ordered_ids[6:] if not _get_job_status(url1, sid1, jid, include_result=False)[0]
                )
                if evicted_old == 6 and kept_new == 4:
                    break
                time.sleep(0.05)

            for old_jid in ordered_ids[:6]:
                assert _get_job_status(url1, sid1, old_jid, include_result=False)[0] is True
            for new_jid in ordered_ids[6:]:
                is_err, env = _get_job_status(url1, sid1, new_jid, include_result=True)
                assert is_err is False
                assert env["status"] == "completed"
        finally:
            hdl1.shutdown()
            release_active.set()

        # Reopen with a larger cap so recovery of `active_id` as `interrupted`
        # (a 5th terminal row) does not immediately evict `ordered_ids[6]`.
        _srv2, hdl2, url2 = _build_server(10)
        try:
            sid2 = _init_session(url2)
            for old_jid in ordered_ids[:6]:
                assert _get_job_status(url2, sid2, old_jid, include_result=False)[0] is True, (
                    f"evicted job {old_jid} reappeared from SQLite after restart"
                )
            for idx, new_jid in enumerate(ordered_ids[6:], start=6):
                is_err, env = _get_job_status(url2, sid2, new_jid, include_result=True)
                assert is_err is False, f"retained job {new_jid} missing after restart"
                assert env["status"] == "completed"
                assert env["result"] == {"dcc": "unreal", "shot": f"SH_{idx:03d}", "ok": True}

            is_err, active_env = _get_job_status(url2, sid2, active_id, include_result=False)
            assert is_err is False
            assert active_env["status"] == "interrupted"
            assert active_env["error"] == "server restart"
        finally:
            hdl2.shutdown()


@pytest.mark.parametrize("huge_ttl", [10**13, (1 << 64) - 1])
def test_huge_job_ttl_secs_does_not_crash_gc_worker_and_enforces_cap(huge_ttl: int) -> None:
    reg = ToolRegistry()
    _register_multi_dcc_tools(reg)

    cfg = McpHttpConfig(port=0, server_name=f"huge-ttl-{huge_ttl}")
    cfg.job_ttl_secs = huge_ttl
    cfg.job_max_terminal_jobs = 3

    server = McpHttpServer(reg, cfg)
    server.register_handler("maya_rigging__bake_animation", lambda p: {"ok": True, "dcc": "maya", "i": p.get("i")})
    server.register_handler("houdini_sim__cook_pyro", lambda p: {"ok": True, "dcc": "houdini", "i": p.get("i")})

    handle = server.start()
    url = handle.mcp_url()
    try:
        sid = _init_session(url)
        job_ids: list[str] = []
        tools = ["maya_rigging__bake_animation", "houdini_sim__cook_pyro"]
        for idx in range(10):
            resp = _call_tool(url, sid, 50 + idx, tools[idx % len(tools)], {"i": idx})
            sc = resp["result"]["structuredContent"]
            if "job_id" not in sc:
                pytest.skip("async dispatch unavailable in current rmcp mode")
            job_ids.append(sc["job_id"])

        for jid in job_ids:
            # Earlier jobs may already be evicted once > 3 complete; only fail if stuck non-terminal.
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline:
                is_err, env = _get_job_status(url, sid, jid, include_result=False)
                if is_err or env["status"] in {"completed", "failed", "cancelled", "interrupted"}:
                    break
                time.sleep(0.02)
            else:
                raise AssertionError(f"job {jid} did not settle")

        gc_deadline = time.monotonic() + 3.0
        alive = len(job_ids)
        while time.monotonic() < gc_deadline:
            alive = sum(1 for jid in job_ids if not _get_job_status(url, sid, jid, include_result=False)[0])
            if alive <= 3:
                break
            time.sleep(0.05)

        assert alive <= 3, f"expected <= 3 terminal jobs with huge ttl {huge_ttl}, got {alive}"
    finally:
        handle.shutdown()


def test_sqlite_burst_100_async_jobs_no_queue_full_and_cap_gc_syncs_across_restart() -> None:
    if not _sqlite_feature_enabled():
        pytest.skip("dcc-mcp-core wheel was built without the job-persist-sqlite feature")

    with _temp_dir_ignore_cleanup_errors() as d:
        db = str(Path(d) / "burst_100_gc.sqlite3")

        def _build_server(max_terminal_jobs: int) -> tuple[McpHttpServer, Any, str]:
            reg = ToolRegistry()
            _register_multi_dcc_tools(reg)
            reg.register(
                "photoshop_doc__flatten",
                description="Async test tool for photoshop",
                category="test",
                tags=["photoshop"],
                dcc="photoshop",
                version="1.0.0",
                execution="async",
                timeout_hint_secs=60,
            )
            cfg = McpHttpConfig(port=0, server_name="sqlite-burst-100")
            cfg.job_storage_path = db
            cfg.job_ttl_secs = 3600
            cfg.job_max_terminal_jobs = max_terminal_jobs
            srv = McpHttpServer(reg, cfg)
            srv.register_handler(
                "maya_rigging__bake_animation",
                lambda p: {"dcc": "maya", "idx": p.get("idx"), "ok": True},
            )
            srv.register_handler(
                "houdini_sim__cook_pyro",
                lambda p: {"dcc": "houdini", "idx": p.get("idx"), "ok": True},
            )
            srv.register_handler(
                "unreal_render__movie_queue",
                lambda p: {"dcc": "unreal", "idx": p.get("idx"), "ok": True},
            )
            srv.register_handler(
                "photoshop_doc__flatten",
                lambda p: {"dcc": "photoshop", "idx": p.get("idx"), "ok": True},
            )
            hdl = srv.start()
            return srv, hdl, hdl.mcp_url()

        _srv1, hdl1, url1 = _build_server(10)
        base_url1 = url1.rsplit("/mcp", 1)[0]
        job_ids: list[str] = []
        try:
            sid1 = _init_session(url1)
            tools = [
                "maya_rigging__bake_animation",
                "houdini_sim__cook_pyro",
                "unreal_render__movie_queue",
                "photoshop_doc__flatten",
            ]

            def _dispatch(idx: int) -> str:
                resp = _call_tool(url1, sid1, 1000 + idx, tools[idx % len(tools)], {"idx": idx})
                assert resp["result"]["isError"] is False, resp
                sc = resp["result"]["structuredContent"]
                if "job_id" not in sc:
                    raise RuntimeError("async dispatch unavailable")
                return sc["job_id"]

            try:
                with ThreadPoolExecutor(max_workers=8) as pool:
                    job_ids = list(pool.map(_dispatch, range(100)))
            except RuntimeError as exc:
                if "async dispatch unavailable" in str(exc):
                    pytest.skip("async dispatch unavailable in current rmcp mode")
                raise

            pending = list(job_ids)
            settle_deadline = time.monotonic() + 10.0
            while pending and time.monotonic() < settle_deadline:
                next_pending: list[str] = []
                for jid in pending:
                    is_err, env = _get_job_status(url1, sid1, jid, include_result=False)
                    if not is_err and env["status"] not in {"completed", "failed", "cancelled", "interrupted"}:
                        next_pending.append(jid)
                pending = next_pending
                if pending:
                    time.sleep(0.02)
            assert not pending, f"jobs failed to settle: {len(pending)}"

            gc_deadline = time.monotonic() + 5.0
            surviving: list[str] = []
            while time.monotonic() < gc_deadline:
                surviving = [jid for jid in job_ids if not _get_job_status(url1, sid1, jid, include_result=False)[0]]
                if len(surviving) <= 10:
                    break
                time.sleep(0.05)

            assert 0 < len(surviving) <= 10, f"expected 1..=10 surviving jobs, got {len(surviving)}"
            evicted = [jid for jid in job_ids if jid not in set(surviving)]
            assert len(evicted) >= 90

            with urllib.request.urlopen(f"{base_url1}/health", timeout=5) as resp:
                assert resp.status == 200
                health = json.loads(resp.read())
            assert health["job_persistence"]["state"] == "healthy", health
        finally:
            hdl1.shutdown()

        _srv2, hdl2, url2 = _build_server(20)
        try:
            sid2 = _init_session(url2)
            for old_jid in evicted:
                assert _get_job_status(url2, sid2, old_jid, include_result=False)[0] is True, (
                    f"evicted job {old_jid} reappeared after SQLite restart"
                )
            for kept_jid in surviving:
                is_err, env = _get_job_status(url2, sid2, kept_jid, include_result=True)
                assert is_err is False, f"surviving job {kept_jid} missing after SQLite restart"
                assert env["status"] == "completed"
                assert env["result"]["ok"] is True
        finally:
            hdl2.shutdown()
