from __future__ import annotations

import os
from pathlib import Path
import subprocess
import sys
import time
from typing import List

import pytest

from dcc_mcp_core.cua_cli import CuaCliBridge
from dcc_mcp_core.cua_cli import CuaCliError
from dcc_mcp_core.cua_cli import _read_shared_image
from dcc_mcp_core.cua_cli import inspect_cua_contract
from dcc_mcp_core.cua_cli import resolve_cua_command

_FAKE_CLI = r"""from __future__ import print_function
import json
import os
from pathlib import Path
import sys

command = sys.argv[1]
if command == "manifest":
    print(json.dumps({
        "schema_version": 1,
        "name": "dcc-cua",
        "version": "0.4.0",
        "host": {
            "protocol_version": 1,
            "ensure_command": ["host-ensure"],
            "snapshot_transports": ["binary_frame", "shared_memory"],
            "capabilities": ["parallel_discovery_requests"],
        },
        "core_bridge": {
            "command": ["host-jsonl"],
        },
        "runtime": {
            "backend": "cua-driver-sdk",
            "separate_driver_required": False,
        },
    }))
elif command == "host-ensure":
    print(json.dumps({
        "type": "host_ready",
        "status": "existing",
        "protocol_version": 1,
        "host_version": "0.4.0",
    }))
elif command == "host-jsonl":
    output_dir = None
    if "--output-dir" in sys.argv:
        output_dir = Path(sys.argv[sys.argv.index("--output-dir") + 1])
    try:
        for line in sys.stdin:
            request = json.loads(line)
            if request["method"] == "fail":
                response = {
                    "type": "error",
                    "code": "denied",
                    "message": "blocked by fake host",
                    "request_id": request["request_id"],
                }
            elif request["method"] == "image":
                data = b"png"
                output = output_dir / "response-0.bin"
                output.write_bytes(data)
                response = {
                    "type": "snapshot",
                    "request_id": request["request_id"],
                    "image": {"encoding": "binary_frame", "length": len(data)},
                    "_dcc_cua_binary_output": str(output),
                }
            elif request["method"] == "hang":
                import time

                time.sleep(5.0)
                continue
            elif request["method"] == "crash":
                raise SystemExit(7)
            else:
                response = {
                    "type": "pong",
                    "request_id": request["request_id"],
                    "echo": request["params"],
                }
            print(json.dumps(response), flush=True)
    finally:
        marker = os.environ.get("FAKE_CUA_CLOSED")
        if marker:
            Path(marker).write_text("closed", encoding="utf-8")
else:
    raise SystemExit(2)
"""


def _fake_command(tmp_path: Path) -> List[str]:
    script = tmp_path / "fake_cua.py"
    script.write_text(_FAKE_CLI, encoding="utf-8")
    return [sys.executable, str(script)]


def test_manifest_drives_the_core_bridge_commands(tmp_path: Path) -> None:
    contract = inspect_cua_contract(_fake_command(tmp_path))
    assert contract.protocol_version == 1
    assert contract.ensure_command == ("host-ensure",)
    assert contract.bridge_command == ("host-jsonl",)
    assert contract.snapshot_transports == ("binary_frame", "shared_memory")
    assert contract.capabilities == ("parallel_discovery_requests",)
    assert contract.parallel_discovery is True


def test_manifest_rejects_a_separate_driver_dependency(tmp_path: Path) -> None:
    script = tmp_path / "driver_dependent_cua.py"
    script.write_text(
        _FAKE_CLI.replace('"separate_driver_required": False', '"separate_driver_required": True'),
        encoding="utf-8",
    )
    with pytest.raises(CuaCliError, match="must embed its CUA runtime"):
        inspect_cua_contract([sys.executable, str(script)])


def test_manifest_requires_current_stable_cua_runtime(tmp_path: Path) -> None:
    script = tmp_path / "old_cua.py"
    script.write_text(_FAKE_CLI.replace('"version": "0.4.0"', '"version": "0.3.1"'), encoding="utf-8")
    with pytest.raises(CuaCliError, match=r"dcc-cua 0[.]4[.]0 or newer is required"):
        inspect_cua_contract([sys.executable, str(script)])


def test_persistent_jsonl_bridge_correlates_errors_and_closes_on_eof(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    marker = tmp_path / "closed.txt"
    monkeypatch.setenv("FAKE_CUA_CLOSED", str(marker))
    bridge = CuaCliBridge(_fake_command(tmp_path))
    try:
        response = bridge.call("ping", {"agent": "maya"}, request_id="task-42")
        assert response == {"type": "pong", "request_id": "task-42", "echo": {"agent": "maya"}}
        with pytest.raises(CuaCliError, match="blocked by fake host") as failure:
            bridge.call("fail")
        assert failure.value.code == "denied"
    finally:
        bridge.close()
    assert marker.read_text(encoding="utf-8") == "closed"


def test_configured_binary_must_be_absolute(tmp_path: Path) -> None:
    with pytest.raises(CuaCliError, match="absolute path"):
        resolve_cua_command("relative/dcc-cua")
    missing = tmp_path / "missing-dcc-cua"
    with pytest.raises(CuaCliError, match="does not name a file"):
        resolve_cua_command(str(missing.resolve()))


def test_cli_sibling_precedes_an_unrelated_path_cua(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    cli = tmp_path / ("dccmcp.exe" if os.name == "nt" else "dccmcp")
    sibling = tmp_path / ("dcc-cua.exe" if os.name == "nt" else "dcc-cua")
    other = tmp_path / "other" / ("dcc-cua.exe" if os.name == "nt" else "dcc-cua")
    other.parent.mkdir()
    for path in (cli, sibling, other):
        path.write_bytes(b"test")

    def fake_which(name: str) -> str | None:
        return str(cli) if name == "dccmcp" else str(other)

    monkeypatch.setattr("dcc_mcp_core.cua_cli.shutil.which", fake_which)
    assert resolve_cua_command() == [str(sibling.resolve())]


def test_compatibility_cli_sibling_remains_supported(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    cli = tmp_path / ("dcc-mcp-cli.exe" if os.name == "nt" else "dcc-mcp-cli")
    sibling = tmp_path / ("dcc-cua.exe" if os.name == "nt" else "dcc-cua")
    for path in (cli, sibling):
        path.write_bytes(b"test")

    def fake_which(name: str) -> str | None:
        return str(cli) if name == "dcc-mcp-cli" else None

    monkeypatch.setattr("dcc_mcp_core.cua_cli.shutil.which", fake_which)
    assert resolve_cua_command() == [str(sibling.resolve())]


def test_official_install_dir_is_probed_without_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    binary = tmp_path / ("dcc-cua.exe" if os.name == "nt" else "dcc-cua")
    binary.write_bytes(b"test")
    monkeypatch.delenv("DCC_MCP_CUA_BINARY", raising=False)
    monkeypatch.setenv("DCC_MCP_INSTALL_DIR", str(tmp_path))
    monkeypatch.setattr("dcc_mcp_core.cua_cli.shutil.which", lambda _name: None)

    assert resolve_cua_command() == [str(binary.resolve())]


@pytest.mark.skipif(os.name != "nt", reason="Windows installer default")
def test_windows_default_dcc_mcp_bin_is_probed_without_path(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    binary = tmp_path / "dcc-mcp" / "bin" / "dcc-cua.exe"
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b"test")
    monkeypatch.delenv("DCC_MCP_CUA_BINARY", raising=False)
    monkeypatch.delenv("DCC_MCP_INSTALL_DIR", raising=False)
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    monkeypatch.setattr("dcc_mcp_core.cua_cli.shutil.which", lambda _name: None)

    assert resolve_cua_command() == [str(binary.resolve())]


def test_latest_stable_versioned_install_is_probed(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    executable_name = "dcc-cua.exe" if os.name == "nt" else "dcc-cua"
    versions = tmp_path / "versions"
    for version in ("1.0.2", "1.1.0", "1.2.0-beta.1", "not-a-version"):
        path = versions / version / executable_name
        path.parent.mkdir(parents=True)
        path.write_bytes(b"test")
    monkeypatch.delenv("DCC_MCP_CUA_BINARY", raising=False)
    monkeypatch.delenv("DCC_MCP_INSTALL_DIR", raising=False)
    monkeypatch.setattr("dcc_mcp_core.cua_cli._standard_cua_candidates", lambda: ())
    monkeypatch.setattr("dcc_mcp_core.cua_cli._standalone_cua_versions_dir", lambda: versions)
    monkeypatch.setattr("dcc_mcp_core.cua_cli.shutil.which", lambda _name: None)

    assert resolve_cua_command() == [str((versions / "1.1.0" / executable_name).resolve())]


def test_binary_frame_fallback_reads_and_removes_cli_output(tmp_path: Path) -> None:
    bridge = CuaCliBridge(_fake_command(tmp_path), snapshot_transport="binary_frame")
    try:
        response = bridge.call("image")
        output = Path(response["_dcc_cua_binary_output"])
        assert bridge.read_image(response) == b"png"
        assert not output.exists()
    finally:
        bridge.close()


def test_binary_frame_fallback_accepts_the_legacy_core_output_field(tmp_path: Path) -> None:
    script = tmp_path / "fake_legacy_cua.py"
    script.write_text(
        _FAKE_CLI.replace('"_dcc_cua_binary_output"', '"_dcc_mcp_binary_output"'),
        encoding="utf-8",
    )
    bridge = CuaCliBridge([sys.executable, str(script)], snapshot_transport="binary_frame")
    try:
        response = bridge.call("image")
        output = Path(response["_dcc_mcp_binary_output"])
        assert bridge.read_image(response) == b"png"
        assert not output.exists()
    finally:
        bridge.close()


@pytest.mark.skipif(sys.version_info < (3, 8), reason="stdlib shared-memory fixture requires Python 3.8+")
def test_cua_shared_image_reader_opens_the_cross_platform_named_mapping() -> None:
    from multiprocessing import shared_memory

    image_id = os.urandom(8).hex()
    pixels = b"png"
    now = int(time.time())
    fields = (0x4355_4100_5348_4D01, len(pixels), len(pixels), now, 60, 0)
    memory = bytearray().join(value.to_bytes(8, byteorder=sys.byteorder) for value in fields) + pixels
    mapping = shared_memory.SharedMemory(name=f"cua_{image_id}", create=True, size=len(memory))
    try:
        mapping.buf[: len(memory)] = memory
        assert _read_shared_image({"name": mapping.name, "id": image_id, "length": len(pixels)}) == pixels
    finally:
        mapping.close()
        mapping.unlink()


@pytest.mark.skipif(not os.environ.get("DCC_MCP_CUA_E2E_BINARY"), reason="standalone CUA binary not configured")
def test_real_standalone_cua_process_boundary() -> None:
    binary = str(Path(os.environ["DCC_MCP_CUA_E2E_BINARY"]).resolve())
    with CuaCliBridge([binary], shared_host=False) as bridge:
        assert bridge.contract.version == "0.4.0"
        assert "session_health" in bridge.contract.capabilities
        assert "session_input_state_events" in bridge.contract.capabilities
        assert "session_target_state_events" in bridge.contract.capabilities
        response = bridge.call("ping", timeout=10.0)
    assert response["type"] == "pong"
    assert response["protocol_version"] == 1


def test_call_timeout_closes_pipes_and_preserves_timeout_reason(tmp_path: Path) -> None:
    bridge = CuaCliBridge(_fake_command(tmp_path))
    try:
        with pytest.raises(CuaCliError, match="did not answer 'hang' in time") as first:
            bridge.call("hang", timeout=0.2)
        assert first.value.code == "timeout"
        assert bridge.is_closed is True
        assert bridge._process.stdin.closed is True
        assert bridge._process.stdout.closed is True
        assert bridge._process.poll() is not None

        with pytest.raises(CuaCliError, match="closed after 'hang' timed out") as follow_up:
            bridge.call("ping", timeout=0.2)
        assert follow_up.value.code == "timeout"
    finally:
        bridge.close()


def test_close_process_escalates_terminate_to_kill_and_closes_pipes() -> None:
    events = []

    class FakePipe:
        def __init__(self, name: str) -> None:
            self.name = name

        def close(self) -> None:
            events.append(f"close:{self.name}")

    class StubbornProcess:
        def __init__(self) -> None:
            self.stdin = FakePipe("stdin")
            self.stdout = FakePipe("stdout")
            self.wait_calls = 0

        def terminate(self) -> None:
            events.append("terminate")

        def kill(self) -> None:
            events.append("kill")

        def wait(self, timeout: float | None = None) -> int:
            self.wait_calls += 1
            events.append(f"wait:{self.wait_calls}")
            if self.wait_calls == 1:
                raise subprocess.TimeoutExpired(cmd="fake-dcc-cua", timeout=timeout or 0.0)
            return -9

        def poll(self) -> int | None:
            return None

    bridge = object.__new__(CuaCliBridge)
    bridge._closed = False
    bridge._close_reason = None
    bridge._timed_out_method = None
    bridge._process = StubbornProcess()
    bridge._reader = None
    bridge._output_directory = None

    bridge._close_process(reason="timeout", timed_out_method="snapshot")

    assert bridge._closed is True
    assert bridge._close_reason == "timeout"
    assert bridge._timed_out_method == "snapshot"
    assert events == ["close:stdin", "terminate", "wait:1", "kill", "wait:2", "close:stdout"]


def test_unexpected_bridge_exit_reports_exit_code_as_transport_error(tmp_path: Path) -> None:
    bridge = CuaCliBridge(_fake_command(tmp_path))
    try:
        with pytest.raises(CuaCliError, match="exit code 7") as failure:
            bridge.call("crash", timeout=2.0)
        assert failure.value.code == "transport_error"
        assert bridge.is_closed is True
        assert bridge._process.stdin.closed is True
        assert bridge._process.stdout.closed is True
    finally:
        bridge.close()


def test_timeout_shutdown_bounds_live_reader_and_avoids_cross_thread_stdout_close() -> None:
    import queue
    import threading

    release_stdout = threading.Event()
    stdout_closed_by: List[str] = []

    class BlockingStdout:
        def __init__(self) -> None:
            self.closed = False

        def __iter__(self) -> BlockingStdout:
            return self

        def __next__(self) -> str:
            release_stdout.wait(timeout=5.0)
            raise StopIteration

        def close(self) -> None:
            self.closed = True
            stdout_closed_by.append(threading.current_thread().name)

    class FakeStdin:
        def __init__(self) -> None:
            self.closed = False

        def write(self, _data: str) -> int:
            return len(_data)

        def flush(self) -> None:
            return None

        def close(self) -> None:
            self.closed = True

    class FakeProcess:
        def __init__(self) -> None:
            self.stdin = FakeStdin()
            self.stdout = BlockingStdout()
            self.exited = False

        def poll(self) -> int | None:
            return -9 if self.exited else None

        def terminate(self) -> None:
            self.exited = True

        def kill(self) -> None:
            self.exited = True

        def wait(self, timeout: float | None = None) -> int:
            self.exited = True
            return -9

    bridge = object.__new__(CuaCliBridge)
    bridge._lock = threading.RLock()
    bridge._responses = queue.Queue()
    bridge._request_index = 0
    bridge._closed = False
    bridge._close_reason = None
    bridge._timed_out_method = None
    bridge._output_directory = None
    bridge._process = FakeProcess()
    bridge._reader = threading.Thread(
        target=bridge._read_responses,
        name="dcc-cua-jsonl-reader-test",
        daemon=True,
    )
    bridge._reader.start()

    try:
        started = time.monotonic()
        with pytest.raises(CuaCliError, match="did not answer 'snapshot' in time") as first:
            bridge.call("snapshot", timeout=0.05)
        elapsed = time.monotonic() - started
        assert first.value.code == "timeout"
        assert elapsed < 2.5
        assert bridge._process.stdin.closed is True
        assert stdout_closed_by == []
        assert bridge._reader.is_alive() is True

        # Ensure _lock was released to other threads and follow-up calls still report timeout.
        lock_acquired = []

        def probe_lock() -> None:
            got = bridge._lock.acquire(blocking=False)
            lock_acquired.append(got)
            if got:
                bridge._lock.release()

        probe = threading.Thread(target=probe_lock)
        probe.start()
        probe.join(timeout=1.0)
        assert lock_acquired == [True]

        with pytest.raises(CuaCliError, match="closed after 'snapshot' timed out") as follow_up:
            bridge.call("ping", timeout=0.05)
        assert follow_up.value.code == "timeout"
        bridge.close()
    finally:
        release_stdout.set()
        bridge._reader.join(timeout=2.0)

    assert not bridge._reader.is_alive()
    assert bridge._process.stdout.closed is True
    assert stdout_closed_by == ["dcc-cua-jsonl-reader-test"]


def test_output_directory_cleanup_oserror_does_not_mask_timeout_or_close(tmp_path: Path) -> None:
    cleanup_calls = 0

    class FailingTempDir:
        def __init__(self, name: str) -> None:
            self.name = name

        def cleanup(self) -> None:
            nonlocal cleanup_calls
            cleanup_calls += 1
            raise PermissionError("handle still open")

    # Path 1: timeout call preserves CuaCliError("timeout") despite OSError.
    timeout_bridge = CuaCliBridge(_fake_command(tmp_path), snapshot_transport="binary_frame")
    real_dir = timeout_bridge._output_directory
    assert real_dir is not None
    timeout_bridge._output_directory = FailingTempDir(real_dir.name)
    try:
        with pytest.raises(CuaCliError, match="did not answer 'hang' in time") as failure:
            timeout_bridge.call("hang", timeout=0.2)
        assert failure.value.code == "timeout"
        assert timeout_bridge._output_directory is None
        assert timeout_bridge.is_closed is True
        assert cleanup_calls == 1
        timeout_bridge.close()
        assert cleanup_calls == 1
    finally:
        real_dir.cleanup()

    # Path 2: close() swallows OSError so UiControlHostClient.stop() stays idempotent.
    close_bridge = CuaCliBridge(_fake_command(tmp_path), snapshot_transport="binary_frame")
    real_dir2 = close_bridge._output_directory
    assert real_dir2 is not None
    close_bridge._output_directory = FailingTempDir(real_dir2.name)
    try:
        close_bridge.close()
        assert close_bridge._output_directory is None
        assert close_bridge.is_closed is True
        assert cleanup_calls == 2
        close_bridge.close()
        assert cleanup_calls == 2
    finally:
        real_dir2.cleanup()
