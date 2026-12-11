"""Isolated headless MAYAPY/PySide6 + real Rust sidecar identity test.

Run in mayapy with source Core/python and Maya/src on PYTHONPATH:
  mayapy -s scripts/ci/smoke_maya_sidecar_registration.py --server <dcc-mcp-server.exe> --scratch <test-dir>
No scene, userStartup, plugin installation, real gateway, or fake host handshake.
"""

from __future__ import annotations

import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit
import uuid


def _host_env(env, base_cwd):
    """Anchor inherited relative PYTHONPATH entries to the original cwd.

    Hosts are launched with cwd=root (the isolated scratch dir). Relative
    source entries would otherwise resolve there and break the source-only
    Core import before the handshake. Absolute entries are kept as-is; an
    empty entry (which Python treats as the current directory) is anchored
    to the original cwd too.
    """
    value = env.get("PYTHONPATH")
    if not value:
        return env
    base = Path(base_cwd).resolve()
    parts = []
    for entry in value.split(os.pathsep):
        if not entry:
            parts.append(str(base))
            continue
        path = Path(entry)
        parts.append(entry if path.is_absolute() else str((base / path).resolve()))
    return dict(env, PYTHONPATH=os.pathsep.join(parts))


def _host():
    from dcc_mcp_maya.sidecar import dispatch_payload
    import maya.cmds  # noqa: F401 — require the real host SDK, without opening a scene
    from PySide6 import __version__ as qt_version
    from PySide6.QtCore import QCoreApplication
    from PySide6.QtCore import QTimer

    from dcc_mcp_core.host.qt_dispatcher import start_qt_server

    app = QCoreApplication([])
    handle = start_qt_server(host="127.0.0.1", port=0, dispatch_handler=dispatch_payload)

    def publish():
        print(
            json.dumps(
                {
                    "host": handle.host,
                    "port": handle.port,
                    "qt": handle.qt_binding,
                    "qt_version": qt_version,
                    "pid": os.getpid(),
                }
            ),
            flush=True,
        )

    QTimer.singleShot(0, publish)
    done = threading.Event()

    def watch_stdin():
        sys.stdin.readline()
        done.set()

    threading.Thread(target=watch_stdin, daemon=True).start()
    timer = QTimer()
    timer.timeout.connect(lambda: app.quit() if done.is_set() else None)
    timer.start(60)
    QTimer.singleShot(75_000, app.quit)  # bounded host lifetime even on controller loss
    try:
        app.exec()
    finally:
        handle.close()


def _stop_host(h):
    if h.poll() is None:
        if h.stdin and not h.stdin.closed:
            h.stdin.close()
        try:
            h.wait(timeout=4)
        except subprocess.TimeoutExpired:
            h.terminate()
            h.wait(timeout=3)


def _reap_sidecar(p):
    if p.poll() is None:
        try:
            p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            p.terminate()
            p.wait(timeout=3)


def _main(binary, scratch, check_hb):
    original_cwd = Path.cwd()
    from dcc_mcp_core.deployment import confirm_sidecar_registration
    from dcc_mcp_core.deployment import launch_sidecar
    from dcc_mcp_core.deployment import query_runtime_state

    scratch.mkdir(parents=True, exist_ok=True)
    binary = binary.resolve(strict=True)
    with ExitStack() as proc_stack:
        root = Path(proc_stack.enter_context(tempfile.TemporaryDirectory(dir=scratch, prefix="run-")))
        reg = root / "private-registry"
        reg.mkdir()
        os.environ.update(
            DCC_MCP_REGISTRY_DIR=str(reg),
            DCC_MCP_GATEWAY_PORT="0",
            DCC_MCP_GATEWAY_REMOTE_HOST="127.0.0.1",
            DCC_MCP_GATEWAY_REMOTE_PORT="0",
            DCC_MCP_LOG_DIR=str(root / "logs"),
            DCC_MCP_DISABLE_DEFAULT_SKILL_PATHS="1",
            DCC_BUDDY_DISABLE="1",
        )
        records = []
        for label in ("A", "B"):
            env = _host_env(dict(os.environ, MAYA_APP_DIR=str(root / ("maya-" + label))), original_cwd)
            h = subprocess.Popen(
                [sys.executable, "-s", str(Path(__file__).resolve()), "--host"],
                cwd=root,
                env=env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=None,
                text=True,
            )
            proc_stack.callback(_stop_host, h)
            line = queue.Queue(maxsize=1)
            threading.Thread(target=lambda reader=h.stdout, sink=line: sink.put(reader.readline()), daemon=True).start()
            info = json.loads(line.get(timeout=15))
            assert info["pid"] == h.pid and info["qt"] == "PySide6" and info["host"] == "127.0.0.1", info
            uid = str(uuid.uuid4())
            rpc = "qtserver://127.0.0.1:{}".format(info["port"])
            launch = launch_sidecar(
                dcc_type="maya",
                host_rpc=rpc,
                watch_pid=h.pid,
                registry_dir=reg,
                server_bin=str(binary),
                instance_id=uid,
                gateway_port=0,
                gateway_remote_port=0,
                gateway_host="127.0.0.1",
                no_ensure_gateway=True,
                require_dispatch_capable=True,
                return_process=True,
                detached=False,
                stdio_log_dir=root / "sidecar-logs",
                wait_ready_timeout_secs=8,
                poll_interval_secs=0.12,
                cwd=root,
            )
            p = launch.get("process")
            if p:
                # If a later assertion fails, stop this host before reaping its child.
                proc_stack.callback(_reap_sidecar, p)
                proc_stack.callback(_stop_host, h)
            assert p is not None and launch["success"] and launch["ready"], (
                launch.get("status"),
                launch.get("reason"),
                launch.get("readiness", {}).get("status"),
            )
            entry = launch["readiness"]["entry"]
            assert entry["role"] == "per-dcc-sidecar" and entry["dispatch_status"] == "ready"
            rows = json.loads((reg / "services.json").read_text(encoding="utf-8"))
            [raw] = [row for row in rows if row["instance_id"] == uid]
            assert entry["host_rpc_uri"] == rpc and raw["host_pid"] == h.pid and raw["pid"] == p.pid
            assert (
                entry["sidecar_pid"] == p.pid
                and not entry["gateway_guardian_enabled"]
                and entry["gateway_runtime_mode"] == "not_configured"
            )
            assert urlsplit(entry["mcp_url"]).hostname == "127.0.0.1"
            print(
                json.dumps(
                    {
                        "label": label,
                        "mayapy_pid": h.pid,
                        "process_pid": p.pid,
                        "registered_sidecar_pid": entry["sidecar_pid"],
                        "registered_pid": raw["pid"],
                        "registered_host_pid": raw["host_pid"],
                        "raw_schema_version": raw.get("schema_version"),
                        "raw_status": raw["status"],
                        "host_rpc": rpc,
                        "mcp_port": urlsplit(entry["mcp_url"]).port,
                        "uuid": uid,
                        "dispatch": entry["dispatch_status"],
                        "qt": info["qt_version"],
                        "gateway_mode": entry["gateway_runtime_mode"],
                        "guardian": entry["gateway_guardian_enabled"],
                        "server": launch["server_binary"]["version"],
                    }
                ),
                flush=True,
            )
            assert confirm_sidecar_registration(launch, p) == uid, "Exact registration failed for " + label
            records.append((h, launch, p, uid, entry))
        a, b = records
        assert a[4]["host_rpc_uri"] != b[4]["host_rpc_uri"] and a[4]["mcp_url"] != b[4]["mcp_url"]
        assert query_runtime_state(reg)["total"] == 2
        assert confirm_sidecar_registration(a[1], b[2]) is None and confirm_sidecar_registration(b[1], a[2]) is None
        if check_hb:
            # Test genuine native out-of-band updates after the row's timestamp ages out.
            # Do not modify the row, sidecars' clocks, heartbeat file, or source.
            end = time.monotonic() + 48
            while True:
                [raw_b] = [
                    row
                    for row in json.loads((reg / "services.json").read_text(encoding="utf-8"))
                    if row["instance_id"] == b[3]
                ]
                stamp = raw_b["last_heartbeat"]
                stamp_ns = (
                    (stamp["secs_since_epoch"] * 10**9 + stamp["nanos_since_epoch"])
                    if isinstance(stamp, dict)
                    else int(stamp * 10**9)
                )
                row_age = (time.time_ns() - stamp_ns) / 1e9
                if row_age > 31:
                    break
                if time.monotonic() > end:
                    raise RuntimeError(
                        "Native snapshot timestamps did not age out; separate-file-only case not exercised"
                    )
                # Block on actual child-liveness observation, up to the earliest qualifying timestamp.
                try:
                    rc = b[2].wait(timeout=min(31.2 - row_age, end - time.monotonic(), 5))
                except subprocess.TimeoutExpired:
                    pass
                else:
                    raise RuntimeError(f"Host watcher exited unexpectedly, code {rc}")
            hb = reg / "heartbeats" / ("maya-" + b[3] + ".hb")
            assert hb.stat().st_size == 16 and confirm_sidecar_registration(b[1], b[2]) == b[3]
            print(
                json.dumps(
                    {
                        "native_heartbeat_only": True,
                        "snapshot_age_s": round(row_age, 3),
                        "hb_bytes": hb.stat().st_size,
                        "matched": b[3],
                    }
                ),
                flush=True,
            )
        _stop_host(a[0])
        assert a[2].wait(timeout=8) == 0
        assert confirm_sidecar_registration(a[1], a[2]) is None
        assert confirm_sidecar_registration(b[1], b[2]) == b[3]
        assert [row["instance_id"] for row in query_runtime_state(reg)["entries"]] == [b[3]]
        _stop_host(b[0])
        assert b[2].wait(timeout=8) == 0
        assert confirm_sidecar_registration(b[1], b[2]) is None
        assert query_runtime_state(reg)["total"] == 0
        print(
            json.dumps(
                {
                    "two_ready": True,
                    "handles_swapped_rejected": True,
                    "a_exited": True,
                    "a_returns_none": True,
                    "b_still_matches": True,
                    "two_real_sidecars_exit_code_0": True,
                    "remaining_rows": 0,
                }
            ),
            flush=True,
        )


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", action="store_true")
    ap.add_argument("--check-native-heartbeat", action="store_true")
    ap.add_argument("--server", type=Path)
    ap.add_argument("--scratch", type=Path)
    args = ap.parse_args()
    if not __debug__:
        ap.error("The smoke must run with assertions enabled")
    if not args.host and (not args.server or not args.scratch):
        ap.error("Pass both --server and --scratch")
    if args.host:
        _host()
    else:
        _main(args.server, args.scratch, args.check_native_heartbeat)
