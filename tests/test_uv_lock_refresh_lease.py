"""Exercise the release branch lease against an actual concurrent Git push."""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import textwrap

import pytest

WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/uv-lock-refresh.yml"


def git(cwd, *args):
    return subprocess.run(
        ["git", *args], cwd=cwd, check=True, capture_output=True, text=True, timeout=30
    ).stdout.strip()


@pytest.mark.parametrize("concurrent", [False, True])
def test_release_refresh_push_uses_fetched_head_as_lease(tmp_path, concurrent):
    bash = shutil.which("bash")
    if os.name == "nt":
        bash = str(Path(shutil.which("git")).parent.parent / "bin" / "bash.exe")
    if not bash or not Path(bash).exists():
        pytest.skip("Git Bash is required to execute the workflow push block")

    remote = tmp_path / "remote.git"
    git(tmp_path, "init", "--bare", str(remote))
    seed = tmp_path / "seed"
    git(tmp_path, "clone", str(remote), str(seed))
    for key, value in (("user.name", "Test"), ("user.email", "test@example.invalid")):
        git(seed, "config", key, value)
    (seed / "lock").write_text("initial", encoding="utf-8")
    git(seed, "add", "lock")
    git(seed, "commit", "-m", "initial")
    git(seed, "push", "origin", "HEAD:refs/heads/main")

    producer = tmp_path / "producer"
    git(tmp_path, "clone", "--branch", "main", str(remote), str(producer))
    for key, value in (("user.name", "Test"), ("user.email", "test@example.invalid")):
        git(producer, "config", key, value)
    git(producer, "fetch", "origin", "refs/heads/main")
    fetched_sha = git(producer, "rev-parse", "FETCH_HEAD")
    (producer / "lock").write_text("refreshed", encoding="utf-8")
    git(producer, "commit", "-am", "refresh")
    expected = git(producer, "rev-parse", "HEAD")

    if concurrent:
        (seed / "release").write_text("new release", encoding="utf-8")
        git(seed, "add", "release")
        git(seed, "commit", "-m", "concurrent release")
        expected = git(seed, "rev-parse", "HEAD")
        git(seed, "push", "origin", "HEAD:refs/heads/main")

    workflow = WORKFLOW.read_text(encoding="utf-8")
    release_step = workflow.split("      - name: Move the pins on the pending release pull request", 1)[1]
    assert 'fetched_sha="$(git rev-parse FETCH_HEAD)"' in release_step
    start = release_step.index('          lease=("--force-with-lease=refs/heads/${head_ref}:${fetched_sha}")')
    end = release_step.index("\n\n      - name: Report a failed refresh", start)
    push_script = "set -euo pipefail\n" + textwrap.dedent(release_step[start:end])
    result = subprocess.run(
        [bash, "-c", push_script],
        cwd=producer,
        capture_output=True,
        text=True,
        timeout=30,
        env={**os.environ, "head_ref": "main", "fetched_sha": fetched_sha, "GH_TOKEN": "unused"},
    )
    assert (result.returncode != 0) == concurrent, result.stderr
    assert git(tmp_path, "--git-dir", str(remote), "rev-parse", "refs/heads/main") == expected
