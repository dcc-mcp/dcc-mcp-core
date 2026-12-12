"""Confirm one host-owned launch from its actual, dispatch-ready registry row."""

from __future__ import annotations

from pathlib import Path
import re
import struct
import subprocess
import time

from dcc_mcp_core._install_lifecycle_runtime import ROLE_METADATA_KEY
from dcc_mcp_core._install_lifecycle_runtime import ROLE_PER_DCC_SIDECAR
from dcc_mcp_core._install_lifecycle_runtime import _read_registry_entries
from dcc_mcp_core._install_lifecycle_sidecar import _normalize_instance_id

# Wire format owned by dcc-mcp-transport's discovery/file_registry/heartbeat.rs.
# Heartbeats are written out of band: services.json mtime is NOT a process heartbeat.
_HB = struct.Struct("<QQ")
_HB_MULT = 0x9E3779B97F4A7C15
_HB_MAGIC = 0x4443434D43504842
_MAX_AGE_NS = 30 * 10**9

# A DCC type becomes a single filename component in <dcc>-<uuid>.hb and a field
# in the exact registry row. Custom names may contain dots (e.g. "my.dcc"),
# which build_sidecar_command accepts and Rust registers unchanged. Path
# separators stay rejected; with a fixed suffix, dots cannot traverse.
_SAFE_DCC_NAME = re.compile(r"[A-Za-z0-9_.-]+")


def _recent_heartbeat(root: Path, dcc: str, requested: str, stored: object) -> bool:
    now = time.time_ns()
    if isinstance(stored, dict):
        secs, ns = stored.get("secs_since_epoch"), stored.get("nanos_since_epoch")
        if type(secs) is int and type(ns) is int and 0 <= ns < 10**9 and 0 <= now - (secs * 10**9 + ns) <= _MAX_AGE_NS:
            return True
    elif type(stored) in (int, float):
        # Legacy time.time() on Windows converts nanoseconds through a double.
        # Integer division can round the same tick one ULP lower or higher.
        # Accept both representations of the boundary, without a clock-skew window.
        oldest = now - _MAX_AGE_NS
        lower = min(oldest / 10**9, float(oldest) / 10**9)
        upper = max(now / 10**9, float(now) / 10**9)
        if lower <= stored <= upper:
            return True
    try:
        with (root / "heartbeats" / (dcc + "-" + requested + ".hb")).open("rb") as handle:
            payload = handle.read(_HB.size + 1)
    except OSError:
        return False
    if len(payload) != _HB.size:
        return False
    epoch_ns, check = _HB.unpack(payload)
    checksum = ((epoch_ns * _HB_MULT) % (1 << 64)) ^ _HB_MAGIC
    return check == checksum and 0 <= time.time_ns() - epoch_ns <= _MAX_AGE_NS


def confirm_sidecar_registration(launch_contract: dict, process: subprocess.Popen) -> str | None:
    """Sample a registration off the UI thread. No retry, network access or retarget.

    Use the trusted build_sidecar_command output for a fresh explicit launch
    UUID and the Popen for that launch (not an arbitrary PID or a wrapper).
    The caller owns the generation and discards a result delivered after
    detach/replacement. This point-in-time observation is not a grant.
    """
    selector = launch_contract.get("readiness_selector")
    if launch_contract.get("success") is not True or not isinstance(selector, dict):
        return None
    requested = selector.get("instance_id")
    if not isinstance(requested, str) or not requested or _normalize_instance_id(requested) != requested:
        return None
    dcc, rpc = selector.get("dcc_type"), selector.get("host_rpc")
    root, watch_pid = launch_contract.get("registry_dir"), launch_contract.get("watch_pid")
    dispatch = launch_contract.get("dispatch_contract")
    if not (
        launch_contract.get("role") == ROLE_PER_DCC_SIDECAR
        and isinstance(dcc, str)
        and _SAFE_DCC_NAME.fullmatch(dcc) is not None
        and dcc == launch_contract.get("dcc_type")
        and isinstance(rpc, str)
        and rpc
        and rpc == launch_contract.get("host_rpc")
        and isinstance(dispatch, dict)
        and dispatch.get("dispatch_ready_capable") is True
        and isinstance(root, str)
        and Path(root).is_absolute()
        and type(watch_pid) is int
        and watch_pid > 0
        and type(process.pid) is int
        and process.pid > 0
        and process.poll() is None
    ):
        return None
    try:
        # Unlike diagnostic discovery, read ONLY the launch registry. Match the
        # full UUID before consulting metadata; duplicates must not be ranked.
        rows = [row for row in _read_registry_entries(root) if row.get("instance_id") == requested]
    except (OSError, ValueError):
        return None
    if len(rows) != 1:
        return None
    row = rows[0]
    # Rust treats a missing ServiceEntry schema_version as legacy v0.
    schema = row.get("schema_version", 0)
    if type(schema) is not int or schema not in (0, 1):
        return None
    metadata = row.get("metadata")
    if not isinstance(metadata, dict):
        return None
    pid = process.pid
    if not (
        row.get("status") in ("available", "busy")
        and row.get("dcc_type") == dcc
        and type(row.get("pid")) is int
        and row["pid"] == pid
        and type(row.get("host_pid")) is int
        and row["host_pid"] == watch_pid
        and metadata.get(ROLE_METADATA_KEY) == ROLE_PER_DCC_SIDECAR
        and metadata.get("sidecar_pid") == str(pid)
        and metadata.get("host_rpc_uri") == rpc
        and metadata.get("dispatch_status") == "ready"
        and isinstance(metadata.get("mcp_url"), str)
        and metadata["mcp_url"].strip()
    ):
        return None
    if not _recent_heartbeat(Path(root), dcc, requested, row.get("last_heartbeat")):
        return None
    return requested if process.poll() is None else None
