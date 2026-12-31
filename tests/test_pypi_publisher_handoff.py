"""Execute the release ownership decision and summary for both package handoffs."""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

import pytest

from dcc_mcp_core import yaml_loads

ROOT = Path(__file__).resolve().parents[1]
# WSL's bash.exe does not forward arbitrary Windows environment variables.
# Use Git Bash with the same environment contract as Actions on Linux.
BASH = shutil.which("bash")
if sys.platform == "win32":
    git = shutil.which("git")
    BASH = shutil.which("bash", path=str(Path(git).resolve().parents[1] / "bin")) if git else None
CORE = "dcc-mcp/dcc-mcp-core"
SERVER = "dcc-mcp/dcc-mcp-server"
SEMANTIC = "dcc-mcp/dcc-mcp-core-semantic"


def _jobs() -> dict:
    return yaml_loads((ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8"))["jobs"]


def test_active_publisher_map_routes_each_project_once() -> None:
    jobs = _jobs()
    owners = json.loads((ROOT / "config/pypi-publishers.json").read_text(encoding="utf-8"))
    for key, repo in (("server", SERVER), ("semantic", SEMANTIC)):
        assert owners[repo.split("/")[1]] in (CORE, repo)
        assert f"needs.release-please.outputs.{key}_publisher == '{CORE}'" in jobs[f"publish-{key}-pypi"]["if"]
        assert jobs["release-please"]["outputs"][key + "_publisher"] == "${{ steps.publishers.outputs." + key + " }}"
    assert "publish-server-pypi" in jobs["publish-mcp-registry"]["needs"]
    assert "_publisher" not in jobs["publish-core-pypi"]["if"]


def test_unknown_or_crossed_publisher_fails_before_release(tmp_path: Path) -> None:
    step = next(step for step in _jobs()["release-please"]["steps"] if step.get("id") == "publishers")
    code = step["run"].split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
    data = tmp_path / "owners.json"
    for owner in (CORE, SERVER, SEMANTIC, "another-owner"):
        data.write_text(json.dumps({"dcc-mcp-server": owner, "dcc-mcp-core-semantic": CORE}), encoding="utf-8")
        result = subprocess.run(
            [sys.executable, "-I", "-c", code, str(data)], capture_output=True, text=True, check=False
        )
        if owner in (CORE, SERVER):
            assert result.returncode == 0, result.stderr
            assert result.stdout.splitlines() == [f"server={owner}", f"semantic={CORE}"]
        else:
            assert result.returncode != 0


@pytest.mark.skipif(BASH is None, reason="requires Bash for the actual release summary")
@pytest.mark.parametrize(
    ("server_owner", "semantic_owner", "server", "semantic", "success"),
    [
        (CORE, CORE, "success", "success", True),
        (SERVER, CORE, "skipped", "success", True),
        (CORE, SEMANTIC, "success", "skipped", True),
        (SERVER, SEMANTIC, "skipped", "skipped", True),
        (CORE, CORE, "skipped", "success", False),
        (CORE, SEMANTIC, "failure", "skipped", False),
        (SERVER, SEMANTIC, "skipped", "success", False),
        (SERVER, CORE, "failure", "success", False),
    ],
)
def test_summary_only_accepts_intentional_handoffs(server_owner, semantic_owner, server, semantic, success):
    step = _jobs()["publish"]["steps"][0]
    env = {**os.environ, **dict.fromkeys(step["env"], "success")}
    env.update(
        CORE_BACKFILL="false",
        SERVER_PUBLISHER=server_owner,
        SEMANTIC_PUBLISHER=semantic_owner,
        RESULT_SERVER_PYPI=server,
        RESULT_SEMANTIC_PYPI=semantic,
    )
    result = subprocess.run([BASH, "-eu"], input=step["run"].encode(), env=env, capture_output=True, check=False)
    assert (result.returncode == 0) is success, result.stderr
