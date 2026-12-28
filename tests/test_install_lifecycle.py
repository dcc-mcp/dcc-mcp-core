"""Tests for import-light adapter install lifecycle helpers."""

from __future__ import annotations

import errno
from http.server import BaseHTTPRequestHandler
from http.server import HTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import types

import pytest

import dcc_mcp_core._install_lifecycle_readiness as readiness_lifecycle
import dcc_mcp_core._install_lifecycle_runtime as runtime_lifecycle
import dcc_mcp_core._install_lifecycle_sidecar as sidecar_lifecycle
import dcc_mcp_core.install_lifecycle as lifecycle
import dcc_mcp_core.install_lifecycle_cli as lifecycle_cli

REPO_ROOT = Path(__file__).resolve().parent.parent


def test_install_lifecycle_library_does_not_own_cli_parser() -> None:
    assert not hasattr(lifecycle, "main")


def _start_probe_server(
    response_payload: object,
    *,
    content_type: str = "application/json",
    require_sse_accept: bool = False,
    echo_request_id: bool = True,
) -> tuple[HTTPServer, str, list[dict]]:
    requests: list[dict] = []

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            accept = self.headers.get("accept", "")
            if require_sse_accept and ("application/json" not in accept or "text/event-stream" not in accept):
                body = json.dumps({"error": "Not Acceptable"}).encode("utf-8")
                self.send_response(406)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return

            length = int(self.headers.get("content-length", "0"))
            req = json.loads(self.rfile.read(length).decode("utf-8"))
            requests.append(req)
            if isinstance(response_payload, str):
                body_text = response_payload.replace("__REQUEST_ID__", str(req.get("id", "")))
                body = body_text.encode("utf-8")
            else:
                payload = dict(response_payload)
                if echo_request_id and "id" not in payload:
                    payload["id"] = req.get("id")
                body = json.dumps(payload).encode("utf-8")
            self.send_response(200)
            self.send_header("content-type", content_type)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, _format: str, *args: object) -> None:
            return

    server = HTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    url = f"http://127.0.0.1:{server.server_port}/mcp"
    return server, url, requests


def _write_ready_sidecar_registry(tmp_path: Path) -> Path:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "host_rpc_uri": "commandport://127.0.0.1:6000",
                        "dispatch_status": "ready",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )
    return registry


def test_package_import_does_not_load_core_in_fresh_process() -> None:
    script = """
import json
import sys

import dcc_mcp_core
print(json.dumps({"after_package": "dcc_mcp_core._core" in sys.modules}))

import dcc_mcp_core.install_lifecycle
print(json.dumps({"after_lifecycle": "dcc_mcp_core._core" in sys.modules}))
"""
    env = os.environ.copy()
    env["PYTHONPATH"] = str(REPO_ROOT / "python")
    result = subprocess.run(
        [sys.executable, "-c", script],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    rows = [json.loads(line) for line in result.stdout.splitlines()]
    assert rows == [{"after_package": False}, {"after_lifecycle": False}]


def test_default_registry_dir_has_one_runtime_owner() -> None:
    assert lifecycle.default_registry_dir is runtime_lifecycle.default_registry_dir
    assert sidecar_lifecycle.default_registry_dir is runtime_lifecycle.default_registry_dir


def test_registry_inventory_ignores_redirected_temp(monkeypatch, tmp_path: Path) -> None:
    user_home = tmp_path / "user"
    registry = user_home / ".dcc-mcp" / "registry-live"
    registry.mkdir(parents=True)
    (registry / "services.json").write_text(
        json.dumps([{"dcc_type": dcc, "pid": os.getpid()} for dcc in ("houdini", "photoshop")]),
        encoding="utf-8",
    )
    monkeypatch.delenv("DCC_MCP_REGISTRY_DIR", raising=False)
    monkeypatch.delenv("LOCALAPPDATA", raising=False)
    if os.name == "nt":
        monkeypatch.delenv("HOME", raising=False)
        monkeypatch.setenv("USERPROFILE", str(user_home))
    else:
        monkeypatch.setenv("HOME", str(user_home))
    for name in ("TEMP", "TMP", "TMPDIR"):
        monkeypatch.setenv(name, str(tmp_path / "agent-temp"))

    assert lifecycle.default_registry_dir() == str(registry)
    result = lifecycle.query_runtime_state()
    assert {entry["dcc_type"] for entry in result["entries"]} == {"houdini", "photoshop"}
    assert not (tmp_path / "agent-temp" / "dcc-mcp-registry").exists()


def _use_isolated_user_registry(monkeypatch, tmp_path: Path) -> tuple[Path, Path]:
    user_home = tmp_path / "user"
    agent_temp = tmp_path / "agent-temp"
    agent_temp.mkdir()
    monkeypatch.delenv("DCC_MCP_REGISTRY_DIR", raising=False)
    if os.name == "nt":
        monkeypatch.delenv("HOME", raising=False)
        monkeypatch.setenv("USERPROFILE", str(user_home))
    else:
        monkeypatch.setenv("HOME", str(user_home))
    monkeypatch.setattr(tempfile, "tempdir", str(agent_temp))
    return user_home / ".dcc-mcp" / "registry-live", agent_temp / "dcc-mcp-registry"


def _write_registry(directory: Path, rows: list[dict]) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "services.json").write_text(json.dumps(rows), encoding="utf-8")


def test_registry_inventory_includes_live_hosts_from_the_legacy_registry(monkeypatch, tmp_path: Path) -> None:
    registry, legacy = _use_isolated_user_registry(monkeypatch, tmp_path)
    _write_registry(registry, [{"dcc_type": "maya", "instance_id": "maya-1", "pid": os.getpid()}])
    _write_registry(
        legacy,
        [
            {"dcc_type": "nuke", "instance_id": "nuke-1", "pid": os.getpid()},
            {"dcc_type": "maya", "instance_id": "maya-1", "pid": os.getpid(), "port": 9},
            {"dcc_type": "houdini", "instance_id": "houdini-1", "pid": 2**31 - 2},
            {"dcc_type": "__gateway__", "instance_id": "gateway-1", "pid": os.getpid()},
        ],
    )

    result = lifecycle.query_runtime_state()

    assert result["registry_dir"] == str(registry)
    by_type = {entry["dcc_type"]: entry for entry in result["entries"]}
    assert set(by_type) == {"maya", "nuke"}
    assert by_type["maya"]["port"] == 0
    assert "legacy_registry" not in by_type["maya"]
    assert by_type["nuke"]["legacy_registry"] is True
    assert by_type["nuke"]["registry_dir"] == str(legacy)


def test_custom_registry_never_reads_the_legacy_registry(monkeypatch, tmp_path: Path) -> None:
    _, legacy = _use_isolated_user_registry(monkeypatch, tmp_path)
    _write_registry(legacy, [{"dcc_type": "nuke", "instance_id": "nuke-1", "pid": os.getpid()}])
    studio = tmp_path / "studio-registry"
    _write_registry(studio, [])

    assert lifecycle.query_runtime_state(studio)["entries"] == []


def test_registry_override_does_not_require_user_home(monkeypatch, tmp_path: Path) -> None:
    monkeypatch.setenv("DCC_MCP_REGISTRY_DIR", str(tmp_path))

    def unavailable_home() -> Path:
        raise RuntimeError("Cannot determine home directory")

    monkeypatch.setattr(Path, "home", unavailable_home)
    assert lifecycle.default_registry_dir() == str(tmp_path)


def test_registry_does_not_fall_back_to_temp_without_user_home(monkeypatch) -> None:
    monkeypatch.delenv("DCC_MCP_REGISTRY_DIR", raising=False)
    monkeypatch.delenv("USERPROFILE", raising=False)
    monkeypatch.delenv("HOME", raising=False)

    def unavailable_home() -> Path:
        raise RuntimeError("Cannot determine home directory")

    monkeypatch.setattr(Path, "home", unavailable_home)
    with pytest.raises(RuntimeError, match="Cannot determine home directory"):
        lifecycle.default_registry_dir()


def test_registry_rejects_relative_user_home(monkeypatch) -> None:
    monkeypatch.delenv("DCC_MCP_REGISTRY_DIR", raising=False)
    monkeypatch.setenv("USERPROFILE" if os.name == "nt" else "HOME", "relative-home")
    with pytest.raises(RuntimeError, match="set DCC_MCP_REGISTRY_DIR explicitly"):
        lifecycle.default_registry_dir()


def test_top_level_lifecycle_export_does_not_load_core_in_fresh_process() -> None:
    script = """
import json
import sys

from dcc_mcp_core import inspect_install_root
from dcc_mcp_core import sidecar_host_rpc_dispatch_contract

print(json.dumps({
    "core_loaded": "dcc_mcp_core._core" in sys.modules,
    "module": inspect_install_root.__module__,
    "sidecar_contract_module": sidecar_host_rpc_dispatch_contract.__module__,
    "sidecar_contract_status": sidecar_host_rpc_dispatch_contract("stub://localhost:0")["status"],
}))
"""
    env = os.environ.copy()
    env["PYTHONPATH"] = str(REPO_ROOT / "python")
    result = subprocess.run(
        [sys.executable, "-c", script],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )

    assert json.loads(result.stdout) == {
        "core_loaded": False,
        "module": "dcc_mcp_core.install_lifecycle",
        "sidecar_contract_module": "dcc_mcp_core._install_lifecycle_sidecar",
        "sidecar_contract_status": "test_only",
    }


def test_module_cli_inspect_returns_json_without_loading_core(tmp_path: Path) -> None:
    install_root = tmp_path / "adapter"
    install_root.mkdir()
    script = """
import json
import runpy
import sys

sys.argv = [
    "dcc_mcp_core.install_lifecycle",
    "inspect",
    sys.argv[1],
]
try:
    runpy.run_module("dcc_mcp_core.install_lifecycle", run_name="__main__")
except SystemExit as exc:
    code = exc.code
else:
    code = 0
print(json.dumps({"core_loaded": "dcc_mcp_core._core" in sys.modules, "exit_code": code}))
"""
    env = os.environ.copy()
    env["PYTHONPATH"] = str(REPO_ROOT / "python")
    result = subprocess.run(
        [sys.executable, "-c", script, str(install_root)],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    payload, end = json.JSONDecoder().raw_decode(result.stdout)
    trailer = json.loads(result.stdout[end:].strip())

    assert payload["success"] is True
    assert payload["status"] == "ok"
    assert trailer == {"core_loaded": False, "exit_code": 0}


def test_inspect_install_root_reports_loaded_native_artifact(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    native = tmp_path / "dcc_mcp_core" / "_core.pyd"
    native.parent.mkdir()
    native.write_bytes(b"placeholder")
    fake_core = types.ModuleType("dcc_mcp_core._core")
    fake_core.__file__ = str(native)
    monkeypatch.setitem(sys.modules, "dcc_mcp_core._core", fake_core)

    result = lifecycle.inspect_install_root(tmp_path)

    assert result["status"] == "requires_restart"
    assert result["requires_restart"] is True
    assert result["locked_path"] == str(native.resolve())
    assert result["loaded_native_artifacts"] == [{"module": "dcc_mcp_core._core", "path": str(native.resolve())}]


def test_safe_remove_tree_classifies_windows_permission_error(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    install_root = tmp_path / "adapter"
    locked = install_root / "dcc_mcp_core" / "_core.pyd"
    locked.parent.mkdir(parents=True)
    locked.write_bytes(b"placeholder")

    def deny_remove(_path: str) -> None:
        raise PermissionError(errno.EACCES, "Access is denied", str(locked))

    monkeypatch.setattr(lifecycle.shutil, "rmtree", deny_remove)
    monkeypatch.setattr(lifecycle, "_is_windows_lock_error", lambda _exc: True)

    result = lifecycle.safe_remove_tree(install_root)

    assert result["status"] == "requires_restart"
    assert result["requires_restart"] is True
    assert result["reason"] == "windows_file_lock"
    assert result["locked_path"] == str(locked.resolve())
    assert result["deferred_operation"] == {
        "operation": "remove_tree",
        "path": str(install_root.resolve()),
    }


def test_windows_lock_classifier_ignores_posix_permission_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(lifecycle.os, "name", "posix")

    assert lifecycle._is_windows_lock_error(PermissionError(errno.EACCES, "Permission denied")) is False


def test_windows_lock_classifier_accepts_windows_permission_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(lifecycle.os, "name", "nt")

    assert lifecycle._is_windows_lock_error(PermissionError(errno.EACCES, "Access is denied")) is True


def test_safe_replace_tree_copies_after_remove(tmp_path: Path) -> None:
    source = tmp_path / "new"
    destination = tmp_path / "installed"
    source.mkdir()
    (source / "module.py").write_text("VALUE = 1\n", encoding="utf-8")
    destination.mkdir()
    (destination / "old.py").write_text("OLD = 1\n", encoding="utf-8")

    result = lifecycle.safe_replace_tree(source, destination)

    assert result["status"] == "replaced"
    assert (destination / "module.py").read_text(encoding="utf-8") == "VALUE = 1\n"
    assert not (destination / "old.py").exists()


def test_query_runtime_state_reads_sidecar_pid(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "11111111-1111-1111-1111-111111111111",
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "status": "available",
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "host_rpc_uri": "commandport://127.0.0.1:6000",
                        "host_rpc_scheme": "commandport",
                        "dispatch_status": "ready",
                        "dispatch_ready_at_unix": "1800000000",
                        "gateway_runtime_mode": "daemon-backed",
                        "gateway_guardian_enabled": "true",
                    },
                },
                {
                    "dcc_type": "photoshop",
                    "instance_id": "22222222-2222-2222-2222-222222222222",
                    "host": "127.0.0.1",
                    "port": 18813,
                    "pid": 3456,
                    "metadata": {},
                },
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.query_runtime_state(registry, dcc_type="maya", role="per-dcc-sidecar")

    assert result["total"] == 1
    assert result["entries"][0]["dcc_type"] == "maya"
    assert result["entries"][0]["parent_pid"] == os.getpid()
    assert result["entries"][0]["sidecar_pid"] == os.getpid()
    assert result["entries"][0]["runtime_pid"] == os.getpid()
    assert result["entries"][0]["mcp_url"] == "http://127.0.0.1:18812/mcp"
    assert result["entries"][0]["host_rpc_uri"] == "commandport://127.0.0.1:6000"
    assert result["entries"][0]["host_rpc_scheme"] == "commandport"
    assert result["entries"][0]["dispatch_status"] == "ready"
    assert result["entries"][0]["dispatch_ready"] is True
    assert result["entries"][0]["gateway_runtime_mode"] == "daemon-backed"
    assert result["entries"][0]["gateway_guardian_enabled"] is True
    assert result["entries"][0]["gateway_recovery_driver"] == "daemon_guardian"
    assert result["entries"][0]["registration_refresh_mode"] == "file_registry_heartbeat"
    assert result["entries"][0]["dispatch"] == {
        "reported": True,
        "status": "ready",
        "ready": True,
        "ready_at_unix": "1800000000",
        "host_rpc_uri": "commandport://127.0.0.1:6000",
        "host_rpc_scheme": "commandport",
        "failure_stage": None,
        "failure_reason": None,
    }


def test_query_runtime_state_marks_missing_dispatch_not_reported(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "photoshop",
                    "instance_id": "22222222-2222-2222-2222-222222222222",
                    "host": "127.0.0.1",
                    "port": 18813,
                    "pid": os.getpid(),
                    "metadata": {},
                }
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.query_runtime_state(registry, dcc_type="photoshop")

    assert result["total"] == 1
    assert result["entries"][0]["dispatch_status"] is None
    assert result["entries"][0]["dispatch_ready"] is False
    assert result["entries"][0]["dispatch"] == {
        "reported": False,
        "status": "not_reported",
        "ready": None,
        "ready_at_unix": None,
        "host_rpc_uri": None,
        "host_rpc_scheme": None,
        "failure_stage": None,
        "failure_reason": None,
    }


def test_query_runtime_state_surfaces_unavailable_sidecar_dispatch(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "11111111-1111-1111-1111-111111111111",
                    "host": "127.0.0.1",
                    "port": 0,
                    "pid": 1234,
                    "status": "booting",
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": "2345",
                        "host_rpc_uri": "commandport://127.0.0.1:6000",
                        "host_rpc_scheme": "commandport",
                        "dispatch_status": "unavailable",
                        "failure_stage": "host-rpc-connect",
                        "failure_reason": "host-rpc connect failed",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.query_runtime_state(registry, dcc_type="maya", role="per-dcc-sidecar")

    entry = result["entries"][0]
    assert entry["dispatch_status"] == "unavailable"
    assert entry["dispatch_ready"] is False
    assert entry["mcp_url"] is None
    assert entry["failure_stage"] == "host-rpc-connect"
    assert entry["failure_reason"] == "host-rpc connect failed"
    assert entry["dispatch"] == {
        "reported": True,
        "status": "unavailable",
        "ready": False,
        "ready_at_unix": None,
        "host_rpc_uri": "commandport://127.0.0.1:6000",
        "host_rpc_scheme": "commandport",
        "failure_stage": "host-rpc-connect",
        "failure_reason": "host-rpc connect failed",
    }


def test_sidecar_readiness_status_reports_ready_entry(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "host_rpc_uri": "commandport://127.0.0.1:6000",
                        "dispatch_status": "ready",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.sidecar_readiness_status(
        registry,
        dcc_type="maya",
        instance_id="aaaaaaaa",
        host_rpc="commandport://127.0.0.1:6000",
    )

    assert result["success"] is True
    assert result["status"] == "ready"
    assert result["ready"] is True
    assert result["entry"]["mcp_url"] == "http://127.0.0.1:18812/mcp"


def test_sidecar_readiness_status_reports_ambiguous_host_rpc_selector(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    host_rpc = "commandport://127.0.0.1:6000"
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "host_rpc_uri": host_rpc,
                        "dispatch_status": "ready",
                    },
                },
                {
                    "dcc_type": "maya",
                    "instance_id": "bbbbbbbb-1111-2222-3333-cccccccccccc",
                    "host": "127.0.0.1",
                    "port": 18813,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18813/mcp",
                        "host_rpc_uri": host_rpc,
                        "dispatch_status": "ready",
                    },
                },
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.sidecar_readiness_status(registry, dcc_type="maya", host_rpc=host_rpc)
    aggregate = lifecycle.sidecar_readiness_status(registry, dcc_type="maya")

    assert result["success"] is False
    assert result["status"] == "ambiguous"
    assert result["ready"] is False
    assert len(result["entries"]) == 2
    assert "host_rpc" in result["message"]
    assert "full unique instance_id" in result["recommended_next_action"]
    assert aggregate["status"] == "ready"


def test_sidecar_readiness_status_reports_ambiguous_instance_prefix(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    first_instance = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb"
    second_instance = "aaaaaaaa-9999-2222-3333-cccccccccccc"
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "houdini",
                    "instance_id": first_instance,
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "host_rpc_uri": "qtserver://127.0.0.1:7001",
                        "dispatch_status": "ready",
                    },
                },
                {
                    "dcc_type": "houdini",
                    "instance_id": second_instance,
                    "host": "127.0.0.1",
                    "port": 18813,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18813/mcp",
                        "host_rpc_uri": "qtserver://127.0.0.1:7002",
                        "dispatch_status": "ready",
                    },
                },
            ]
        ),
        encoding="utf-8",
    )

    ambiguous = lifecycle.sidecar_readiness_status(registry, dcc_type="houdini", instance_id="aaaaaaaa")
    exact = lifecycle.sidecar_readiness_status(registry, dcc_type="houdini", instance_id=first_instance)

    assert ambiguous["success"] is False
    assert ambiguous["status"] == "ambiguous"
    assert "instance_id" in ambiguous["message"]
    assert exact["success"] is True
    assert exact["entry"]["instance_id"] == first_instance


def test_probe_sidecar_tool_posts_jsonrpc_tools_call() -> None:
    server, url, requests = _start_probe_server(
        {"jsonrpc": "2.0", "result": {"success": True}},
        require_sse_accept=True,
    )
    try:
        result = lifecycle.probe_sidecar_tool(
            url,
            "maya_diagnostics__ping",
            {"level": "quick"},
            timeout_secs=2.0,
        )
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"
    assert result["result"] == {"success": True}
    assert requests[0]["method"] == "tools/call"
    assert requests[0]["params"] == {
        "name": "maya_diagnostics__ping",
        "arguments": {"level": "quick"},
    }


def test_probe_sidecar_tool_accepts_sse_response() -> None:
    sse_body = (
        ": keepalive\n\n"
        "event: message\n"
        'data: {"jsonrpc": "2.0", "id": "other-id", "result": {"success": false}}\n\n'
        "event: message\n"
        'data: {"jsonrpc": "2.0", "id": "__REQUEST_ID__", "result": {"success": true}}\n\n'
    )
    server, url, _requests = _start_probe_server(
        sse_body,
        content_type="text/event-stream; charset=utf-8",
        require_sse_accept=True,
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "blender_scene__info", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"
    assert result["result"] == {"success": True}


def test_probe_sidecar_tool_rejects_mismatched_id() -> None:
    server, url, _requests = _start_probe_server(
        {"jsonrpc": "2.0", "id": "unrelated-id", "result": {"success": True}},
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


def test_probe_sidecar_tool_rejects_missing_result() -> None:
    server, url, _requests = _start_probe_server(
        {"jsonrpc": "2.0"},
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


def test_probe_sidecar_tool_rejects_structured_content_failure() -> None:
    server, url, _requests = _start_probe_server(
        {
            "jsonrpc": "2.0",
            "result": {
                "isError": False,
                "structuredContent": {"success": False, "message": "host bridge down"},
            },
        }
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "premiere_timeline__inspect", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_failed"
    assert result["message"] == "host bridge down"


def test_probe_sidecar_tool_reports_jsonrpc_error() -> None:
    server, url, _requests = _start_probe_server(
        {
            "jsonrpc": "2.0",
            "error": {
                "code": -32000,
                "message": "sidecar-dispatcher-unavailable",
                "data": {"kind": "backend-error"},
            },
        }
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_failed"
    assert result["error"]["message"] == "sidecar-dispatcher-unavailable"


def test_probe_sidecar_tool_reports_mcp_error_result() -> None:
    server, url, _requests = _start_probe_server(
        {
            "jsonrpc": "2.0",
            "result": {
                "isError": True,
                "content": [{"type": "text", "text": "dispatcher unavailable"}],
            },
        }
    )
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_failed"
    assert result["result"]["isError"] is True


def _start_raw_socket_probe_server(handler) -> tuple[object, str, threading.Event]:
    import contextlib
    import socket

    stop_event = threading.Event()
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", 0))
    srv.listen(4)
    srv.settimeout(0.2)
    port = srv.getsockname()[1]

    def _serve() -> None:
        while not stop_event.is_set():
            try:
                conn, _addr = srv.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            try:
                data = b""
                while b"\r\n\r\n" not in data:
                    chunk = conn.recv(4096)
                    if not chunk:
                        break
                    data += chunk
                header_bytes, _, rest = data.partition(b"\r\n\r\n")
                content_length = 0
                for line in header_bytes.decode("latin1").split("\r\n")[1:]:
                    if line.lower().startswith("content-length:"):
                        content_length = int(line.split(":", 1)[1].strip())
                while len(rest) < content_length:
                    chunk = conn.recv(4096)
                    if not chunk:
                        break
                    rest += chunk
                req_id = ""
                if rest:
                    req_id = str(json.loads(rest.decode("utf-8")).get("id", ""))
                handler(conn, req_id, stop_event)
            finally:
                with contextlib.suppress(OSError):
                    conn.close()

    thread = threading.Thread(target=_serve, daemon=True)
    thread.start()

    class _Handle:
        def close(self) -> None:
            stop_event.set()
            with contextlib.suppress(OSError):
                srv.close()
            thread.join(timeout=1.0)

    return _Handle(), f"http://127.0.0.1:{port}/mcp", stop_event


def _send_chunk(conn, payload: bytes) -> None:
    conn.sendall(f"{len(payload):x}\r\n".encode("ascii") + payload + b"\r\n")


def test_probe_sidecar_tool_open_chunked_sse_returns_immediately() -> None:
    def handle(conn, req_id: str, stop_event: threading.Event) -> None:
        conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
        event = json.dumps({"jsonrpc": "2.0", "id": req_id, "result": {"content": []}}).encode("utf-8")
        _send_chunk(conn, b"data: " + event + b"\n\n")
        stop_event.wait(2.0)

    handle_obj, url, _stop = _start_raw_socket_probe_server(handle)
    try:
        start = time.monotonic()
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=1.5)
        elapsed = time.monotonic() - start
    finally:
        handle_obj.close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"
    assert elapsed < 1.0


def test_probe_sidecar_tool_keepalive_chunked_sse_times_out() -> None:
    def handle(conn, _req_id: str, stop_event: threading.Event) -> None:
        conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
        while not stop_event.is_set():
            try:
                _send_chunk(conn, b": keepalive\n")
            except OSError:
                break
            stop_event.wait(0.05)

    handle_obj, url, _stop = _start_raw_socket_probe_server(handle)
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=0.3)
    finally:
        handle_obj.close()

    assert result["success"] is False
    assert result["status"] == "probe_unreachable"


def test_probe_sidecar_tool_truncated_chunked_sse_returns_unreachable() -> None:
    def handle(conn, _req_id: str, _stop_event: threading.Event) -> None:
        conn.sendall(
            b'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n10\r\ndata: {"a":'
        )

    handle_obj, url, _stop = _start_raw_socket_probe_server(handle)
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        handle_obj.close()

    assert result["success"] is False
    assert result["status"] == "probe_unreachable"


@pytest.mark.parametrize(
    "raw_response",
    [
        b"HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\npartial",
        b"HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n10\r\npart",
    ],
)
def test_probe_sidecar_tool_http_error_truncated_body_returns_http_error(raw_response: bytes) -> None:
    def handle(conn, _req_id: str, _stop_event: threading.Event) -> None:
        conn.sendall(raw_response)

    handle_obj, url, _stop = _start_raw_socket_probe_server(handle)
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        handle_obj.close()

    assert result["success"] is False
    assert result["status"] == "probe_http_error"
    assert "response" not in result


@pytest.mark.parametrize("bad_result", [None, "ok", [1, 2], 42, True])
def test_probe_sidecar_tool_rejects_non_object_result(bad_result: object) -> None:
    server, url, _requests = _start_probe_server({"jsonrpc": "2.0", "result": bad_result})
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


def test_probe_sidecar_tool_sse_bom_handling() -> None:
    # Single leading UTF-8 BOM is stripped and event-body BOM is preserved.
    sse_single_bom = (
        "\ufeffdata: "
        '{"jsonrpc":"2.0","id":"__REQUEST_ID__","result":{"content":[{"type":"text","text":"\\ufeffhi"}]}}\n\n'
    )
    server, url, _requests = _start_probe_server(sse_single_bom, content_type="text/event-stream")
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"
    assert result["result"]["content"][0]["text"] == "\ufeffhi"

    # Double leading UTF-8 BOM must not both be stripped.
    sse_double_bom = '\ufeff\ufeffdata: {"jsonrpc":"2.0","id":"__REQUEST_ID__","result":{"content":[]}}\n\n'
    server2, url2, _requests2 = _start_probe_server(sse_double_bom, content_type="text/event-stream")
    try:
        result2 = lifecycle.probe_sidecar_tool(url2, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server2.shutdown()
        server2.server_close()

    assert result2["success"] is False
    assert result2["status"] == "probe_bad_response"


def test_probe_sidecar_tool_sse_cr_cr_lf_and_u2028() -> None:
    sse_body = (
        'data: {"jsonrpc":"2.0","id":"__REQUEST_ID__","result":{"content":[{"type":"text","text":"a\u2028b"}]}}\r\r\n'
    )
    server, url, _requests = _start_probe_server(sse_body, content_type="text/event-stream")
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"
    assert result["result"]["content"][0]["text"] == "a\u2028b"


@pytest.mark.parametrize("terminator", ["", "\n", "\r", "\r\n"])
def test_probe_sidecar_tool_discards_incomplete_sse_event_at_eof(terminator: str) -> None:
    sse_body = 'data: {"jsonrpc":"2.0","id":"__REQUEST_ID__","result":{"content":[]}}' + terminator
    server, url, _requests = _start_probe_server(sse_body, content_type="text/event-stream")
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


@pytest.mark.parametrize("terminator", ["\n\n", "\r\r", "\r\n\r\n"])
def test_probe_sidecar_tool_accepts_complete_sse_event_line_endings(terminator: str) -> None:
    sse_body = 'data: {"jsonrpc":"2.0","id":"__REQUEST_ID__","result":{"content":[]}}' + terminator
    server, url, _requests = _start_probe_server(sse_body, content_type="text/event-stream")
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is True
    assert result["status"] == "probe_ok"


def _make_chunked_sse_response(chunks: list[bytes]):
    class FakeResponse:
        def __init__(self, items: list[bytes]) -> None:
            self._items = list(items)

        def read1(self, _size: int) -> bytes:
            if not self._items:
                return b""
            return self._items.pop(0)

    return FakeResponse(chunks)


def test_read_sse_probe_response_handles_cross_chunk_cr_and_crlf() -> None:
    req_id = "req-1"
    bare_cr = _make_chunked_sse_response(
        [
            b'data: {"jsonrpc":"2.0",\r',
            b'data: "id":"req-1","result":{"ok":true}}\r\r',
        ]
    )
    parsed_cr = readiness_lifecycle._read_sse_probe_response(bare_cr, req_id, time.monotonic() + 2.0)
    assert parsed_cr == {"jsonrpc": "2.0", "id": req_id, "result": {"ok": True}}

    split_crlf = _make_chunked_sse_response(
        [
            b'data: {"jsonrpc":"2.0",\r',
            b'\ndata: "id":"req-1","result":{"ok":true}}\r\n\r\n',
        ]
    )
    parsed_crlf = readiness_lifecycle._read_sse_probe_response(split_crlf, req_id, time.monotonic() + 2.0)
    assert parsed_crlf == {"jsonrpc": "2.0", "id": req_id, "result": {"ok": True}}


def test_read_sse_probe_response_enforces_line_limit_after_cr() -> None:
    oversized = _make_chunked_sse_response(
        [
            b'data: {"jsonrpc":"2.0",\r',
            b"x" * (readiness_lifecycle._MAX_SSE_LINE_BYTES + 1),
        ]
    )
    with pytest.raises(ValueError, match="exceeded maximum allowed length"):
        readiness_lifecycle._read_sse_probe_response(oversized, "req-1", time.monotonic() + 2.0)


def test_read_sse_probe_response_enforces_line_limit_with_delimiter_in_same_read() -> None:
    payload = b"data: " + b"x" * (readiness_lifecycle._MAX_SSE_LINE_BYTES + 10) + b"\n\n"

    class _SingleReadResponse:
        def __init__(self, data: bytes) -> None:
            self._data = data
            self._sent = False

        def read1(self, _amt: int = -1) -> bytes:
            if self._sent:
                return b""
            self._sent = True
            return self._data

    with pytest.raises(ValueError, match="exceeded maximum allowed length"):
        readiness_lifecycle._read_sse_probe_response(_SingleReadResponse(payload), "req-1", time.monotonic() + 2.0)


def test_probe_sidecar_tool_trickled_chunk_framing_times_out() -> None:
    def handle(conn, req_id: str, stop_event: threading.Event) -> None:
        conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
        event = json.dumps({"jsonrpc": "2.0", "id": req_id, "result": {"content": []}}).encode("utf-8")
        payload = b"data: " + event + b"\n\n"
        try:
            conn.sendall(f"{len(payload):x};ext=".encode("ascii"))
            for _ in range(12):
                if stop_event.wait(0.03):
                    return
                conn.sendall(b"a")
            conn.sendall(b"\r\n" + payload + b"\r\n0\r\n\r\n")
        except OSError:
            return

    handle_obj, url, _stop = _start_raw_socket_probe_server(handle)
    try:
        start = time.monotonic()
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=0.15)
        elapsed = time.monotonic() - start
    finally:
        handle_obj.close()

    assert result["success"] is False
    assert result["status"] == "probe_unreachable"
    assert elapsed < 0.35


def test_probe_sidecar_tool_rejects_result_and_error_together() -> None:
    body = json.dumps({"jsonrpc": "2.0", "id": "__REQUEST_ID__", "result": {"success": True}, "error": {}})
    server, url, _requests = _start_probe_server(body)
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


def test_probe_sidecar_tool_rejects_non_dict_result() -> None:
    body = json.dumps({"jsonrpc": "2.0", "id": "__REQUEST_ID__", "result": "ok"})
    server, url, _requests = _start_probe_server(body)
    try:
        result = lifecycle.probe_sidecar_tool(url, "maya_diagnostics__ping", timeout_secs=2.0)
    finally:
        server.shutdown()
        server.server_close()

    assert result["success"] is False
    assert result["status"] == "probe_bad_response"


def test_probe_sidecar_tool_handles_truncated_http_error_body(monkeypatch: pytest.MonkeyPatch) -> None:
    import http.client
    import urllib.error
    import urllib.request

    class BrokenError(urllib.error.HTTPError):
        def read(self, _amt=None) -> bytes:
            raise http.client.IncompleteRead(b"partial")

    def raise_broken(*_args, **_kwargs):
        raise BrokenError("http://127.0.0.1:9999/mcp", 502, "Bad Gateway", None, None)

    monkeypatch.setattr(urllib.request, "urlopen", raise_broken)
    result = lifecycle.probe_sidecar_tool("http://127.0.0.1:9999/mcp", "maya_diagnostics__ping", timeout_secs=1.0)
    assert result["success"] is False
    assert result["status"] == "probe_http_error"
    assert result["http_status"] == 502
    assert "response" not in result


def test_sidecar_readiness_status_accepts_probe_success(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = _write_ready_sidecar_registry(tmp_path)
    monkeypatch.setattr(
        readiness_lifecycle,
        "probe_sidecar_tool",
        lambda *args, **kwargs: {"success": True, "status": "probe_ok", "tool_name": args[1]},
    )

    result = lifecycle.sidecar_readiness_status(
        registry,
        dcc_type="maya",
        probe_tool="maya_diagnostics__ping",
        probe_arguments={"level": "quick"},
    )

    assert result["success"] is True
    assert result["status"] == "ready"
    assert result["probe"]["status"] == "probe_ok"


def test_sidecar_readiness_status_reports_probe_failure(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = _write_ready_sidecar_registry(tmp_path)
    monkeypatch.setattr(
        readiness_lifecycle,
        "probe_sidecar_tool",
        lambda *args, **kwargs: {
            "success": False,
            "status": "probe_failed",
            "message": "sidecar-dispatcher-unavailable",
        },
    )

    result = lifecycle.sidecar_readiness_status(registry, dcc_type="maya", probe_tool="maya_diagnostics__ping")

    assert result["success"] is False
    assert result["ready"] is False
    assert result["status"] == "probe_failed"
    assert result["probe"]["message"] == "sidecar-dispatcher-unavailable"
    assert "dispatcher" in result["recommended_next_action"]


def test_sidecar_readiness_status_reports_unavailable_failure(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                    "host": "127.0.0.1",
                    "port": 0,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "host_rpc_uri": "commandport://127.0.0.1:6000",
                        "dispatch_status": "unavailable",
                        "failure_stage": "host-rpc-connect",
                        "failure_reason": "connection refused",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )

    result = lifecycle.sidecar_readiness_status(registry, dcc_type="maya")

    assert result["success"] is False
    assert result["status"] == "unavailable"
    assert result["failure_stage"] == "host-rpc-connect"
    assert result["failure_reason"] == "connection refused"
    assert "host RPC bridge" in result["recommended_next_action"]


def test_sidecar_readiness_status_reports_missing_selector(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text("[]", encoding="utf-8")

    result = lifecycle.sidecar_readiness_status(registry, dcc_type="houdini")

    assert result["success"] is False
    assert result["status"] == "missing"
    assert result["selector"]["dcc_type"] == "houdini"
    assert result["entries"] == []


def test_wait_for_sidecar_ready_polls_until_ready(monkeypatch: pytest.MonkeyPatch) -> None:
    responses = iter(
        [
            {"success": False, "status": "missing", "ready": False},
            {"success": False, "status": "booting", "ready": False},
            {"success": True, "status": "ready", "ready": True},
        ]
    )
    monkeypatch.setattr(readiness_lifecycle, "sidecar_readiness_status", lambda *args, **kwargs: next(responses))
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(timeout_secs=5.0, poll_interval_secs=0.05)

    assert result["success"] is True
    assert result["status"] == "ready"
    assert result["elapsed_secs"] >= 0


def test_wait_for_sidecar_ready_polls_retryable_unavailable_until_ready(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    responses = iter(
        [
            {
                "success": False,
                "status": "unavailable",
                "ready": False,
                "failure_stage": "host-rpc-connect",
                "entry": {"host_rpc_scheme": "commandport"},
            },
            {"success": True, "status": "ready", "ready": True},
        ]
    )
    monkeypatch.setattr(readiness_lifecycle, "sidecar_readiness_status", lambda *args, **kwargs: next(responses))
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(timeout_secs=5.0, poll_interval_secs=0.05)

    assert result["success"] is True
    assert result["status"] == "ready"


def test_wait_for_sidecar_ready_returns_non_retryable_unavailable(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    calls = []

    def fake_status(*args: object, **kwargs: object) -> dict:
        calls.append((args, kwargs))
        return {
            "success": False,
            "status": "unavailable",
            "ready": False,
            "failure_stage": "host-rpc-scheme",
            "entry": {"host_rpc_scheme": "stub"},
        }

    monkeypatch.setattr(readiness_lifecycle, "sidecar_readiness_status", fake_status)
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(timeout_secs=5.0, poll_interval_secs=0.05)

    assert result["status"] == "unavailable"
    assert len(calls) == 1


def test_wait_for_sidecar_ready_returns_ambiguous_without_polling(monkeypatch: pytest.MonkeyPatch) -> None:
    calls = []

    def fake_status(*args: object, **kwargs: object) -> dict:
        calls.append((args, kwargs))
        return {"success": False, "status": "ambiguous", "ready": False}

    monkeypatch.setattr(readiness_lifecycle, "sidecar_readiness_status", fake_status)
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(timeout_secs=5.0, poll_interval_secs=0.05)

    assert result["status"] == "ambiguous"
    assert len(calls) == 1


def test_wait_for_sidecar_ready_polls_probe_failure_until_success(monkeypatch: pytest.MonkeyPatch) -> None:
    responses = iter(
        [
            {"success": False, "status": "probe_failed", "ready": False},
            {"success": True, "status": "ready", "ready": True},
        ]
    )
    monkeypatch.setattr(readiness_lifecycle, "sidecar_readiness_status", lambda *args, **kwargs: next(responses))
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(
        timeout_secs=5.0,
        poll_interval_secs=0.05,
        probe_tool="maya_diagnostics__ping",
    )

    assert result["success"] is True
    assert result["status"] == "ready"


def test_wait_for_sidecar_ready_returns_timeout(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        readiness_lifecycle,
        "sidecar_readiness_status",
        lambda *args, **kwargs: {"success": False, "status": "booting", "ready": False},
    )
    monkeypatch.setattr(readiness_lifecycle.time, "sleep", lambda _secs: None)

    result = lifecycle.wait_for_sidecar_ready(timeout_secs=0.0, poll_interval_secs=0.05)

    assert result["success"] is False
    assert result["status"] == "timeout"
    assert result["last_status"] == "booting"


def test_stop_runtime_entries_does_not_kill_host_by_default(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "zbrush",
                    "instance_id": "33333333-3333-3333-3333-333333333333",
                    "host": "127.0.0.1",
                    "port": 18814,
                    "pid": 999999,
                    "metadata": {"dcc_mcp_role": "per-dcc-sidecar"},
                }
            ]
        ),
        encoding="utf-8",
    )
    killed = []
    monkeypatch.setattr(runtime_lifecycle, "_entry_runtime_alive", lambda _sentinel, _pid: True)
    monkeypatch.setattr(lifecycle.os, "kill", lambda pid, sig: killed.append((pid, sig)))

    result = lifecycle.stop_runtime_entries(registry, dcc_type="zbrush")

    assert killed == []
    assert result["success"] is False
    assert result["results"][0]["status"] == "unsupported"


def test_stop_runtime_entries_respects_dead_sentinel_before_pid(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    registry = tmp_path / "registry"
    locks = registry / "locks"
    locks.mkdir(parents=True)
    sentinel = locks / "maya-33333333-3333-3333-3333-333333333333.lock"
    sentinel.write_bytes(b"")
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "33333333-3333-3333-3333-333333333333",
                    "host": "127.0.0.1",
                    "port": 18814,
                    "pid": 999999,
                    "sentinel_path": str(sentinel),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": "888888",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )
    killed = []
    monkeypatch.setattr(lifecycle.os, "kill", lambda pid, sig: killed.append((pid, sig)))

    state = lifecycle.query_runtime_state(registry, dcc_type="maya", role="per-dcc-sidecar")
    result = lifecycle.stop_runtime_entries(registry, dcc_type="maya")

    assert state["entries"][0]["runtime_alive"] is False
    assert state["entries"][0]["sentinel_path"] == str(sentinel.resolve())
    assert killed == []
    assert result["success"] is True
    assert result["results"][0]["status"] == "already_stopped"


def test_resolve_deployment_layout_uses_rez_env_roots(tmp_path: Path) -> None:
    core_root = tmp_path / "dcc_mcp_core"
    server_root = tmp_path / "dcc_mcp_server"
    maya_root = tmp_path / "dcc_mcp_maya"
    (core_root / "python").mkdir(parents=True)
    (server_root / "bin").mkdir(parents=True)
    (maya_root / "python").mkdir(parents=True)
    env = {
        "REZ_USED_RESOLVE": "dcc_mcp_core dcc_mcp_server dcc_mcp_maya",
        "REZ_DCC_MCP_CORE_ROOT": str(core_root),
        "REZ_DCC_MCP_SERVER_ROOT": str(server_root),
        "REZ_DCC_MCP_MAYA_ROOT": str(maya_root),
    }

    result = lifecycle.resolve_deployment_layout(adapter_package="dcc_mcp_maya", env=env)

    assert result["mode"] == "rez"
    assert result["missing_packages"] == []
    assert result["environment"]["prepend"]["PYTHONPATH"] == [
        str((core_root / "python").resolve()),
        str((maya_root / "python").resolve()),
    ]
    assert result["environment"]["prepend"]["PATH"] == [str((server_root / "bin").resolve())]
    # A managed resolve must stay closed: user-level site-packages would
    # otherwise shadow packages that are absent from the resolve.
    assert result["environment"]["set"]["PYTHONNOUSERSITE"] == "1"


def test_resolve_deployment_layout_can_opt_out_of_user_site_isolation(tmp_path: Path) -> None:
    core_root = tmp_path / "dcc_mcp_core"
    (core_root / "python").mkdir(parents=True)
    env = {
        "REZ_USED_RESOLVE": "dcc_mcp_core",
        "REZ_DCC_MCP_CORE_ROOT": str(core_root),
        "DCC_MCP_ALLOW_USER_SITE": "1",
    }

    result = lifecycle.resolve_deployment_layout(adapter_package="dcc_mcp_maya", env=env)

    assert "PYTHONNOUSERSITE" not in result["environment"]["set"]


_USER_SITE_STATE_CODE = (
    "import site, sys\nprint(1 if site.ENABLE_USER_SITE else 0)\nprint(site.getusersitepackages())\n"
)

_USER_SITE_ON_PATH_CODE = "import site, sys\nprint(1 if site.getusersitepackages() in sys.path else 0)\n"


def _pinned_user_site_env(tmp_path: Path) -> dict:
    """Return an env whose user site directory lives under *tmp_path*.

    ``site`` only puts the user site directory on ``sys.path`` when it exists,
    so the helper materialises a throwaway one under *tmp_path* instead of
    writing into the real user site directory.
    """
    env = {**os.environ, "PYTHONUSERBASE": str(tmp_path / "userbase")}
    probe = subprocess.run(
        [sys.executable, "-c", _USER_SITE_STATE_CODE],
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    enabled, user_site = probe.stdout.splitlines()
    if enabled.strip() != "1":
        pytest.skip("this interpreter disables the user site directory")
    Path(user_site.strip()).mkdir(parents=True, exist_ok=True)
    return env


def _apply_layout_environment(base: dict, layout: dict) -> dict:
    """Apply a deployment layout's ``environment`` block to a child env."""
    env = dict(base)
    for name, entries in layout["environment"]["prepend"].items():
        merged = [*entries, env.get(name, "")]
        env[name] = os.pathsep.join(entry for entry in merged if entry)
    env.update(layout["environment"]["set"])
    return env


def _user_site_on_child_sys_path(env: dict) -> bool:
    probe = subprocess.run(
        [sys.executable, "-c", _USER_SITE_ON_PATH_CODE],
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    return probe.stdout.strip() == "1"


def test_resolve_deployment_layout_closes_the_user_site_in_a_real_host(tmp_path: Path) -> None:
    """The layout must close the resolve, not just declare ``PYTHONNOUSERSITE``.

    The dict-level assertion proves the flag is present. This launches a real
    interpreter with the whole ``environment`` block applied and checks the
    observable effect: the user site directory is off ``sys.path``, so a host
    cannot import a workstation-local copy of a package missing from the
    resolve.
    """
    base_env = _pinned_user_site_env(tmp_path)
    if not _user_site_on_child_sys_path(base_env):
        pytest.skip("the user site directory is not on sys.path here")

    layout = lifecycle.resolve_deployment_layout(adapter_package="dcc_mcp_maya", env=base_env)

    assert _user_site_on_child_sys_path(_apply_layout_environment(base_env, layout)) is False


def test_resolve_deployment_layout_opt_out_reopens_the_user_site_in_a_real_host(tmp_path: Path) -> None:
    """``DCC_MCP_ALLOW_USER_SITE`` must keep the user site reachable in a host."""
    base_env = {
        **_pinned_user_site_env(tmp_path),
        lifecycle.ENV_ALLOW_USER_SITE: "1",
    }
    if not _user_site_on_child_sys_path(base_env):
        pytest.skip("the user site directory is not on sys.path here")

    layout = lifecycle.resolve_deployment_layout(adapter_package="dcc_mcp_maya", env=base_env)

    assert _user_site_on_child_sys_path(_apply_layout_environment(base_env, layout)) is True


def test_resolve_deployment_layout_uses_cache_root_before_packages_exist(tmp_path: Path) -> None:
    cache_root = tmp_path / "ext"
    (cache_root / "dcc_mcp_core" / "python").mkdir(parents=True)
    (cache_root / "dcc_mcp_server").mkdir(parents=True)

    result = lifecycle.resolve_deployment_layout(
        cache_root,
        adapter_package="dcc_mcp_3dsmax",
    )

    assert result["mode"] == "filesystem"
    assert result["missing_packages"] == ["dcc_mcp_3dsmax"]
    assert result["packages"][0]["source"] == "cache-root"
    assert result["packages"][0]["root"] == str((cache_root / "dcc_mcp_core").resolve())


def test_build_sidecar_command_uses_sidecar_cli_contract(tmp_path: Path) -> None:
    registry = tmp_path / "registry"

    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=12345,
        registry_dir=registry,
        display_name="Maya-Anim",
        adapter_version="1.2.3",
        discovery_mcp_url="http://127.0.0.1:8765/mcp",
        gateway_port=19765,
        gateway_host="127.0.0.1",
        server_bin="dcc-mcp-server-test",
    )

    assert result["success"] is True
    assert result["role"] == "per-dcc-sidecar"
    assert result["registry_dir"] == str(registry.resolve())
    assert result["discovery_mcp_url"] == "http://127.0.0.1:8765/mcp"
    assert result["environment"]["set"] == {
        "DCC_MCP_REGISTRY_DIR": str(registry.resolve()),
        "DCC_MCP_GATEWAY_PORT": "19765",
        "DCC_MCP_GATEWAY_HOST": "127.0.0.1",
    }
    assert result["command"] == [
        "dcc-mcp-server-test",
        "sidecar",
        "--dcc",
        "maya",
        "--host-rpc",
        "commandport://127.0.0.1:6000",
        "--watch-pid",
        "12345",
        "--registry-dir",
        str(registry.resolve()),
        "--gateway-port",
        "19765",
        "--display-name",
        "Maya-Anim",
        "--adapter-version",
        "1.2.3",
        "--discovery-mcp-url",
        "http://127.0.0.1:8765/mcp",
        "--gateway-host",
        "127.0.0.1",
    ]
    assert result["readiness_selector"] == {
        "dcc_type": "maya",
        "instance_id": None,
        "host_rpc": "commandport://127.0.0.1:6000",
    }
    assert result["readiness_argv"] == [
        "sidecar-ready",
        "--dcc",
        "maya",
        "--host-rpc",
        "commandport://127.0.0.1:6000",
        "--registry-dir",
        str(registry.resolve()),
    ]
    assert result["readiness_command"] == [
        sys.executable,
        "-m",
        "dcc_mcp_core.install_lifecycle",
        *result["readiness_argv"],
    ]
    assert result["dispatch_contract"] == {
        "host_rpc": "commandport://127.0.0.1:6000",
        "scheme": "commandport",
        "supported_schemes": ["commandport", "qtserver", "ws", "wss"],
        "test_only_schemes": ["stub"],
        "status": "dispatch_capable",
        "dispatch_ready_capable": True,
        "test_only": False,
        "uri_valid": True,
        "validation_error": None,
        "reason": None,
        "message": "The sidecar can become dispatch-ready once the DCC host RPC bridge accepts a connection.",
    }
    assert result["readiness_contract"] == {
        "ready_on_launch": False,
        "requires_readiness_check": True,
        "requires_dispatch_capable_host_rpc": True,
        "dispatch_ready_capable": True,
        "direct_use_status": "requires_ready_verdict",
        "ready_verdict": "sidecar_readiness_status(...).ready == true",
        "message": (
            "Launching the sidecar only proves that a helper process was requested; "
            "tool calls are directly usable only after sidecar readiness reports ready."
        ),
    }


def test_build_sidecar_command_accepts_valid_instance_id(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        instance_id="AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
    )

    assert result["success"] is True
    assert result["readiness_selector"]["instance_id"] == "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
    assert result["command"][result["command"].index("--instance-id") + 1] == ("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")
    assert result["readiness_argv"][result["readiness_argv"].index("--instance-id") + 1] == (
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
    )


def test_build_sidecar_command_omits_missing_instance_id(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
    )

    assert result["success"] is True
    assert result["readiness_selector"]["instance_id"] is None
    assert "--instance-id" not in result["command"]
    assert "--instance-id" not in result["readiness_argv"]


def test_build_sidecar_command_rejects_invalid_instance_id(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        instance_id="unknown",
    )

    assert result["success"] is False
    assert result["reason"] == "invalid_instance_id"
    assert result["message"] == "instance_id must be a UUID accepted by dcc-mcp-server sidecar."
    assert "command" not in result


def test_build_sidecar_command_defaults_watch_pid_to_current_process(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(sidecar_lifecycle.os, "getpid", lambda: 54321)

    result = lifecycle.build_sidecar_command(
        dcc_type="blender",
        host_rpc="ws://127.0.0.1:9100",
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        env={"PATH": ""},
    )

    assert result["success"] is True
    assert result["watch_pid"] == 54321
    watch_pid_index = result["command"].index("--watch-pid")
    assert result["command"][watch_pid_index + 1] == "54321"


def test_build_sidecar_command_reports_server_binary_diagnostics(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    calls = []

    def fake_which(command, path=None):
        calls.append({"command": command, "path": path})
        return r"C:\tools\dcc-mcp-server-test.exe"

    def fake_run(args, **kwargs):
        calls.append({"args": args, "kwargs": kwargs})
        return subprocess.CompletedProcess(
            args,
            0,
            stdout="dcc-mcp-server 0.18.20\n",
            stderr="",
        )

    monkeypatch.setattr(sidecar_lifecycle.shutil, "which", fake_which)
    monkeypatch.setattr(sidecar_lifecycle.subprocess, "run", fake_run)

    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        env={"PATH": r"C:\tools"},
    )

    assert result["success"] is True
    assert result["server_binary"] == {
        "command": "dcc-mcp-server-test",
        "source": "explicit",
        "configured": "dcc-mcp-server-test",
        "path": r"C:\tools\dcc-mcp-server-test.exe",
        "version": "dcc-mcp-server 0.18.20",
        "version_error": None,
    }
    assert calls[0] == {"command": "dcc-mcp-server-test", "path": r"C:\tools"}
    assert calls[1]["args"] == ["dcc-mcp-server-test", "--version"]
    assert calls[1]["kwargs"]["timeout"] == sidecar_lifecycle.SERVER_BINARY_VERSION_TIMEOUT_SECS

    calls.clear()
    monkeypatch.setenv("PATH", r"C:\from-os")
    env_result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="",
        env={"DCC_MCP_SERVER_BIN": "dcc-mcp-server-env"},
    )

    assert env_result["success"] is True
    assert env_result["command"][0] == "dcc-mcp-server-env"
    assert env_result["server_binary"]["source"] == "env"
    assert env_result["server_binary"]["configured"] == "dcc-mcp-server-env"
    assert calls[0] == {"command": "dcc-mcp-server-env", "path": r"C:\from-os"}


def test_build_sidecar_command_readiness_command_honors_python_env(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="houdini",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        env={"DCC_MCP_PYTHON_EXECUTABLE": r"C:\Houdini\bin\hython.exe"},
    )

    assert result["success"] is True
    assert result["readiness_command"][:3] == [
        r"C:\Houdini\bin\hython.exe",
        "-m",
        "dcc_mcp_core.install_lifecycle",
    ]


def test_build_sidecar_command_forwards_extra_sidecar_args(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="stub://localhost:0",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        extra_args=["--allow-stub-dispatch-ready", "--ppid-poll-ms", 25],
    )

    assert result["success"] is True
    assert result["command"][-3:] == ["--allow-stub-dispatch-ready", "--ppid-poll-ms", "25"]
    assert result["dispatch_contract"]["status"] == "test_only"
    assert result["dispatch_contract"]["dispatch_ready_capable"] is False
    assert result["readiness_contract"]["direct_use_status"] == "diagnostics_only"
    assert result["readiness_contract"]["ready_verdict"] is None
    assert "diagnostic row" in result["recommended_next_action"]


def test_build_sidecar_command_can_require_well_formed_dispatch_uri(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        require_dispatch_capable=True,
    )

    assert result["success"] is False
    assert result["reason"] == "dispatch_not_capable"
    assert result["dispatch_contract"]["status"] == "invalid"
    assert result["dispatch_contract"]["reason"] == "invalid_host_rpc_uri"
    assert result["dispatch_contract"]["uri_valid"] is False
    assert "non-zero port" in result["dispatch_contract"]["validation_error"]


def test_build_sidecar_command_can_require_dispatch_capable(tmp_path: Path) -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="maya",
        host_rpc="stub://localhost:0",
        watch_pid=12345,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        require_dispatch_capable=True,
    )

    assert result["success"] is False
    assert result["reason"] == "dispatch_not_capable"
    assert result["dispatch_contract"]["status"] == "test_only"
    assert result["dispatch_contract"]["dispatch_ready_capable"] is False


def test_sidecar_host_rpc_dispatch_contract_reports_unsupported_scheme() -> None:
    result = lifecycle.sidecar_host_rpc_dispatch_contract("foo://127.0.0.1:6000")

    assert result["status"] == "unsupported"
    assert result["scheme"] == "foo"
    assert result["dispatch_ready_capable"] is False
    assert result["uri_valid"] is False
    assert result["reason"] == "unsupported_host_rpc_scheme"


def test_sidecar_host_rpc_dispatch_contract_validates_websocket_uri() -> None:
    result = lifecycle.sidecar_host_rpc_dispatch_contract("ws://:9001")

    assert result["status"] == "invalid"
    assert result["reason"] == "invalid_host_rpc_uri"
    assert result["dispatch_ready_capable"] is False
    assert result["uri_valid"] is False
    assert "must include a host" in result["validation_error"]


def test_sidecar_host_rpc_dispatch_contract_accepts_case_insensitive_scheme() -> None:
    result = lifecycle.sidecar_host_rpc_dispatch_contract("QtServer://127.0.0.1:18765")

    assert result["status"] == "dispatch_capable"
    assert result["scheme"] == "qtserver"
    assert result["dispatch_ready_capable"] is True
    assert result["uri_valid"] is True


def test_build_sidecar_command_returns_structured_validation_error() -> None:
    result = lifecycle.build_sidecar_command(
        dcc_type="",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=12345,
    )

    assert result["success"] is False
    assert result["reason"] == "invalid_dcc_type"


def test_launch_sidecar_uses_detached_popen_contract(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    captured = {}

    class FakePopen:
        pid = 4242

        def __init__(self, command, **kwargs):
            captured["command"] = command
            captured["kwargs"] = kwargs

    monkeypatch.setattr(sidecar_lifecycle.subprocess, "Popen", FakePopen)
    monkeypatch.delenv("DCC_MCP_GATEWAY_PORT", raising=False)

    result = lifecycle.launch_sidecar(
        dcc_type="houdini",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=2468,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        detached=True,
        extra_args=["--ppid-poll-ms", 50],
        env={"PATH": ""},
    )

    assert result["success"] is True
    assert result["status"] == "started"
    assert result["pid"] == 4242
    assert result["ready"] is False
    assert result["readiness_checked"] is False
    assert result["readiness"]["status"] == "not_checked"
    assert result["readiness"]["ready"] is False
    assert result["readiness"]["selector"] == result["readiness_selector"]
    assert result["stdio"]["captured"] is True
    assert result["stdio"]["log_dir"] == str((tmp_path / "registry" / "logs").resolve())
    assert result["stdio"]["stdout_path"].endswith("sidecar-houdini-2468.stdout.log")
    assert result["stdio"]["stderr_path"].endswith("sidecar-houdini-2468.stderr.log")
    assert result["liveness"]["checked"] is False
    assert captured["command"] == result["command"]
    assert captured["command"][-2:] == ["--ppid-poll-ms", "50"]
    assert captured["kwargs"]["stdin"] == sidecar_lifecycle.subprocess.DEVNULL
    assert Path(captured["kwargs"]["stdout"].name) == Path(result["stdio"]["stdout_path"])
    assert Path(captured["kwargs"]["stderr"].name) == Path(result["stdio"]["stderr_path"])
    assert captured["kwargs"]["env"]["DCC_MCP_REGISTRY_DIR"] == str((tmp_path / "registry").resolve())
    assert captured["kwargs"]["env"]["DCC_MCP_GATEWAY_PORT"] == "9765"


def test_launch_sidecar_can_return_process_for_supervisors(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    class FakePopen:
        pid = 4243

        def __init__(self, command, **kwargs):
            self.command = command
            self.kwargs = kwargs

    monkeypatch.setattr(sidecar_lifecycle.subprocess, "Popen", FakePopen)

    result = lifecycle.launch_sidecar(
        dcc_type="maya",
        host_rpc="qtserver://127.0.0.1:7001",
        watch_pid=2468,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        detached=False,
        return_process=True,
        env={"PATH": ""},
    )

    assert result["success"] is True
    assert result["pid"] == 4243
    assert result["process"].pid == 4243
    assert result["process"].command == result["command"]
    assert "creationflags" not in result["process"].kwargs


def test_launch_sidecar_can_return_bounded_readiness_verdict(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    captured: dict[str, object] = {}

    class FakePopen:
        pid = 4343

        def __init__(self, command, **kwargs):
            captured["command"] = command
            captured["kwargs"] = kwargs

    def fake_check(**kwargs: object) -> dict:
        captured["readiness_kwargs"] = kwargs
        return {"success": True, "status": "ready", "ready": True}

    monkeypatch.setattr(sidecar_lifecycle.subprocess, "Popen", FakePopen)
    monkeypatch.setattr(sidecar_lifecycle, "_check_launch_readiness", fake_check)

    result = lifecycle.launch_sidecar(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=2468,
        registry_dir=tmp_path / "registry",
        instance_id="aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
        server_bin="dcc-mcp-server-test",
        wait_ready_timeout_secs=5.0,
        poll_interval_secs=0.1,
        probe_tool="maya_diagnostics__ping",
        probe_arguments={"level": "quick"},
        probe_timeout_secs=1.5,
        env={"PATH": ""},
    )

    assert result["success"] is True
    assert result["status"] == "started"
    assert result["ready"] is True
    assert result["readiness_checked"] is True
    assert result["readiness"] == {"success": True, "status": "ready", "ready": True}
    assert captured["readiness_kwargs"] == {
        "registry_dir": str((tmp_path / "registry").resolve()),
        "dcc_type": "maya",
        "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
        "host_rpc": "commandport://127.0.0.1:6000",
        "timeout_secs": 5.0,
        "poll_interval_secs": 0.1,
        "probe_tool": "maya_diagnostics__ping",
        "probe_arguments": {"level": "quick"},
        "probe_timeout_secs": 1.5,
    }


def test_launch_sidecar_reports_early_process_exit(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    class FakePopen:
        pid = 4545

        def __init__(self, command, **kwargs):
            self.command = command
            self.kwargs = kwargs
            kwargs["stdout"].write(b"sidecar boot started\n")
            kwargs["stdout"].flush()
            kwargs["stderr"].write(b"error: invalid value 'unknown' for '--instance-id <UUID>'\n")
            kwargs["stderr"].flush()

        def poll(self):
            return 9

    monkeypatch.setattr(sidecar_lifecycle.subprocess, "Popen", FakePopen)

    result = lifecycle.launch_sidecar(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=2468,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        liveness_check_secs=0.1,
        env={"PATH": ""},
    )

    assert result["success"] is False
    assert result["status"] == "exited"
    assert result["reason"] == "sidecar_exited_during_startup"
    assert result["liveness"]["checked"] is True
    assert result["liveness"]["alive"] is False
    assert result["liveness"]["exit_code"] == 9
    assert result["stdio"]["captured"] is True
    assert result["stdio"]["stdout_path"].endswith("sidecar-maya-2468.stdout.log")
    assert result["stdio"]["stderr_path"].endswith("sidecar-maya-2468.stderr.log")
    assert result["message"] == (
        "Sidecar process exited before the startup liveness check completed; "
        "stderr tail: error: invalid value 'unknown' for '--instance-id <UUID>'"
    )
    assert result["early_exit"]["exit_code"] == 9
    assert result["early_exit"]["stdout_tail"] == "sidecar boot started"
    assert result["early_exit"]["stderr_tail"] == "error: invalid value 'unknown' for '--instance-id <UUID>'"
    assert result["early_exit"]["stdout_path"] == result["stdio"]["stdout_path"]
    assert result["early_exit"]["stderr_path"] == result["stdio"]["stderr_path"]
    assert result["early_exit"]["argv_metadata"]["program"] == "dcc-mcp-server-test"
    assert result["early_exit"]["argv_metadata"]["subcommand"] == "sidecar"
    assert "--host-rpc" in result["early_exit"]["argv_metadata"]["flags"]
    assert result["readiness_checked"] is False


def test_launch_sidecar_early_exit_tail_ignores_previous_log_bytes(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    log_dir = tmp_path / "registry" / "logs"
    log_dir.mkdir(parents=True)
    stale_stderr = log_dir / "sidecar-maya-2468.stderr.log"
    stale_stderr.write_text(
        "error: invalid value 'unknown' for '--instance-id <UUID>'\n",
        encoding="utf-8",
    )

    class FakePopen:
        pid = 4646

        def __init__(self, command, **kwargs):
            self.command = command
            self.kwargs = kwargs
            kwargs["stdout"].write(b"new launch reached argv parsing\n")
            kwargs["stdout"].flush()

        def poll(self):
            return 2

    monkeypatch.setattr(sidecar_lifecycle.subprocess, "Popen", FakePopen)

    result = lifecycle.launch_sidecar(
        dcc_type="maya",
        host_rpc="commandport://127.0.0.1:6000",
        watch_pid=2468,
        registry_dir=tmp_path / "registry",
        server_bin="dcc-mcp-server-test",
        liveness_check_secs=0.1,
        env={"PATH": ""},
    )

    assert result["success"] is False
    assert result["reason"] == "sidecar_exited_during_startup"
    assert result["message"] == "Sidecar process exited before the startup liveness check completed."
    assert result["early_exit"]["stdout_tail"] == "new launch reached argv parsing"
    assert result["early_exit"]["stderr_tail"] is None
    assert result["early_exit"]["stderr_start_offset"] == stale_stderr.stat().st_size


def test_module_cli_sidecar_command_returns_json_without_loading_core(tmp_path: Path) -> None:
    script = """
import json
import runpy
import sys

sys.argv = [
    "dcc_mcp_core.install_lifecycle",
    "sidecar-command",
    "--dcc",
    "photoshop",
    "--host-rpc",
    "ws://127.0.0.1:9000",
    "--watch-pid",
    "34567",
    "--registry-dir",
    sys.argv[1],
    "--server-bin",
    "dcc-mcp-server-test",
]
try:
    runpy.run_module("dcc_mcp_core.install_lifecycle", run_name="__main__")
except SystemExit as exc:
    code = exc.code
else:
    code = 0
print(json.dumps({"core_loaded": "dcc_mcp_core._core" in sys.modules, "exit_code": code}))
"""
    env = os.environ.copy()
    env["PYTHONPATH"] = str(REPO_ROOT / "python")
    result = subprocess.run(
        [sys.executable, "-c", script, str(tmp_path / "registry")],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    payload, end = json.JSONDecoder().raw_decode(result.stdout)
    trailer = json.loads(result.stdout[end:].strip())

    assert payload["success"] is True
    assert payload["command"][:2] == ["dcc-mcp-server-test", "sidecar"]
    assert payload["dcc_type"] == "photoshop"
    assert trailer == {"core_loaded": False, "exit_code": 0}


def test_module_cli_sidecar_ready_returns_json_without_loading_core(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                    "host": "127.0.0.1",
                    "port": 18812,
                    "pid": os.getpid(),
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "sidecar_pid": str(os.getpid()),
                        "mcp_url": "http://127.0.0.1:18812/mcp",
                        "dispatch_status": "ready",
                    },
                }
            ]
        ),
        encoding="utf-8",
    )
    script = """
import json
import runpy
import sys

sys.argv = [
    "dcc_mcp_core.install_lifecycle",
    "sidecar-ready",
    "--dcc",
    "maya",
    "--registry-dir",
    sys.argv[1],
]
try:
    runpy.run_module("dcc_mcp_core.install_lifecycle", run_name="__main__")
except SystemExit as exc:
    code = exc.code
else:
    code = 0
print(json.dumps({"core_loaded": "dcc_mcp_core._core" in sys.modules, "exit_code": code}))
"""
    env = os.environ.copy()
    env["PYTHONPATH"] = str(REPO_ROOT / "python")
    result = subprocess.run(
        [sys.executable, "-c", script, str(registry)],
        cwd=str(REPO_ROOT),
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    payload, end = json.JSONDecoder().raw_decode(result.stdout)
    trailer = json.loads(result.stdout[end:].strip())

    assert payload["success"] is True
    assert payload["status"] == "ready"
    assert trailer == {"core_loaded": False, "exit_code": 0}


def test_cli_launch_sidecar_passes_readiness_and_extra_args(
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    seen: dict[str, object] = {}

    def fake_launch(**kwargs: object) -> dict:
        seen.update(kwargs)
        return {"success": True, "status": "started", "pid": 4242}

    monkeypatch.setattr(lifecycle_cli, "launch_sidecar", fake_launch)

    code = lifecycle_cli.main(
        [
            "launch-sidecar",
            "--dcc",
            "maya",
            "--host-rpc",
            "commandport://127.0.0.1:6000",
            "--watch-pid",
            "2468",
            "--server-bin",
            "dcc-mcp-server-test",
            "--extra-sidecar-arg=--ppid-poll-ms",
            "--extra-sidecar-arg",
            "25",
            "--wait-ready-timeout-secs",
            "5",
            "--poll-interval-secs",
            "0.1",
            "--probe-tool",
            "maya_diagnostics__ping",
            "--probe-args-json",
            '{"level":"quick"}',
            "--probe-timeout-secs",
            "1.5",
            "--stdio-log-dir",
            "C:/tmp/dcc-sidecar-logs",
            "--liveness-check-secs",
            "0.2",
        ]
    )

    assert code == 0
    assert json.loads(capsys.readouterr().out)["pid"] == 4242
    assert seen["extra_args"] == ["--ppid-poll-ms", "25"]
    assert seen["require_dispatch_capable"] is False
    assert seen["wait_ready_timeout_secs"] == 5.0
    assert seen["poll_interval_secs"] == 0.1
    assert seen["probe_tool"] == "maya_diagnostics__ping"
    assert seen["probe_arguments"] == {"level": "quick"}
    assert seen["probe_timeout_secs"] == 1.5
    assert seen["stdio_log_dir"] == "C:/tmp/dcc-sidecar-logs"
    assert seen["capture_stdio"] is True
    assert seen["liveness_check_secs"] == 0.2


def test_cli_launch_sidecar_defaults_to_liveness_check(
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    seen: dict[str, object] = {}

    def fake_launch(**kwargs: object) -> dict:
        seen.update(kwargs)
        return {"success": True, "status": "started", "pid": 4242}

    monkeypatch.setattr(lifecycle_cli, "launch_sidecar", fake_launch)

    code = lifecycle_cli.main(
        [
            "launch-sidecar",
            "--dcc",
            "maya",
            "--host-rpc",
            "commandport://127.0.0.1:6000",
            "--watch-pid",
            "2468",
            "--server-bin",
            "dcc-mcp-server-test",
        ]
    )

    assert code == 0
    assert json.loads(capsys.readouterr().out)["pid"] == 4242
    assert seen["liveness_check_secs"] == lifecycle_cli.DEFAULT_SIDECAR_LIVENESS_CHECK_SECS


def test_cli_launch_sidecar_requires_explicit_watch_pid(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(SystemExit) as exc_info:
        lifecycle_cli.main(
            [
                "launch-sidecar",
                "--dcc",
                "maya",
                "--host-rpc",
                "commandport://127.0.0.1:6000",
                "--server-bin",
                "dcc-mcp-server-test",
            ]
        )

    assert exc_info.value.code == 2
    assert "--watch-pid" in capsys.readouterr().err


def test_cli_sidecar_command_can_require_dispatch_capable(capsys: pytest.CaptureFixture[str]) -> None:
    code = lifecycle_cli.main(
        [
            "sidecar-command",
            "--dcc",
            "maya",
            "--host-rpc",
            "foo://127.0.0.1:6000",
            "--watch-pid",
            "2468",
            "--require-dispatch-capable",
        ]
    )

    assert code == 1
    payload = json.loads(capsys.readouterr().out)
    assert payload["reason"] == "dispatch_not_capable"
    assert payload["dispatch_contract"]["status"] == "unsupported"


def test_cli_sidecar_command_forwards_discovery_mcp_url(
    capsys: pytest.CaptureFixture[str],
) -> None:
    code = lifecycle_cli.main(
        [
            "sidecar-command",
            "--dcc",
            "maya",
            "--host-rpc",
            "qtserver://127.0.0.1:18765",
            "--watch-pid",
            "2468",
            "--server-bin",
            "dcc-mcp-server-test",
            "--discovery-mcp-url",
            "http://127.0.0.1:8765/mcp",
        ]
    )

    assert code == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["discovery_mcp_url"] == "http://127.0.0.1:8765/mcp"
    assert "--discovery-mcp-url" in payload["command"]
    assert "http://127.0.0.1:8765/mcp" in payload["command"]


def test_cli_sidecar_ready_passes_probe_arguments(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    registry = _write_ready_sidecar_registry(tmp_path)
    seen: dict[str, object] = {}

    def fake_status(*args: object, **kwargs: object) -> dict:
        seen.update(kwargs)
        return {"success": True, "status": "ready", "ready": True}

    monkeypatch.setattr(lifecycle_cli, "sidecar_readiness_status", fake_status)

    code = lifecycle_cli.main(
        [
            "sidecar-ready",
            "--dcc",
            "maya",
            "--registry-dir",
            str(registry),
            "--probe-tool",
            "maya_diagnostics__ping",
            "--probe-args-json",
            '{"level":"quick"}',
            "--probe-timeout-secs",
            "1.5",
        ]
    )

    assert code == 0
    assert json.loads(capsys.readouterr().out)["status"] == "ready"
    assert seen["probe_tool"] == "maya_diagnostics__ping"
    assert seen["probe_arguments"] == {"level": "quick"}
    assert seen["probe_timeout_secs"] == 1.5


def test_cli_sidecar_ready_rejects_non_object_probe_arguments(capsys: pytest.CaptureFixture[str]) -> None:
    code = lifecycle_cli.main(
        [
            "sidecar-ready",
            "--probe-tool",
            "maya_diagnostics__ping",
            "--probe-args-json",
            '["not", "an", "object"]',
        ]
    )

    assert code == 1
    payload = json.loads(capsys.readouterr().out)
    assert payload["reason"] == "invalid_probe_args"
    assert "JSON object" in payload["message"]


def test_plan_runtime_updates_marks_old_sidecar_restartable(tmp_path: Path) -> None:
    registry = tmp_path / "registry"
    registry.mkdir()
    (registry / "services.json").write_text(
        json.dumps(
            [
                {
                    "dcc_type": "maya",
                    "instance_id": "44444444-4444-4444-4444-444444444444",
                    "host": "127.0.0.1",
                    "port": 18815,
                    "pid": 4444,
                    "version": "2026",
                    "adapter_version": "1.0.0",
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "dcc_mcp_core_version": "0.17.20",
                        "dcc_mcp_server_version": "0.17.20",
                        "sidecar_pid": "5555",
                    },
                },
                {
                    "dcc_type": "3dsmax",
                    "instance_id": "55555555-5555-5555-5555-555555555555",
                    "host": "127.0.0.1",
                    "port": 18816,
                    "pid": 5555,
                    "version": "2025",
                    "adapter_version": "1.2.0",
                    "metadata": {
                        "dcc_mcp_role": "per-dcc-sidecar",
                        "dcc_mcp_core_version": "0.17.21",
                        "dcc_mcp_server_version": "0.17.21",
                        "sidecar_pid": "6666",
                    },
                },
            ]
        ),
        encoding="utf-8",
    )
    state = lifecycle.query_runtime_state(registry)

    plan = lifecycle.plan_runtime_updates(
        state,
        target_versions={"core": "0.17.21", "server": "0.17.21", "adapter": "1.2.0"},
    )

    maya = next(item for item in plan["plans"] if item["dcc_type"] == "maya")
    max_entry = next(item for item in plan["plans"] if item["dcc_type"] == "3dsmax")
    assert maya["action"] == "restart_sidecar"
    assert maya["restartable"] is True
    assert maya["stale_components"] == ["core", "server", "adapter"]
    assert max_entry["action"] == "keep"
    assert max_entry["stale_components"] == []


def test_plan_runtime_updates_does_not_treat_dcc_version_as_core_version() -> None:
    plan = lifecycle.plan_runtime_updates(
        [
            {
                "dcc_type": "maya",
                "instance_id": "77777777-7777-7777-7777-777777777777",
                "version": "2026",
                "versions": {"core": None},
                "sidecar_pid": 1234,
            }
        ],
        target_versions={"core": "0.17.21"},
    )

    row = plan["plans"][0]
    assert row["versions"]["core"]["current"] is None
    assert row["versions"]["core"]["status"] == "unknown"
    assert row["unknown_components"] == ["core"]
    assert row["action"] == "verify_runtime_metadata"
    assert plan["verification_required_count"] == 1


def test_compare_version_reports_malformed_numeric_core_as_unknown() -> None:
    assert lifecycle._compare_version("release", "0.17.21") == "unknown"
    assert lifecycle._compare_version("0.17.20", "1.two.3") == "unknown"


def test_plan_runtime_updates_marks_host_only_runtime_manual() -> None:
    plan = lifecycle.plan_runtime_updates(
        [
            {
                "dcc_type": "photoshop",
                "instance_id": "66666666-6666-6666-6666-666666666666",
                "versions": {"core": "0.17.20"},
                "parent_pid": 7777,
                "sidecar_pid": None,
            }
        ],
        target_versions={"core": "0.17.21"},
    )

    assert plan["plans"][0]["action"] == "manual_restart_required"
    assert plan["plans"][0]["restart_scope"] == "host-process"


def test_prepare_runtime_update_stops_only_stale_sidecars(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    state = {
        "registry_dir": "C:/registry",
        "entries": [
            {
                "dcc_type": "maya",
                "instance_id": "old-sidecar",
                "versions": {"core": "0.17.20"},
                "sidecar_pid": 1111,
            },
            {
                "dcc_type": "maya",
                "instance_id": "current-sidecar",
                "versions": {"core": "0.17.21"},
                "sidecar_pid": 2222,
            },
        ],
    }
    monkeypatch.setattr(lifecycle, "query_runtime_state", lambda *args, **kwargs: state)
    stopped = []

    def fake_stop(*args: object, **kwargs: object) -> dict:
        stopped.append((args, kwargs))
        return {"success": True, "status": "stopped", "results": []}

    monkeypatch.setattr(lifecycle, "stop_runtime_entries", fake_stop)

    result = lifecycle.prepare_runtime_update(
        dcc_type="maya",
        target_versions={"core": "0.17.21"},
    )

    assert result["success"] is True
    assert result["status"] == "ready"
    assert result["reason"] == "sidecars_stopped"
    assert len(stopped) == 1
    assert stopped[0][1]["instance_ids"] == ["old-sidecar"]


def test_prepare_runtime_update_blocks_host_owned_runtime_without_stopping(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    state = {
        "registry_dir": "C:/registry",
        "entries": [
            {
                "dcc_type": "photoshop",
                "instance_id": "host-owned",
                "versions": {"core": "0.17.20"},
                "sidecar_pid": None,
                "parent_pid": 3333,
            }
        ],
    }
    monkeypatch.setattr(lifecycle, "query_runtime_state", lambda *args, **kwargs: state)
    monkeypatch.setattr(
        lifecycle,
        "stop_runtime_entries",
        lambda *args, **kwargs: pytest.fail("host-owned runtime must not be stopped"),
    )

    result = lifecycle.prepare_runtime_update(
        dcc_type="photoshop",
        target_versions={"core": "0.17.21"},
    )

    assert result["success"] is False
    assert result["status"] == "blocked"
    assert result["reason"] == "manual_runtime_action_required"
    assert result["blocked"][0]["action"] == "manual_restart_required"


def test_prepare_runtime_update_requires_target_versions() -> None:
    result = lifecycle.prepare_runtime_update(target_versions={})

    assert result == {
        "success": False,
        "status": "failed",
        "reason": "missing_target_versions",
        "plan": None,
        "stop": None,
        "blocked": [],
    }
