"""Metadata projection tests for the extensionless Python 3.7 wheel."""

from __future__ import annotations

from pathlib import Path
from zipfile import ZipFile

import pytest
from scripts.build_py37_pure_wheel import ROOT
from scripts.build_py37_pure_wheel import _is_lite_payload_file
from scripts.build_py37_pure_wheel import _read_console_scripts
from scripts.build_py37_pure_wheel import _read_runtime_requirements
from scripts.build_py37_pure_wheel import _read_version
from scripts.build_py37_pure_wheel import _write_dist_info_licenses
from scripts.build_py37_pure_wheel import build_wheel


def test_lite_wheel_inherits_project_runtime_dependencies() -> None:
    requirements = _read_runtime_requirements()
    assert "dcc-mcp-server>=0.18.17,<1.0.0" in requirements
    assert not any(requirement.lower().startswith("typing-extensions") for requirement in requirements)


def test_lite_wheel_inherits_project_console_scripts() -> None:
    assert _read_console_scripts() == {
        "dcc-mcp-core": "dcc_mcp_core.__main__:main",
        "dcc-mcp-install-lifecycle": "dcc_mcp_core.install_lifecycle_cli:main",
        "dcc-mcp-ui-control-server": "dcc_mcp_core.ui_control_server:cli",
    }


def test_lite_wheel_excludes_native_build_residue(tmp_path: Path) -> None:
    package = tmp_path / "dcc_mcp_core"
    package.mkdir()
    source = package / "_typing.py"
    source.write_text("", encoding="utf-8")
    assert _is_lite_payload_file(source)
    for name in ("_core.cp312-win_amd64.pyd", "_core.pdb", "helper.dll", "helper.so", "helper.dylib"):
        residue = package / name
        residue.write_bytes(b"")
        assert not _is_lite_payload_file(residue)


def test_write_dist_info_licenses_bundles_license_and_notice(tmp_path: Path) -> None:
    archive_path = tmp_path / "sample.whl"
    dist_info = "dcc_mcp_core-0.0.0.dist-info"
    with ZipFile(str(archive_path), "w") as archive:
        _write_dist_info_licenses(archive, dist_info, root=ROOT)

    with ZipFile(str(archive_path), "r") as archive:
        assert archive.read(f"{dist_info}/licenses/LICENSE") == (ROOT / "LICENSE").read_bytes()
        assert archive.read(f"{dist_info}/licenses/NOTICE") == (ROOT / "NOTICE").read_bytes()


def test_write_dist_info_licenses_fails_closed_when_notice_missing(tmp_path: Path) -> None:
    (tmp_path / "LICENSE").write_text("MIT\n", encoding="utf-8")
    archive_path = tmp_path / "sample.whl"
    with ZipFile(str(archive_path), "w") as archive, pytest.raises(FileNotFoundError, match="NOTICE"):
        _write_dist_info_licenses(archive, "dcc_mcp_core-0.0.0.dist-info", root=tmp_path)


def test_build_wheel_includes_dist_info_licenses_and_record(tmp_path: Path) -> None:
    pytest.importorskip("wheel")
    wheel_path = build_wheel(out_dir=tmp_path)
    version = _read_version()
    dist_info = f"dcc_mcp_core-{version}.dist-info"

    with ZipFile(str(wheel_path), "r") as archive:
        license_member = f"{dist_info}/licenses/LICENSE"
        notice_member = f"{dist_info}/licenses/NOTICE"
        assert archive.read(license_member) == (ROOT / "LICENSE").read_bytes()
        assert archive.read(notice_member) == (ROOT / "NOTICE").read_bytes()
        record = archive.read(f"{dist_info}/RECORD").decode("utf-8")
        assert f"{license_member},sha256=" in record
        assert f"{notice_member},sha256=" in record
