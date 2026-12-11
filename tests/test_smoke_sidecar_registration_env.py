"""Regression tests for the Maya sidecar smoke script's host environment."""

from __future__ import annotations

import importlib.util
import os
from pathlib import Path

from conftest import REPO_ROOT

SMOKE = REPO_ROOT / "scripts" / "ci" / "smoke_maya_sidecar_registration.py"


def load_smoke():
    spec = importlib.util.spec_from_file_location("smoke_maya_sidecar_registration", SMOKE)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_host_env_anchors_relative_pythonpath_to_original_cwd(tmp_path):
    smoke = load_smoke()
    base = tmp_path / "repo"
    original = os.pathsep.join([str(tmp_path / "src"), "relative/pkg", ""])
    env = smoke._host_env({"PYTHONPATH": original, "OTHER": "kept"}, base)

    parts = env["PYTHONPATH"].split(os.pathsep)
    assert parts[0] == str(tmp_path / "src")
    assert parts[1] == str((base / "relative/pkg").resolve())
    assert parts[2] == str(base.resolve())
    assert env["OTHER"] == "kept"
    assert env["PYTHONPATH"] != original


def test_host_env_preserves_absolute_pythonpath_and_missing_value(tmp_path):
    smoke = load_smoke()
    absolute = str(tmp_path / "abs-src")
    env = smoke._host_env({"PYTHONPATH": absolute}, tmp_path / "repo")
    assert env["PYTHONPATH"] == absolute
    assert smoke._host_env({}, tmp_path / "repo") == {}
