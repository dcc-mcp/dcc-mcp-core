"""Cross-process tests for the optional native log archive feature."""

from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys

import pytest

from dcc_mcp_core.experimental import log_archive


@pytest.fixture
def enabled_archive():
    try:
        log_archive._native()
    except RuntimeError:
        pytest.skip("native archive integration requires the log-archive Cargo feature")


def test_invalid_segment_and_scope_fail_before_io(tmp_path):
    with pytest.raises(ValueError):
        log_archive.ClosedLogs(tmp_path, account=" ", project="film")
    with pytest.raises(ValueError):
        log_archive.ClosedLogs(Path(), account="artist", project="film")
    logs = log_archive.ClosedLogs(tmp_path, account="artist", project="film")
    for name in ("", "..", "../other", "file:stream", "x/y", "x\\y", "a" * 81):
        with pytest.raises(ValueError):
            logs._path(name)
    assert not list(tmp_path.iterdir())


def test_cross_process_correlation_and_recovery(tmp_path, enabled_archive):
    env = dict(os.environ)
    env.update(
        DCC_MCP_LOG_ARCHIVE_DIR=str(tmp_path),
        DCC_MCP_LOG_ARCHIVE_ACCOUNT="artist",
        DCC_MCP_LOG_ARCHIVE_PROJECT="film",
    )

    def invoke(operation, data, *, code=0):
        proc = subprocess.run(
            [sys.executable, "-m", log_archive.__name__, operation, "closed", "--limit", "1"],
            env=env,
            input=data,
            capture_output=True,
            timeout=30,
            check=False,
        )
        assert proc.returncode == code, proc.stderr
        assert b"private-placeholder" not in proc.stdout + proc.stderr
        return json.loads(proc.stdout)

    payload = b"private-placeholder\r\ntrace=17 failed\n\xff\ntrace=17 cancelled"
    assert invoke("write", payload) == {"status": "stored"}
    assert invoke("write", b"replacement", code=1) == {"status": "already_exists"}
    assert invoke("find", b"trace=17\r\n") == {
        "status": "verified",
        "matches": [{"line": 2, "offset": payload.index(b"trace=17")}],
        "truncated": True,
    }
    assert invoke("find", b"trace=18") == {"status": "verified", "matches": [], "truncated": False}
    logs = log_archive.ClosedLogs(tmp_path, account="artist", project="film")
    assert logs.recover("closed") == payload
    env["DCC_MCP_LOG_ARCHIVE_PROJECT"] = "other"
    assert invoke("find", b"trace=17", code=1) == {"status": "unauthorized"}
    env["DCC_MCP_LOG_ARCHIVE_PROJECT"] = "film"
    assert invoke("find", b"x" * 1026, code=1) == {"status": "unknown"}
    segment = next(tmp_path.glob("*.dcclog"))
    segment.write_bytes(segment.read_bytes()[:-1])
    assert invoke("find", b"trace=17", code=1) == {"status": "unknown"}
