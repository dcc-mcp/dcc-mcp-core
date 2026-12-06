"""Atomic writer for the per-DCC sidecar ``--metadata-file`` contract.

In GUI hosts the registry row is owned by the ``dcc-mcp-server sidecar``
process. An in-process adapter publishes facts only it can observe (for
example ``native_mcp_bridge*`` keys describing the host's own MCP bridge) by
replacing one JSON file; the sidecar re-reads it on every heartbeat and merges
the validated keys into its row. Nothing here runs on, or waits for, the DCC
main thread.

The sidecar is the single authority for validation (key whitelist
``native_mcp_[a-z0-9_]{1,48}``, at most 16 keys, printable ASCII values up to
256 bytes, ``*_url`` values of the form ``http://127.0.0.1:<port>/mcp``, no
credentials, strictly increasing ``seq`` per ``writer_pid``). A rejected
sample leaves the last accepted values in place. Never write tokens or values
derived from tokens into this file.

Each file replacement overwrites the previous sample, and the sidecar reads
the file only once per heartbeat, so an intermediate sample can be replaced
before it is read. :func:`write_sidecar_metadata_file` therefore writes
*cumulative* samples: values are merged over the previous sample written by
the same process, and deletion markers (``""``) are kept, so the newest file
always describes the complete intended state. Use one writer per file.

The helper performs blocking file I/O on its caller's thread. Sidecar
ingestion never needs the DCC main thread, but an adapter that must not block
its UI should call the helper from a background thread or a deferred callback.

Detect support before passing the flag: older ``dcc-mcp-server`` builds do not
list ``--metadata-file`` in ``dcc-mcp-server sidecar --help``.
"""

from __future__ import annotations

import contextlib
import json
import os
from pathlib import Path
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
    if isinstance(seq, bool) or int(seq) < 0:
        raise ValueError("seq must be a non-negative integer")
    pid = os.getpid() if writer_pid is None else int(writer_pid)
    if pid <= 0:
        raise ValueError("writer_pid must be a positive integer")
    probed = int(time.time()) if probed_at_unix is None else int(probed_at_unix)
    if probed < 0:
        raise ValueError("probed_at_unix must be a non-negative integer")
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
    the file as deletion markers. The path is resolved exactly like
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
    previous = _previous_metadata(target, sample["writer_pid"])
    if previous:
        sample["metadata"] = {**previous, **sample["metadata"]}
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
    return {str(key): str(value) for key, value in metadata.items() if isinstance(value, str)}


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
    "SIDECAR_METADATA_FILE_ENV",
    "SIDECAR_METADATA_FLAG",
    "SIDECAR_METADATA_SCHEMA",
    "build_sidecar_metadata_sample",
    "write_sidecar_metadata_file",
]
