"""Atomic writer for the per-DCC sidecar ``--metadata-file`` contract.

In GUI hosts the registry row is owned by the ``dcc-mcp-server sidecar``
process. An in-process adapter publishes facts only it can observe (for
example ``native_mcp_bridge*`` keys describing the host's own MCP bridge) by
replacing one JSON file. The sidecar polls the file independently of its
heartbeat and applies the schema and sequence rules before merging keys into
its row. The writer checks key and value rules before replacing the file to
keep rejected updates out of the cumulative base. Never write tokens or
values derived from tokens into this file.

Each file replacement overwrites the previous sample, and the sidecar reads
the file periodically, so an intermediate sample can be replaced
before it is read. :func:`write_sidecar_metadata_file` therefore writes
*cumulative* samples: values are merged over the previous sample written by
the same process, and deletion markers (``""``) are kept, so the newest file
always describes the complete intended state. Use one writer per file.

The helper performs blocking file I/O on its caller's thread. Use a
background worker for publication when the UI must stay responsive.

Detect support before passing the flag: older ``dcc-mcp-server`` builds do not
list ``--metadata-file`` in ``dcc-mcp-server sidecar --help``.
"""

from __future__ import annotations

import contextlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time
from typing import Any
from typing import Mapping

from dcc_mcp_core._path_util import to_resolved_path
from dcc_mcp_core.constants import ENV_SIDECAR_METADATA_FILE

SIDECAR_METADATA_SCHEMA = 1
SIDECAR_METADATA_FLAG = "--metadata-file"
SIDECAR_METADATA_FILE_ENV = ENV_SIDECAR_METADATA_FILE
# Opt-in advertised through the metadata file: the adapter's in-process server
# serves POST /v1/call, so the gateway may route calls to its discovery URL.
SIDECAR_METADATA_CALL_CAPABLE_KEY = "native_mcp_call_capable"

# Match the Rust reader's integer widths so a sample the sidecar would reject
# never replaces a valid one on disk.
_MAX_U32 = 0xFFFFFFFF
_MAX_U64 = 0xFFFFFFFFFFFFFFFF

# Match the entry rules in the sidecar's native_metadata module.
_METADATA_KEY = re.compile(r"native_mcp_[a-z0-9_]{1,48}")
_CREDENTIAL_KEY_MARKERS = ("secret", "password", "authorization", "credential", "cookie")
_TOKEN_MODE_SUFFIX = "_token_mode"
_METADATA_VALUE = re.compile(r"[ -~]{0,256}")
_LOOPBACK_MCP_URL = re.compile(r"http://127\.0\.0\.1:([0-9]{1,5})/mcp")
_MAX_METADATA_KEYS = 16

# Windows refuses to replace a file while another process briefly holds it
# without delete sharing (for example an antivirus scan); retry a few times.
_REPLACE_ATTEMPTS = 5
_REPLACE_RETRY_SECS = 0.02


def build_sidecar_metadata_sample(
    metadata: Mapping[str, Any],
    seq: int,
    writer_pid: int | None = None,
    probed_at_unix: int | None = None,
) -> dict[str, Any]:
    """Return one ``schema`` 1 sample.

    ``metadata`` values are converted with ``str``; pass ``""`` to delete a
    key from the registry row. ``seq`` must increase for every new sample
    written by the same process.
    """
    if isinstance(seq, bool) or int(seq) < 0 or int(seq) > _MAX_U64:
        raise ValueError("seq must be a non-negative integer within the u64 range")
    pid = os.getpid() if writer_pid is None else int(writer_pid)
    if pid <= 0 or pid > _MAX_U32:
        raise ValueError("writer_pid must be a positive integer within the u32 range")
    probed = int(time.time()) if probed_at_unix is None else int(probed_at_unix)
    if probed < 0 or probed > _MAX_U64:
        raise ValueError("probed_at_unix must be a non-negative integer within the u64 range")
    return {
        "schema": SIDECAR_METADATA_SCHEMA,
        "writer_pid": pid,
        "seq": int(seq),
        "probed_at_unix": probed,
        "metadata": {str(key): str(value) for key, value in metadata.items()},
    }


def write_sidecar_metadata_file(
    path: Any,
    metadata: Mapping[str, Any],
    seq: int,
    writer_pid: int | None = None,
    probed_at_unix: int | None = None,
) -> dict[str, Any]:
    """Atomically replace ``path`` with one cumulative sample and return it.

    ``metadata`` is merged over the previous sample at ``path`` when that
    sample was written by the same ``writer_pid``; keys set to ``""`` stay in
    the file as deletion markers. Invalid new entries and cumulative samples
    over 16 keys raise ``ValueError`` before replacing the file.
    The path is resolved exactly like
    ``build_sidecar_command(metadata_file=...)`` resolves it. The file is
    written to a temporary sibling, flushed to disk, then renamed over the
    target, so the sidecar never observes a partially written file.
    """
    target = to_resolved_path(path)
    if target is None:
        raise ValueError("path must not be empty")
    sample = build_sidecar_metadata_sample(
        metadata,
        seq,
        writer_pid=writer_pid,
        probed_at_unix=probed_at_unix,
    )
    update = sample["metadata"]
    if any(not _valid_metadata_entry(key, value) for key, value in update.items()):
        raise ValueError("invalid sidecar metadata key or value")
    previous = _previous_metadata(target, sample["writer_pid"])
    cumulative = {**previous, **update}
    # Validate the whole file, not just the new entries: the sidecar accepts or
    # rejects a sample as a whole, so one invalid carried-over entry would make
    # it discard this sample and lose the valid update with it.
    if any(not _valid_metadata_entry(key, value) for key, value in cumulative.items()):
        raise ValueError("invalid sidecar metadata key or value")
    if len(cumulative) > _MAX_METADATA_KEYS:
        raise ValueError("sidecar metadata supports at most 16 keys, including deletion markers")
    sample["metadata"] = cumulative
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary_name = tempfile.mkstemp(prefix=".sidecar-metadata-", suffix=".tmp", dir=str(target.parent))
    temporary = Path(temporary_name)
    try:
        with os.fdopen(fd, "w", encoding="ascii") as handle:
            json.dump(sample, handle, ensure_ascii=True, separators=(",", ":"))
            handle.flush()
            os.fsync(handle.fileno())
        _replace(temporary, target)
    except BaseException:
        with contextlib.suppress(OSError):
            temporary.unlink()
        raise
    return sample


def _previous_metadata(target: Path, writer_pid: int) -> dict[str, str]:
    """Metadata of the existing sample at ``target`` from the same writer."""
    try:
        existing = json.loads(target.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    if not isinstance(existing, dict) or existing.get("writer_pid") != writer_pid:
        return {}
    metadata = existing.get("metadata")
    if not isinstance(metadata, dict):
        return {}
    # A file from an older writer may contain entries the sidecar would reject.
    # Carrying those into a new cumulative sample would make the sidecar reject
    # the whole sample, so drop them and let the next write recover.
    return {key: value for key, value in metadata.items() if _valid_metadata_entry(key, value)}


def _valid_metadata_entry(key: str, value: Any) -> bool:
    if not _METADATA_KEY.fullmatch(key) or any(marker in key for marker in _CREDENTIAL_KEY_MARKERS):
        return False
    token_part = key[: -len(_TOKEN_MODE_SUFFIX)] if key.endswith(_TOKEN_MODE_SUFFIX) else key
    if "token" in token_part or not isinstance(value, str) or not _METADATA_VALUE.fullmatch(value):
        return False
    if "bearer" in value.lower():
        return False
    if value and key.endswith("_url"):
        match = _LOOPBACK_MCP_URL.fullmatch(value)
        return match is not None and 1 <= int(match.group(1)) <= 65535
    return True


def _replace(source: Path, target: Path) -> None:
    for attempt in range(_REPLACE_ATTEMPTS):
        try:
            source.replace(target)
            return
        except PermissionError:
            if not sys.platform.startswith("win") or attempt == _REPLACE_ATTEMPTS - 1:
                raise
            time.sleep(_REPLACE_RETRY_SECS)


__all__ = [
    "SIDECAR_METADATA_CALL_CAPABLE_KEY",
    "SIDECAR_METADATA_FILE_ENV",
    "SIDECAR_METADATA_FLAG",
    "SIDECAR_METADATA_SCHEMA",
    "build_sidecar_metadata_sample",
    "write_sidecar_metadata_file",
]
