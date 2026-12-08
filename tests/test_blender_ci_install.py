"""Keep PR and release Blender coverage on the same verified Linux archives."""

from pathlib import Path
import re

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[1]
ACTION = ROOT / ".github" / "actions" / "setup-blender-linux"


@pytest.mark.parametrize(("file", "job"), [("ci.yml", "dcc-blender"), ("dcc-integration.yml", "blender")])
def test_blender_jobs_use_the_pinned_archives(file, job):
    workflow = yaml.safe_load((ROOT / ".github" / "workflows" / file).read_text(encoding="utf-8"))
    config = workflow["jobs"][job]
    rows = config["strategy"]["matrix"]["include"]
    steps = config["steps"]
    installers = [step for step in steps if step.get("uses") == "./.github/actions/setup-blender-linux"]
    assert len(installers) == 1
    assert installers[0]["with"]["version"] == "${{ matrix.blender-version }}"
    versions = {row["blender-version"] for row in rows}
    assert len(versions) == len(rows)
    assert "2.83.20" in versions
    assert any(r["blender-version"].startswith("3.6.") and r.get("mcp-skills-preflight") for r in rows)
    assert any(
        "preflight_dcc_skills.py" in s.get("run", "") and s.get("if") == "matrix.mcp-skills-preflight" for s in steps
    )
    pins = {p.stem for p in (ACTION / "checksums").glob("*.sha256")}
    assert {row["blender-version"] for row in rows} == pins
    for version in pins:
        record = (ACTION / "checksums" / f"{version}.sha256").read_text(encoding="ascii").strip()
        assert re.fullmatch(rf"[a-f0-9]{{64}}  blender-{re.escape(version)}-linux-x64\.tar\.xz", record)
