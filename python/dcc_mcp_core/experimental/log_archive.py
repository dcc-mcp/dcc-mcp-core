"""Local, opt-in SDK and command line for immutable, closed diagnostic logs.

Run with `python -m dcc_mcp_core.experimental.log_archive`. Only an operator
should configure the private directory, account and project. No file discovery,
remote endpoints, secrets in command arguments or automatic retention.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import sys
from typing import Any

_MAX_RAW = 4 * 1024 * 1024
_MAX_ARCHIVE = _MAX_RAW + 1024


def _native() -> Any:
    try:
        from dcc_mcp_core import _core
    except ImportError as exc:
        raise RuntimeError("log-archive feature unavailable") from exc

    if not hasattr(_core, "_archive_closed_log"):
        raise RuntimeError("log-archive feature unavailable")
    return _core


class ClosedLogs:
    """Local capability created from an authenticated operator's configuration."""

    def __init__(self, directory: Path, *, account: str, project: str) -> None:
        if not directory.is_absolute() or not directory.is_dir() or directory.is_symlink():
            raise ValueError("private archive directory required")
        if not account.strip() or not project.strip():
            raise ValueError("account and project are required")
        self._root = directory.resolve(strict=True)
        self._account = account
        self._project = project

    def _path(self, segment: str) -> Path:
        if not re.fullmatch(r"[a-zA-Z0-9_-]{1,80}", segment):
            raise ValueError("invalid segment name")
        # A fixed prefix avoids reserved device names on Windows.
        path = self._root / f"segment-{segment}.dcclog"
        if path.is_symlink():
            raise ValueError("unexpected segment link")
        return path

    def _read(self, segment: str) -> bytes:
        path = self._path(segment)
        if not path.is_file():
            raise FileNotFoundError("segment unavailable")
        with path.open("rb") as stream:
            data = stream.read(_MAX_ARCHIVE + 1)
        if len(data) > _MAX_ARCHIVE:
            raise ValueError("oversized segment")
        return data

    def write(self, segment: str, data: bytes) -> None:
        """Persist already redacted input once. No source file is modified."""
        _native()._archive_closed_log(self._path(segment), data, self._account, self._project)

    def find(self, segment: str, literal: bytes, *, limit: int = 100) -> dict[str, Any]:
        """Return bounded source coordinates without returning log contents."""
        hits, truncated = _native()._find_log_matches(self._read(segment), literal, limit, self._account, self._project)
        return {"matches": [{"line": line, "offset": offset} for line, offset in hits], "truncated": truncated}

    def recover(self, segment: str) -> bytes:
        """Restore exact bytes within the trusted local recovery process."""
        return _native()._recover_closed_log(self._read(segment), self._account, self._project)


def main() -> int:
    """Read a closed batch or a literal query from stdin. Emit metadata only."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("write", "find"))
    parser.add_argument("segment")
    parser.add_argument("--limit", type=int, default=100)
    args = parser.parse_args()
    try:
        logs = ClosedLogs(
            Path(os.environ["DCC_MCP_LOG_ARCHIVE_DIR"]),
            account=os.environ["DCC_MCP_LOG_ARCHIVE_ACCOUNT"],
            project=os.environ["DCC_MCP_LOG_ARCHIVE_PROJECT"],
        )
        if args.operation == "write":
            logs.write(args.segment, sys.stdin.buffer.read(_MAX_RAW + 1))
            result = {"status": "stored"}
        else:
            literal = sys.stdin.buffer.read(1027)
            if len(literal) > 1026 or not 1 <= args.limit <= 1024:
                raise ValueError("invalid query")
            if literal.endswith(b"\r\n"):
                literal = literal[:-2]
            elif literal.endswith(b"\n"):
                literal = literal[:-1]
            result = {"status": "verified", **logs.find(args.segment, literal, limit=args.limit)}
    except PermissionError:
        result = {"status": "unauthorized"}
    except FileExistsError:
        result = {"status": "already_exists"}
    except (KeyError, RuntimeError, OSError, ValueError, OverflowError):
        result = {"status": "unknown"}
    print(json.dumps(result))
    return 0 if result["status"] in ("stored", "verified") else 1


if __name__ == "__main__":
    sys.exit(main())
