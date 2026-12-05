"""Tests for the ``dcc-mcp-core`` package-level console entry point.

These cover the gap reported in PIP-4390: a resolved ``dcc_mcp_core`` package
must be able to say how its MCP server starts, and must ship something a Rez
``package.py`` can declare under ``tools``.
"""

from __future__ import annotations

import json
from typing import Any
from typing import Dict
from typing import List

import pytest

import dcc_mcp_core
from dcc_mcp_core import __main__ as core_cli


class _FakeHandle:
    """Stand-in for ``McpServerHandle`` / ``SidecarServerHandle``."""

    def __init__(self, url: str = "http://127.0.0.1:8765/mcp") -> None:
        self._url = url
        self.port = 8765
        self.is_gateway = False
        self.instance_id = "fake-instance"
        self.shutdown_calls = 0

    def mcp_url(self) -> str:
        return self._url

    def shutdown(self) -> None:
        self.shutdown_calls += 1


class _FakeServer:
    """Stand-in for the object returned by ``create_skill_server``."""

    def __init__(self, handle: _FakeHandle) -> None:
        self._handle = handle

    def start(self) -> _FakeHandle:
        return self._handle


class _Recorder:
    """Captures ``create_skill_server`` calls and the handle it returned."""

    def __init__(self) -> None:
        self.calls: List[Dict[str, Any]] = []
        self.handle = _FakeHandle()

    @property
    def call(self) -> Dict[str, Any]:
        return self.calls[-1]


@pytest.fixture
def recorder(monkeypatch: pytest.MonkeyPatch) -> _Recorder:
    """Replace the server factory so no real listener is started."""
    rec = _Recorder()

    def _fake_create_skill_server(app_name: str, config: Any = None, **kwargs: Any) -> _FakeServer:
        rec.calls.append({"app_name": app_name, "config": config, **kwargs})
        return _FakeServer(rec.handle)

    monkeypatch.setattr("dcc_mcp_core.server_base.create_skill_server", _fake_create_skill_server)
    monkeypatch.setattr(core_cli, "_SHUTDOWN_POLL_SECS", 0.01)
    return rec


def test_version_flag_reports_package_version(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(SystemExit) as excinfo:
        core_cli.main(["--version"])

    assert excinfo.value.code == 0
    assert dcc_mcp_core.__version__ in capsys.readouterr().out


def test_info_prints_executable_python_and_rez_contract(capsys: pytest.CaptureFixture[str]) -> None:
    assert core_cli.main(["info"]) == 0

    out = capsys.readouterr().out
    assert "dcc-mcp-core serve --dcc <name>" in out
    assert "from dcc_mcp_core import McpHttpConfig, create_skill_server" in out
    assert 'tools = ["dcc-mcp-core"]' in out


def test_serve_starts_and_stops_the_server(recorder: _Recorder) -> None:
    assert core_cli.main(["serve", "--dcc", "maya", "--max-run-secs", "0"]) == 0
    assert recorder.handle.shutdown_calls == 1


def test_serve_forwards_host_port_and_skill_paths(recorder: _Recorder) -> None:
    assert (
        core_cli.main(
            [
                "serve",
                "--dcc",
                "blender",
                "--host",
                "0.0.0.0",
                "--port",
                "9001",
                "--skill-path",
                "/tmp/one",
                "--skill-path",
                "/tmp/two",
                "--max-run-secs",
                "0",
            ]
        )
        == 0
    )

    assert recorder.call["app_name"] == "blender"
    assert recorder.call["config"].host == "0.0.0.0"
    assert recorder.call["config"].port == 9001
    assert recorder.call["extra_paths"] == ["/tmp/one", "/tmp/two"]
    assert recorder.handle.shutdown_calls == 1


def test_serve_can_leave_gateway_election(recorder: _Recorder) -> None:
    assert core_cli.main(["serve", "--dcc", "maya", "--no-gateway", "--max-run-secs", "0"]) == 0

    assert recorder.call["config"].gateway_port == 0


def test_serve_disables_remote_listener_by_default(recorder: _Recorder, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_HOST", raising=False)
    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_PORT", raising=False)

    assert core_cli.main(["serve", "--dcc", "maya", "--max-run-secs", "0"]) == 0

    cfg = recorder.call["config"]
    assert cfg.gateway_remote_host == "127.0.0.1"
    assert cfg.gateway_remote_port == 0


@pytest.mark.parametrize("dcc_name", ["blender", "photoshop"])
@pytest.mark.parametrize(
    ("env_host", "env_port", "expected_host", "expected_port"),
    [
        (None, "0", "127.0.0.1", 0),
        ("127.0.0.1", "0", "127.0.0.1", 0),
        ("127.0.0.1", "59765", "127.0.0.1", 59765),
        ("0.0.0.0", "59765", "0.0.0.0", 59765),
    ],
)
def test_serve_respects_remote_listener_env_vars(
    recorder: _Recorder,
    monkeypatch: pytest.MonkeyPatch,
    dcc_name: str,
    env_host: str | None,
    env_port: str,
    expected_host: str,
    expected_port: int,
) -> None:
    if env_host is None:
        monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_HOST", raising=False)
    else:
        monkeypatch.setenv("DCC_MCP_GATEWAY_REMOTE_HOST", env_host)
    monkeypatch.setenv("DCC_MCP_GATEWAY_REMOTE_PORT", env_port)

    assert core_cli.main(["serve", "--dcc", dcc_name, "--max-run-secs", "0"]) == 0

    cfg = recorder.call["config"]
    assert cfg.gateway_remote_host == expected_host
    assert cfg.gateway_remote_port == expected_port


@pytest.mark.parametrize(
    ("host_flag", "port_flag"),
    [("--remote-host", "--remote-port"), ("--gateway-remote-host", "--gateway-remote-port")],
)
def test_serve_cli_flags_override_remote_listener_env(
    recorder: _Recorder,
    monkeypatch: pytest.MonkeyPatch,
    host_flag: str,
    port_flag: str,
) -> None:
    monkeypatch.setenv("DCC_MCP_GATEWAY_REMOTE_HOST", "0.0.0.0")
    monkeypatch.setenv("DCC_MCP_GATEWAY_REMOTE_PORT", "59765")

    assert core_cli.main(["serve", "--dcc", "maya", host_flag, "127.0.0.1", port_flag, "0", "--max-run-secs", "0"]) == 0

    cfg = recorder.call["config"]
    assert cfg.gateway_remote_host == "127.0.0.1"
    assert cfg.gateway_remote_port == 0


@pytest.mark.parametrize(
    ("extra_args", "env_overrides"),
    [
        (["--remote-port", "70000"], {}),
        (["--remote-host", "   "], {}),
        ([], {"DCC_MCP_GATEWAY_REMOTE_PORT": "not-a-port"}),
        ([], {"DCC_MCP_GATEWAY_REMOTE_HOST": ""}),
    ],
)
def test_serve_rejects_invalid_remote_listener_config(
    recorder: _Recorder,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    extra_args: List[str],
    env_overrides: Dict[str, str],
) -> None:
    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_HOST", raising=False)
    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_PORT", raising=False)
    for key, val in env_overrides.items():
        monkeypatch.setenv(key, val)

    assert core_cli.main(["serve", "--dcc", "maya", *extra_args, "--max-run-secs", "0"]) == 1
    assert "dcc-mcp-core serve failed:" in capsys.readouterr().err


def test_serve_live_gateway_disables_remote_listener_by_default_and_allows_opt_in(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Any, capsys: pytest.CaptureFixture[str]
) -> None:
    from urllib.request import urlopen

    from conftest import allocate_gateway_port
    from dcc_mcp_core._runtime.core_availability import is_core_extension_available

    if not is_core_extension_available():
        pytest.skip("requires native _core extension")

    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_HOST", raising=False)
    monkeypatch.delenv("DCC_MCP_GATEWAY_REMOTE_PORT", raising=False)
    monkeypatch.setenv("DCC_MCP_REGISTRY_DIR", str(tmp_path / "reg"))
    monkeypatch.setattr(core_cli, "_SHUTDOWN_POLL_SECS", 0.05)

    gw_port = allocate_gateway_port()
    monkeypatch.setenv("DCC_MCP_GATEWAY_PORT", str(gw_port))

    # Spy on create_skill_server and _emit_ready to inspect both the resolved
    # config and the live gateway handle while it is running.
    import dcc_mcp_core.server_base as server_base

    real_create = server_base.create_skill_server
    seen_configs: List[Any] = []

    def _spy_create(app_name: str, config: Any = None, **kwargs: Any) -> Any:
        seen_configs.append(config)
        return real_create(app_name, config, **kwargs)

    monkeypatch.setattr(server_base, "create_skill_server", _spy_create)

    observed: List[Dict[str, Any]] = []
    real_emit = core_cli._emit_ready

    def _inspect_while_running(handle: Any, dcc_name: str, *, as_json: bool) -> None:
        real_emit(handle, dcc_name, as_json=as_json)
        gw_ok = False
        if handle.is_gateway:
            with urlopen(f"http://127.0.0.1:{gw_port}/health", timeout=2) as resp:
                gw_ok = resp.status == 200
        observed.append({"is_gateway": handle.is_gateway, "gw_ok": gw_ok})

    monkeypatch.setattr(core_cli, "_emit_ready", _inspect_while_running)
    assert core_cli.main(["serve", "--dcc", "maya", "--json", "--max-run-secs", "0.1"]) == 0
    payload = json.loads(capsys.readouterr().out.splitlines()[0])
    assert payload["gateway"] is True
    assert observed == [{"is_gateway": True, "gw_ok": True}]
    assert seen_configs[-1].gateway_remote_host == "127.0.0.1"
    assert seen_configs[-1].gateway_remote_port == 0

    # Now opt into an explicit loopback secondary listener and verify /health serves on it.
    gw_port_2 = allocate_gateway_port()
    remote_port = allocate_gateway_port()
    monkeypatch.setenv("DCC_MCP_GATEWAY_PORT", str(gw_port_2))
    remote_ok: List[bool] = []

    def _inspect_with_remote(handle: Any, dcc_name: str, *, as_json: bool) -> None:
        real_emit(handle, dcc_name, as_json=as_json)
        with urlopen(f"http://127.0.0.1:{remote_port}/health", timeout=2) as resp:
            remote_ok.append(resp.status == 200)

    monkeypatch.setattr(core_cli, "_emit_ready", _inspect_with_remote)
    assert (
        core_cli.main(
            [
                "serve",
                "--dcc",
                "photoshop",
                "--remote-host",
                "127.0.0.1",
                "--remote-port",
                str(remote_port),
                "--json",
                "--max-run-secs",
                "0.1",
            ]
        )
        == 0
    )
    capsys.readouterr()
    assert remote_ok == [True]


def test_serve_emits_json_endpoint(recorder: _Recorder, capsys: pytest.CaptureFixture[str]) -> None:
    assert core_cli.main(["serve", "--dcc", "maya", "--json", "--max-run-secs", "0"]) == 0

    payload = json.loads(capsys.readouterr().out.splitlines()[0])
    assert payload == {
        "dcc": "maya",
        "mcp_url": "http://127.0.0.1:8765/mcp",
        "port": 8765,
        "gateway": False,
        "instance_id": "fake-instance",
    }


def test_serve_returns_nonzero_when_start_fails(monkeypatch: pytest.MonkeyPatch) -> None:
    def _boom(app_name: str, config: Any = None, **kwargs: Any) -> _FakeServer:
        raise RuntimeError("native core unavailable")

    monkeypatch.setattr("dcc_mcp_core.server_base.create_skill_server", _boom)

    assert core_cli.main(["serve", "--dcc", "maya"]) == 1


def test_top_level_dir_exposes_the_launch_api() -> None:
    names = [name for name in dir(dcc_mcp_core) if not name.startswith("_")]

    assert "create_skill_server" in names
    assert "create_adapter_server" in names
    assert "DccServerBase" in names
    assert "McpHttpConfig" in names


def test_create_adapter_server_is_importable_from_the_package_root() -> None:
    from dcc_mcp_core import create_adapter_server
    from dcc_mcp_core import server

    assert callable(create_adapter_server)
    assert create_adapter_server is server.create_adapter_server
