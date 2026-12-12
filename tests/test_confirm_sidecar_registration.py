"""One host-owned launch, using the on-disk registry format (not a live DCC)."""

from __future__ import annotations

import json
import struct
import time
from types import SimpleNamespace
from uuid import uuid4

import pytest

from dcc_mcp_core import deployment


def launch(root, pid, watch_pid, rpc, dcc="maya"):
    requested = str(uuid4())
    contract = deployment.build_sidecar_command(
        dcc_type=dcc, host_rpc=rpc, watch_pid=watch_pid, instance_id=requested, registry_dir=root
    )
    assert contract["success"]
    proc = SimpleNamespace(pid=pid, poll=lambda: None)
    row = {
        "last_heartbeat": time.time(),
        "instance_id": requested,
        "dcc_type": dcc,
        "pid": pid,
        "host_pid": watch_pid,
        "status": "available",
        "metadata": {
            "dcc_mcp_role": "per-dcc-sidecar",
            "dispatch_status": "ready",
            "sidecar_pid": str(pid),
            "host_rpc_uri": rpc,
            "mcp_url": "http://127.0.0.1:11889/mcp",
        },
    }
    return contract, proc, row


def store(root, *rows):
    (root / "services.json").write_text(json.dumps(rows), encoding="utf-8")


def test_two_bindings_and_stale_generation_with_reused_numbers(tmp_path):
    contract, proc, a = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888")
    other, child, b = launch(tmp_path, 102, 202, "qtserver://127.0.0.1:11898")
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    store(tmp_path, b, a)
    assert deployment.confirm_sidecar_registration(contract, proc) == a["instance_id"]
    assert deployment.confirm_sidecar_registration(other, child) == b["instance_id"]
    assert deployment.confirm_sidecar_registration(contract, child) is None
    store(tmp_path, b)
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    new, new_proc, replacement = launch(tmp_path, 101, 201, contract["host_rpc"])
    store(tmp_path, replacement, b)
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    assert deployment.confirm_sidecar_registration(new, new_proc) == replacement["instance_id"]
    # A late read of the old generation cannot switch to B or to replacement.
    proc.poll = lambda: 0
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    assert deployment.confirm_sidecar_registration(other, child) == b["instance_id"]


@pytest.mark.parametrize(
    ("section", "key", "value"),
    [
        ("row", "pid", 999),
        ("row", "host_pid", 999),
        ("row", "host_pid", None),
        ("row", "dcc_type", "blender"),
        ("row", "status", "shutting_down"),
        ("row", "status", "stale"),
        ("row", "schema_version", 2),
        ("row", "schema_version", True),
        ("metadata", "sidecar_pid", "999"),
        ("metadata", "host_rpc_uri", "qtserver://127.0.0.1:11111"),
        ("metadata", "dcc_mcp_role", "gateway"),
        ("metadata", "dispatch_status", "booting"),
        ("metadata", "mcp_url", ""),
    ],
)
def test_reject_mismatching_or_unready_row(tmp_path, section, key, value):
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888")
    (row if section == "row" else row["metadata"])[key] = value
    store(tmp_path, row)
    assert deployment.confirm_sidecar_registration(contract, proc) is None


def test_reject_duplicate_or_partial_or_unreadable_registration(tmp_path):
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888")
    store(tmp_path, row, row)
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    store(tmp_path, row)
    for partial in (None, "", row["instance_id"][:8]):
        incomplete = dict(contract, readiness_selector=dict(contract["readiness_selector"], instance_id=partial))
        assert deployment.confirm_sidecar_registration(incomplete, proc) is None
    (tmp_path / "services.json").write_text("incomplete", encoding="utf-8")
    assert deployment.confirm_sidecar_registration(contract, proc) is None


def test_child_exit_during_read_revokes_observation(tmp_path):
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888")
    store(tmp_path, row)
    proc.poll = iter([None, 1]).__next__
    assert deployment.confirm_sidecar_registration(contract, proc) is None


def test_idle_child_requires_recent_registry_or_checked_heartbeat(tmp_path):
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888")
    for bad in (None, time.time() + 300, 0, {}, {"secs_since_epoch": 0, "nanos_since_epoch": -1}):
        row["last_heartbeat"] = bad
        store(tmp_path, row)
        assert deployment.confirm_sidecar_registration(contract, proc) is None
    path = tmp_path / "heartbeats" / ("maya-" + row["instance_id"] + ".hb")
    path.parent.mkdir()
    ns = time.time_ns()
    check = (ns * 0x9E3779B97F4A7C15 & 0xFFFFFFFFFFFFFFFF) ^ 0x4443434D43504842
    path.write_bytes(struct.pack("<QQ", ns, check ^ 1))
    assert deployment.confirm_sidecar_registration(contract, proc) is None
    path.write_bytes(struct.pack("<QQ", ns, check))
    assert deployment.confirm_sidecar_registration(contract, proc) == row["instance_id"]
    path.unlink()
    row["last_heartbeat"] = {"secs_since_epoch": ns // 10**9, "nanos_since_epoch": ns % 10**9}
    store(tmp_path, row)
    assert deployment.confirm_sidecar_registration(contract, proc) == row["instance_id"]


@pytest.mark.parametrize("dcc", ["my.dcc", "studio.2024", "a.b-c_d"])
def test_accepts_safe_custom_dcc_names_with_dots(tmp_path, dcc):
    """Custom DCC names accepted by the builder must be confirmable."""
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888", dcc=dcc)
    store(tmp_path, row)
    assert deployment.confirm_sidecar_registration(contract, proc) == row["instance_id"]


@pytest.mark.parametrize("dcc", ["a/b", "a\\b", "has space", "a@b", "..\\x"])
def test_rejects_dcc_names_that_are_unsafe_path_components(tmp_path, dcc):
    """Names with path separators, whitespace or other unsafe characters cannot be confirmed."""
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888", dcc=dcc)
    store(tmp_path, row)
    assert deployment.confirm_sidecar_registration(contract, proc) is None


def test_same_windows_tick_is_fresh_but_the_next_float_is_not(tmp_path, monkeypatch):
    from dcc_mcp_core.deployment import sidecar_registration

    # A Windows 3.8 tick whose float-first conversion rounds up by one ULP.
    tick = 1_797_051_421_805_902_800
    exact = tick / 10**9
    legacy = float(tick) / 10**9
    assert legacy > exact
    contract, proc, row = launch(tmp_path, 101, 201, "qtserver://127.0.0.1:11888", dcc="my.dcc")
    monkeypatch.setattr(sidecar_registration, "time", SimpleNamespace(time_ns=lambda: tick))
    for seconds in (legacy, exact):
        row["last_heartbeat"] = seconds
        store(tmp_path, row)
        assert deployment.confirm_sidecar_registration(contract, proc) == row["instance_id"]
    for seconds in (legacy + (legacy - exact), exact - 31):
        row["last_heartbeat"] = seconds
        store(tmp_path, row)
        assert deployment.confirm_sidecar_registration(contract, proc) is None
