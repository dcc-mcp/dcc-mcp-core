"""PR 03 regression & high-concurrency tests for SkillCatalog, SkillWatcher, and subprocess execution."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import contextlib
import gc
import json
from pathlib import Path
import threading
import time

import pytest

from conftest import McpClient
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import SkillCatalog
from dcc_mcp_core import SkillRuntimeSummary
from dcc_mcp_core import SkillWatcher
from dcc_mcp_core import ToolRegistry
from dcc_mcp_core import create_skill_server
from dcc_mcp_core import scan_and_load


def _write_skill(
    root: Path,
    name: str,
    dcc: str,
    *,
    description: str = "Test skill",
    runtime_env: str | None = None,
    tools_yaml: str | None = None,
    scripts: dict[str, str] | None = None,
) -> Path:
    skill_dir = root / name
    (skill_dir / "scripts").mkdir(parents=True, exist_ok=True)
    runtime_block = ""
    if runtime_env:
        runtime_block = (
            "    runtimes:\n"
            f"      - name: {runtime_env}\n"
            "        type: env_var\n"
            f"        env: {runtime_env}\n"
            "      - name: sys-pkg\n"
            "        type: python_package\n"
            "        module: json\n"
            "        optional: true\n"
        )
    tools_line = "    tools: tools.yaml\n" if tools_yaml else ""
    (skill_dir / "SKILL.md").write_text(
        "---\n"
        f"name: {name}\n"
        f"description: {description}\n"
        "metadata:\n"
        "  dcc-mcp:\n"
        f"    dcc: {dcc}\n"
        f"    tags: [modeling, {dcc}]\n"
        f"{tools_line}"
        f"{runtime_block}"
        "---\n"
        f"# {name}\n\n"
        f"Markdown body for {name}.\n",
        encoding="utf-8",
    )
    if tools_yaml:
        (skill_dir / "tools.yaml").write_text(tools_yaml, encoding="utf-8")
    if scripts:
        for rel, body in scripts.items():
            (skill_dir / "scripts" / rel).write_text(body, encoding="utf-8")
    return skill_dir


class TestSkillCatalogConcurrencyAndGilRelease:
    def test_concurrent_catalog_operations_with_python_hooks_no_deadlock(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        _write_skill(
            tmp_path,
            "maya-bevel",
            "maya",
            runtime_env="DCC_MCP_PY_TEST_MAYA_ENV",
            tools_yaml="tools:\n  - name: bevel\n    description: bevel edges\n",
        )
        _write_skill(
            tmp_path,
            "blender-sculpt",
            "blender",
            runtime_env="DCC_MCP_PY_TEST_BLENDER_ENV",
            tools_yaml="tools:\n  - name: sculpt\n    description: sculpt mesh\n",
        )
        _write_skill(
            tmp_path,
            "photoshop-retouch",
            "photoshop",
            tools_yaml="tools:\n  - name: retouch\n    description: retouch layer\n",
        )

        registry = ToolRegistry()
        catalog = SkillCatalog(registry)

        hook_calls = 0

        def _transform(meta):
            # Calling back into Python from detached Rust load path must re-attach cleanly.
            return meta

        def _after_load(meta, registered):
            nonlocal hook_calls
            hook_calls += 1

        catalog.set_skill_load_transform(_transform)
        catalog.set_after_load_skill_hook(_after_load)
        assert catalog.discover(extra_paths=[str(tmp_path)]) == 3

        def _reader(idx: int) -> None:
            dcc = ("maya", "blender", "photoshop", None)[idx % 4]
            for _ in range(15):
                hits = catalog.search_skills(query="bevel" if dcc == "maya" else None, dcc=dcc)
                for h in hits:
                    assert isinstance(h.name, str)
                _ = catalog.list_skills()
                info_fast = catalog.get_skill_info("maya-bevel", include_markdown=False)
                assert info_fast is not None
                assert info_fast.get("markdown") is None
                assert len(info_fast["runtimes"]) == 2
                info_full = catalog.get_skill_info("maya-bevel", include_markdown=True)
                assert info_full is not None
                assert "# maya-bevel" in (info_full["markdown"] or "")

        def _writer(idx: int) -> None:
            skills = ["maya-bevel", "blender-sculpt", "photoshop-retouch"]
            target = skills[idx % len(skills)]
            for step in range(10):
                catalog.load_skill(target)
                if step % 2 == 0:
                    with contextlib.suppress(ValueError):
                        catalog.unload_skill(target)
                if step % 3 == 0:
                    catalog.rediscover(extra_paths=[str(tmp_path)])
                    catalog.refresh_runtime_states()

        with ThreadPoolExecutor(max_workers=8) as pool:
            futures = [pool.submit(_reader, i) for i in range(5)] + [pool.submit(_writer, i) for i in range(3)]
            for fut in futures:
                fut.result(timeout=15.0)

        assert hook_calls > 0

    def test_get_skill_info_include_markdown_flag_and_refresh_runtime(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        monkeypatch.delenv("DCC_MCP_PR03_PY_RUNTIME", raising=False)
        _write_skill(
            tmp_path,
            "maya-arnold",
            "maya",
            runtime_env="DCC_MCP_PR03_PY_RUNTIME",
        )

        server = create_skill_server(
            "maya",
            McpHttpConfig(port=0),
            extra_paths=[str(tmp_path)],
        )
        no_md = server.get_skill_info("maya-arnold", include_markdown=False)
        assert no_md is not None
        assert no_md.get("markdown") is None
        assert no_md["runtime"]["state"] == "missing"

        with_md = server.get_skill_info("maya-arnold")
        assert with_md is not None
        assert "# maya-arnold" in (with_md["markdown"] or "")

        catalog = SkillCatalog(ToolRegistry())
        catalog.discover(extra_paths=[str(tmp_path)], dcc_name="maya")
        summary_before = catalog.search_skills(query="arnold", dcc="maya")[0].runtime
        assert isinstance(summary_before, SkillRuntimeSummary)
        assert summary_before.missing == 1

        monkeypatch.setenv("DCC_MCP_PR03_PY_RUNTIME", "enabled")
        catalog.refresh_runtime_states()
        summary_after = catalog.search_skills(query="arnold", dcc="maya")[0].runtime
        assert summary_after is not None
        assert summary_after.missing == 0
        assert summary_after.available == 2

    def test_py_detach_releases_gil_during_scan_and_load(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        for i in range(25):
            _write_skill(tmp_path, f"maya-skill-{i:02d}", "maya")
            _write_skill(tmp_path, f"blender-skill-{i:02d}", "blender")

        ticks = 0
        done = False

        def _ticker() -> int:
            nonlocal ticks
            while not done:
                ticks += 1
                time.sleep(0.001)
            return ticks

        def _scanner() -> int:
            nonlocal done
            try:
                skills, _ = scan_and_load(extra_paths=[str(tmp_path)])
                return len(skills)
            finally:
                done = True

        with ThreadPoolExecutor(max_workers=2) as pool:
            f_tick = pool.submit(_ticker)
            f_scan = pool.submit(_scanner)
            assert f_scan.result(timeout=10.0) == 50
            assert f_tick.result(timeout=10.0) >= 1

    def test_concurrent_discover_and_rediscover_vs_load_unload_no_state_divergence(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        skills_dir = tmp_path / "skills"
        empty_dir = tmp_path / "empty"
        skills_dir.mkdir()
        empty_dir.mkdir()

        skill_names = ["maya-r-0", "maya-r-1", "blender-r-0", "blender-r-1"]
        for idx, name in enumerate(skill_names):
            dcc = "maya" if idx < 2 else "blender"
            _write_skill(
                skills_dir,
                name,
                dcc,
                tools_yaml=f"tools:\n  - name: op_{idx}\n    description: op {idx}\n",
            )

        mismatches: list[str] = []
        for trial in range(55):
            cat = SkillCatalog(ToolRegistry())
            assert cat.discover(extra_paths=[str(skills_dir)]) == len(skill_names)
            stop_event = threading.Event()

            def _loader(worker_idx: int, catalog: SkillCatalog = cat, stop_ev: threading.Event = stop_event) -> None:
                i = 0
                while not stop_ev.is_set():
                    target = skill_names[(worker_idx + i) % len(skill_names)]
                    with contextlib.suppress(ValueError):
                        catalog.load_skill(target)
                    with contextlib.suppress(ValueError):
                        catalog.unload_skill(target)
                    i += 1

            def _discoverer(
                worker_idx: int, catalog: SkillCatalog = cat, stop_ev: threading.Event = stop_event
            ) -> None:
                i = 0
                while not stop_ev.is_set():
                    if (worker_idx + i) % 2 == 0:
                        catalog.discover(extra_paths=[str(empty_dir)])
                    else:
                        catalog.rediscover(extra_paths=[str(skills_dir)])
                    i += 1

            with ThreadPoolExecutor(max_workers=4) as pool:
                futures = [
                    pool.submit(_loader, 0),
                    pool.submit(_loader, 1),
                    pool.submit(_discoverer, 0),
                    pool.submit(_discoverer, 1),
                ]
                time.sleep(0.015)
                stop_event.set()
                for fut in futures:
                    fut.result(timeout=10.0)

            summaries = cat.list_skills()
            assert len(summaries) == len(skill_names)
            for summary in summaries:
                loaded_flag = cat.is_loaded(summary.name)
                info = cat.get_skill_info(summary.name, include_markdown=False)
                assert info is not None
                info_loaded = info["state"] == "loaded"
                if not (loaded_flag == summary.loaded == info_loaded):
                    mismatches.append(
                        f"trial={trial} {summary.name}: is_loaded={loaded_flag}, "
                        f"summary.loaded={summary.loaded}, info.state={info['state']}"
                    )

        assert mismatches == []

    def test_concurrent_load_skill_object_replay_and_load_unload_parity(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        dir_v1 = tmp_path / "v1"
        dir_v2 = tmp_path / "v2"
        dir_v1.mkdir()
        dir_v2.mkdir()

        _write_skill(
            dir_v1,
            "maya-obj",
            "maya",
            tools_yaml="tools:\n  - name: op_v1\n    description: v1 op\n",
        )
        _write_skill(
            dir_v2,
            "maya-obj",
            "maya",
            tools_yaml="tools:\n  - name: op_v2\n    description: v2 op\n",
        )
        _write_skill(
            dir_v1,
            "photoshop-obj",
            "photoshop",
            tools_yaml="tools:\n  - name: ps_v1\n    description: ps v1 op\n",
        )
        _write_skill(
            dir_v2,
            "photoshop-obj",
            "photoshop",
            tools_yaml="tools:\n  - name: ps_v2\n    description: ps v2 op\n",
        )

        cat_v1 = SkillCatalog(ToolRegistry())
        assert cat_v1.discover(extra_paths=[str(dir_v1)]) == 2
        maya_v1 = cat_v1.get_skill("maya-obj")
        ps_v1 = cat_v1.get_skill("photoshop-obj")
        assert maya_v1 is not None and ps_v1 is not None

        cat_v2 = SkillCatalog(ToolRegistry())
        assert cat_v2.discover(extra_paths=[str(dir_v2)]) == 2
        maya_v2 = cat_v2.get_skill("maya-obj")
        ps_v2 = cat_v2.get_skill("photoshop-obj")
        assert maya_v2 is not None and ps_v2 is not None

        replay_state_json = json.dumps(
            {
                "version": 1,
                "skills": [
                    {"name": "maya-obj", "version": "1.0.0", "skill_path": None, "loaded_at_ms": 0},
                    {"name": "photoshop-obj", "version": "1.0.0", "skill_path": None, "loaded_at_ms": 0},
                ],
                "active_groups": [],
            }
        )

        state_mismatches: list[str] = []
        empty_ok_returns = 0
        count_lock = threading.Lock()
        skill_names = ["maya-obj", "photoshop-obj"]

        for trial in range(60):
            reg = ToolRegistry()
            cat = SkillCatalog(reg)
            assert cat.discover(extra_paths=[str(dir_v1)]) == 2
            stop_event = threading.Event()

            def _record_empty(tools: list[str]) -> None:
                nonlocal empty_ok_returns
                if len(tools) == 0:
                    with count_lock:
                        empty_ok_returns += 1

            def _obj_worker(metas: tuple, catalog: SkillCatalog = cat, stop_ev: threading.Event = stop_event) -> None:
                i = 0
                while not stop_ev.is_set():
                    meta = metas[i % len(metas)]
                    with contextlib.suppress(ValueError):
                        _record_empty(catalog.load_skill_object(meta))
                    i += 1

            def _load_unload_worker(catalog: SkillCatalog = cat, stop_ev: threading.Event = stop_event) -> None:
                i = 0
                while not stop_ev.is_set():
                    target = skill_names[i % len(skill_names)]
                    with contextlib.suppress(ValueError):
                        _record_empty(catalog.load_skill(target))
                    if i % 3 == 0:
                        with contextlib.suppress(ValueError):
                            catalog.unload_skill(target)
                    i += 1

            def _replay_worker(catalog: SkillCatalog = cat, stop_ev: threading.Event = stop_event) -> None:
                while not stop_ev.is_set():
                    catalog.replay_loaded(replay_state_json, "ignore_version")

            with ThreadPoolExecutor(max_workers=4) as pool:
                futures = [
                    pool.submit(_obj_worker, (maya_v1, ps_v1)),
                    pool.submit(_obj_worker, (maya_v2, ps_v2)),
                    pool.submit(_load_unload_worker),
                    pool.submit(_replay_worker),
                ]
                time.sleep(0.015)
                stop_event.set()
                for fut in futures:
                    fut.result(timeout=10.0)

            summaries = {s.name: s for s in cat.list_skills()}
            assert set(summaries) == set(skill_names)
            expected_total_actions = 0
            for name in skill_names:
                is_loaded = cat.is_loaded(name)
                summary = summaries[name]
                info = cat.get_skill_info(name, include_markdown=False)
                assert info is not None
                reg_tools = sorted(a["name"] for a in reg.list_actions() if a.get("skill_name") == name)
                info_tools = sorted(info["registered_tools"])
                expected_total_actions += len(info_tools)
                if not (is_loaded == summary.loaded == (info["state"] == "loaded")):
                    state_mismatches.append(
                        f"trial={trial} {name}: is_loaded={is_loaded}, "
                        f"summary.loaded={summary.loaded}, info.state={info['state']}"
                    )
                if reg_tools != info_tools:
                    state_mismatches.append(f"trial={trial} {name}: reg_tools={reg_tools} != info_tools={info_tools}")
                if is_loaded and len(info_tools) != 1:
                    state_mismatches.append(f"trial={trial} {name}: loaded with registered_tools={info_tools}")
                if not is_loaded and info_tools:
                    state_mismatches.append(f"trial={trial} {name}: unloaded with registered_tools={info_tools}")

            if len(reg.list_actions()) != expected_total_actions:
                state_mismatches.append(
                    f"trial={trial}: total reg.list_actions={len(reg.list_actions())} != {expected_total_actions}"
                )

        assert empty_ok_returns == 0
        assert state_mismatches == []


class TestSubprocessTimeoutAndLargePayload:
    def test_timeout_hint_secs_kills_hanging_script_via_mcp_server(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        monkeypatch.setenv("DCC_MCP_ALLOW_AMBIENT_PYTHON", "1")
        _write_skill(
            tmp_path,
            "blender-hang",
            "blender",
            tools_yaml=(
                "tools:\n"
                "  - name: hang_op\n"
                "    description: hangs until killed\n"
                "    timeout_hint_secs: 1\n"
                "    source_file: scripts/hang_op.py\n"
            ),
            scripts={"hang_op.py": "import time\ntime.sleep(30)\n"},
        )

        server = create_skill_server(
            "blender",
            McpHttpConfig(port=0),
            extra_paths=[str(tmp_path)],
        )
        with server.start() as handle:
            client = McpClient(handle.mcp_url())
            code, load_resp = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "load_skill", "arguments": {"skill_name": "blender-hang"}},
                }
            )
            assert code == 200, load_resp

            t0 = time.monotonic()
            code, call_resp = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {"name": "blender_hang__hang_op", "arguments": {}},
                }
            )
            elapsed = time.monotonic() - t0
            assert code == 200
            assert elapsed < 5.0
            payload_text = json.dumps(call_resp)
            assert "timed out" in payload_text.lower()

    def test_large_stdin_payload_ignored_by_script_no_deadlock(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        monkeypatch.setenv("DCC_MCP_ALLOW_AMBIENT_PYTHON", "1")
        _write_skill(
            tmp_path,
            "photoshop-batch",
            "photoshop",
            tools_yaml=(
                "tools:\n"
                "  - name: big_op\n"
                "    description: ignores stdin and emits large json\n"
                "    timeout_hint_secs: 10\n"
                "    input_schema:\n"
                "      type: object\n"
                "      properties:\n"
                "        payload:\n"
                "          type: string\n"
                "    source_file: scripts/big_op.py\n"
            ),
            scripts={"big_op.py": "import json\nprint(json.dumps({'ok': True, 'out': 'z' * 131072}))\n"},
        )

        server = create_skill_server(
            "photoshop",
            McpHttpConfig(port=0),
            extra_paths=[str(tmp_path)],
        )
        with server.start() as handle:
            client = McpClient(handle.mcp_url())
            code, _ = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "load_skill", "arguments": {"skill_name": "photoshop-batch"}},
                }
            )
            assert code == 200

            code, call_resp = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "photoshop_batch__big_op",
                        "arguments": {"payload": "a" * (300 * 1024)},
                    },
                }
            )
            assert code == 200
            content_text = call_resp["result"]["content"][0]["text"]
            parsed = json.loads(content_text)
            assert parsed["ok"] is True
            assert len(parsed["out"]) == 131072


class TestSkillWatcherMultiDccFixes:
    def test_multi_dcc_selective_reload_reentrant_callback_and_gc_drop(self, tmp_path: Path) -> None:
        maya_dir = tmp_path / "maya"
        blender_dir = tmp_path / "blender"
        maya_dir.mkdir()
        blender_dir.mkdir()

        _write_skill(maya_dir, "maya-rig", "maya", description="Initial maya rig")
        _write_skill(blender_dir, "blender-mesh", "blender", description="Blender mesh")

        w = SkillWatcher(debounce_ms=40)
        cb_ok = 0
        cb_errors: list[str] = []
        reentrant_registered = False

        def _on_reload() -> None:
            nonlocal cb_ok, reentrant_registered
            try:
                _ = w.skills()
                _ = w.watched_paths()
                _ = w.skill_count()
                if not reentrant_registered:
                    reentrant_registered = True
                    w.on_reload(lambda: None)
                cb_ok += 1
            except Exception as exc:
                cb_errors.append(repr(exc))

        w.on_reload(_on_reload)
        w.watch(str(maya_dir))
        w.watch(str(blender_dir))
        assert w.skill_count() == 2
        assert cb_errors == []
        assert cb_ok >= 2
        assert reentrant_registered

        # Modify maya-rig SKILL.md and wait for debounced selective reload.
        (maya_dir / "maya-rig" / "SKILL.md").write_text(
            "---\n"
            "name: maya-rig\n"
            "description: Updated maya rig\n"
            "metadata:\n"
            "  dcc-mcp:\n"
            "    dcc: maya\n"
            "---\n"
            "# maya-rig\n",
            encoding="utf-8",
        )

        deadline = time.monotonic() + 4.0
        while time.monotonic() < deadline:
            by_name = {s.name: s for s in w.skills()}
            if by_name.get("maya-rig") and by_name["maya-rig"].description == "Updated maya rig":
                break
            time.sleep(0.03)

        by_name = {s.name: s for s in w.skills()}
        assert by_name["maya-rig"].description == "Updated maya rig"
        assert "blender-mesh" in by_name

        # Unwatch must also invoke re-entrant callbacks without Already mutably borrowed.
        assert w.unwatch(str(maya_dir)) is True
        assert cb_errors == []
        assert cb_ok >= 3

        # Manual reload with re-entrant callback must not deadlock, and GC drop
        # must detach the GIL cleanly before joining the debounce thread.
        w.reload()
        assert cb_errors == []
        assert cb_ok >= 4

        t0 = time.monotonic()
        del w
        gc.collect()
        assert time.monotonic() - t0 < 1.0

    def test_concurrent_watcher_skills_read_during_watch_and_unwatch_no_borrow_error(self, tmp_path: Path) -> None:
        bulk_dir = tmp_path / "bulk"
        bulk_dir.mkdir()
        for i in range(15):
            _write_skill(bulk_dir, f"maya-bulk-{i:02d}", "maya")
            _write_skill(bulk_dir, f"blender-bulk-{i:02d}", "blender")

        w2 = SkillWatcher(debounce_ms=40)
        conc_errors: list[str] = []
        watch_errors: list[str] = []
        stop = False

        def _reader() -> None:
            while not stop:
                try:
                    _ = w2.skills()
                    _ = w2.watched_paths()
                    _ = w2.skill_count()
                except Exception as exc:
                    conc_errors.append(repr(exc))

        with ThreadPoolExecutor(max_workers=1) as pool:
            fut = pool.submit(_reader)
            try:
                for _ in range(5):
                    try:
                        w2.watch(str(bulk_dir))
                        assert w2.unwatch(str(bulk_dir)) is True
                    except Exception as exc:
                        watch_errors.append(repr(exc))
            finally:
                stop = True
            fut.result(timeout=10.0)

        assert conc_errors == []
        assert watch_errors == []

    def test_concurrent_watch_and_unwatch_same_path_no_borrow_error_or_deadlock(self, tmp_path: Path) -> None:
        shared_dir = tmp_path / "shared"
        shared_dir.mkdir()
        _write_skill(shared_dir, "maya-same", "maya")
        _write_skill(shared_dir, "photoshop-same", "photoshop")

        w = SkillWatcher(debounce_ms=30)
        errors: list[str] = []
        w.on_reload(lambda: w.skills())

        for _ in range(20):
            barrier = threading.Barrier(3)

            def _watch(bar: threading.Barrier = barrier) -> None:
                bar.wait()
                try:
                    w.watch(str(shared_dir))
                except Exception as exc:
                    errors.append(f"watch:{exc!r}")

            def _unwatch(bar: threading.Barrier = barrier) -> None:
                bar.wait()
                try:
                    w.unwatch(str(shared_dir))
                except Exception as exc:
                    errors.append(f"unwatch:{exc!r}")

            def _reader(bar: threading.Barrier = barrier) -> None:
                bar.wait()
                for _ in range(25):
                    try:
                        _ = w.skills()
                        _ = w.watched_paths()
                        _ = w.skill_count()
                    except Exception as exc:
                        errors.append(f"read:{exc!r}")

            with ThreadPoolExecutor(max_workers=3) as pool:
                futs = [pool.submit(_watch), pool.submit(_unwatch), pool.submit(_reader)]
                for fut in futs:
                    fut.result(timeout=10.0)

            watched = w.watched_paths()
            count = w.skill_count()
            assert bool(watched) == (count == 2)
            if watched:
                assert w.unwatch(str(shared_dir)) is True
                assert w.watched_paths() == []
                assert w.skill_count() == 0

        assert errors == []

    def test_gc_drop_during_inflight_debounced_reload_callback_no_deadlock(self, tmp_path: Path) -> None:
        maya_dir = tmp_path / "maya"
        maya_dir.mkdir()
        _write_skill(maya_dir, "maya-live", "maya", description="v1")

        w = SkillWatcher(debounce_ms=15)
        cb_started = threading.Event()
        cb_finished = threading.Event()
        initial_done = threading.Event()

        def _on_reload() -> None:
            if not initial_done.is_set():
                initial_done.set()
                return
            cb_started.set()
            # Release and re-acquire the GIL inside `time.sleep` so `del w; gc.collect()`
            # must detach the GIL before joining the debounce thread; without detach,
            # `PyEval_RestoreThread` inside `time.sleep` deadlocks with `join()`.
            time.sleep(0.02)
            cb_finished.set()

        w.on_reload(_on_reload)
        w.watch(str(maya_dir))
        assert initial_done.wait(timeout=2.0)

        _write_skill(maya_dir, "maya-live", "maya", description="v2")
        assert cb_started.wait(timeout=3.0)

        t0 = time.monotonic()
        del w
        gc.collect()
        assert time.monotonic() - t0 < 2.0
        assert cb_finished.is_set()


class TestIteration4CatalogRaces:
    def test_cross_dcc_load_skill_object_and_rediscover_no_shard_corruption(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        dir_maya = tmp_path / "maya"
        dir_ps = tmp_path / "ps"
        dir_anchor = tmp_path / "anchor"
        dir_maya.mkdir()
        dir_ps.mkdir()
        dir_anchor.mkdir()

        _write_skill(
            dir_maya,
            "shared-obj",
            "maya",
            tools_yaml="tools:\n  - name: maya_op\n    description: maya op\n",
        )
        _write_skill(
            dir_ps,
            "shared-obj",
            "photoshop",
            tools_yaml="tools:\n  - name: ps_op\n    description: ps op\n",
        )
        _write_skill(
            dir_anchor,
            "blender-anchor",
            "blender",
            tools_yaml="tools:\n  - name: bl_op\n    description: blender op\n",
        )

        cat_maya = SkillCatalog(ToolRegistry())
        assert cat_maya.discover(extra_paths=[str(dir_maya)]) == 1
        maya_meta = cat_maya.get_skill("shared-obj")
        assert maya_meta is not None

        cat_ps = SkillCatalog(ToolRegistry())
        assert cat_ps.discover(extra_paths=[str(dir_ps)]) == 1
        ps_meta = cat_ps.get_skill("shared-obj")
        assert ps_meta is not None

        corrupted_dcc_shards = 0
        for trial in range(90):
            cat = SkillCatalog(ToolRegistry())
            barrier = threading.Barrier(3)

            def _load_maya(catalog: SkillCatalog = cat, bar: threading.Barrier = barrier) -> None:
                bar.wait()
                with contextlib.suppress(ValueError):
                    catalog.load_skill_object(maya_meta)

            def _load_ps(catalog: SkillCatalog = cat, bar: threading.Barrier = barrier) -> None:
                bar.wait()
                with contextlib.suppress(ValueError):
                    catalog.load_skill_object(ps_meta)

            def _discover(catalog: SkillCatalog = cat, bar: threading.Barrier = barrier) -> None:
                bar.wait()
                catalog.discover(extra_paths=[str(dir_anchor)])

            with ThreadPoolExecutor(max_workers=3) as pool:
                futs = [pool.submit(_load_maya), pool.submit(_load_ps), pool.submit(_discover)]
                for fut in futs:
                    fut.result(timeout=10.0)

            info = cat.get_skill_info("shared-obj", include_markdown=False)
            assert info is not None
            actual_dcc = info["dcc"]
            other_dcc = "photoshop" if actual_dcc == "maya" else "maya"

            actual_hits = [s.name for s in cat.search_skills(dcc=actual_dcc) if s.name == "shared-obj"]
            other_hits = [s.name for s in cat.search_skills(dcc=other_dcc) if s.name == "shared-obj"]
            if actual_hits != ["shared-obj"] or other_hits != []:
                corrupted_dcc_shards += 1

            # Follow-up sequential load_skill_object must keep shards consistent.
            next_meta = ps_meta if actual_dcc == "maya" else maya_meta
            cat.load_skill_object(next_meta)
            assert [s.name for s in cat.search_skills(dcc=other_dcc) if s.name == "shared-obj"] == ["shared-obj"]
            assert [s.name for s in cat.search_skills(dcc=actual_dcc) if s.name == "shared-obj"] == []

            if trial % 10 == 0:
                cat.rediscover(extra_paths=[str(dir_anchor)])
                assert cat.search_skills(dcc="maya") == []
                assert cat.search_skills(dcc="photoshop") == []

        assert corrupted_dcc_shards == 0

    def test_replay_loaded_vs_unload_and_rediscover_no_orphan_active_groups(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS", "1")
        skills_dir = tmp_path / "skills"
        empty_dir = tmp_path / "empty"
        skills_dir.mkdir()
        empty_dir.mkdir()

        skill_dir = _write_skill(
            skills_dir,
            "photoshop-obj",
            "photoshop",
            tools_yaml="tools:\n  - name: ps_op\n    description: ps op\n    group: default_grp\n",
        )
        (skill_dir / "SKILL.md").write_text(
            "---\n"
            "name: photoshop-obj\n"
            "description: Test skill\n"
            "metadata:\n"
            "  dcc-mcp:\n"
            "    dcc: photoshop\n"
            "    tags: [modeling, photoshop]\n"
            "    tools: tools.yaml\n"
            "    groups:\n"
            "      - name: default_grp\n"
            "        default_active: true\n"
            "---\n"
            "# photoshop-obj\n",
            encoding="utf-8",
        )

        replay_state_json = json.dumps(
            {
                "version": 1,
                "skills": [
                    {"name": "photoshop-obj", "version": "1.0.0", "skill_path": None, "loaded_at_ms": 0},
                ],
                "active_groups": ["photoshop-obj:default_grp"],
            }
        )

        unloaded_with_active_groups = 0
        orphan_active_groups_after_remove = 0

        for _ in range(60):
            cat = SkillCatalog(ToolRegistry())
            assert cat.discover(extra_paths=[str(skills_dir)]) == 1
            cat.load_skill("photoshop-obj")

            barrier = threading.Barrier(2)

            def _replay(catalog: SkillCatalog = cat, bar: threading.Barrier = barrier) -> None:
                bar.wait()
                catalog.replay_loaded(replay_state_json, "ignore_version")

            def _unload(catalog: SkillCatalog = cat, bar: threading.Barrier = barrier) -> None:
                bar.wait()
                with contextlib.suppress(ValueError):
                    catalog.unload_skill("photoshop-obj")

            with ThreadPoolExecutor(max_workers=2) as pool:
                futs = [pool.submit(_replay), pool.submit(_unload)]
                for fut in futs:
                    fut.result(timeout=10.0)

            if not cat.is_loaded("photoshop-obj") and cat.active_groups() != []:
                unloaded_with_active_groups += 1

            cat.rediscover(extra_paths=[str(empty_dir)])
            if cat.active_groups() != []:
                orphan_active_groups_after_remove += 1

        assert unloaded_with_active_groups == 0
        assert orphan_active_groups_after_remove == 0
