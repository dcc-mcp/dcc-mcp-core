"""Tests for scripts/ci/check_adapter_core_requirement.py."""

from __future__ import annotations

import ast
import importlib.util
import json
from pathlib import Path
import sys

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "ci" / "check_adapter_core_requirement.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("check_adapter_core_requirement", str(SCRIPT))
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def test_script_is_python_37_syntax_compatible():
    source = SCRIPT.read_text(encoding="utf-8")
    if sys.version_info >= (3, 8):
        ast.parse(source, filename=str(SCRIPT), feature_version=(3, 7))
    else:
        ast.parse(source, filename=str(SCRIPT))


def test_repository_contract_and_catalog_pass(capsys):
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(ROOT / "dcc-mcp-catalog.yml"), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 0, payload["findings"]
    assert payload["catalog_entries_checked"] >= 1
    assert payload["findings"] == []


@pytest.mark.parametrize(
    "core_requirement, expected_code",
    [
        (">=0.20.0,<1.0.0", "upper_bound_too_wide"),
        (">=0.20.0", "missing_upper_bound"),
        ("<0.21.0", "missing_lower_bound"),
        (">=0.19.3rc1,<0.20.0", "unsupported_specifier"),
        (">=0.19.3-rc1,<0.20.0", "unsupported_specifier"),
        (">=0.21.0,<0.20.0", "inverted_range"),
    ],
)
def test_out_of_bounds_catalog_fixture_fails_closed(tmp_path, capsys, core_requirement, expected_code):
    catalog = tmp_path / "dcc-mcp-catalog.yml"
    catalog.write_text(
        'version: "1"\n'
        "entries:\n"
        '  - name: "dcc-mcp-fixture"\n'
        '    min_core_version: "0.20.0"\n'
        f'    core_requirement: "{core_requirement}"\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(catalog), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert payload["catalog_entries_checked"] == 1
    assert any(expected_code in item["code"] for item in payload["findings"]), payload["findings"]


def test_adapter_root_aligned_passes(tmp_path):
    adapter = tmp_path / "dcc-mcp-example"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-example"\ndependencies = [\n    "dcc-mcp-core>=0.20.14,<0.21.0",\n]\n',
        encoding="utf-8",
    )
    (adapter / "package.py").write_text(
        'name = "dcc_mcp_example"\nrequires = ["dcc_mcp_core-0.20.14..0.21.0"]\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter)])
    assert exit_code == 0


def test_adapter_root_drifted_environment_fails(tmp_path, capsys):
    adapter = tmp_path / "dcc-mcp-example"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-example"\ndependencies = [\n    "dcc-mcp-core>=0.20.14,<0.21.0",\n]\n',
        encoding="utf-8",
    )
    (adapter / "package.py").write_text(
        'name = "dcc_mcp_example"\nrequires = ["dcc_mcp_core-0"]\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "environment_wider" for item in payload["findings"]), payload["findings"]


def test_package_py_is_parsed_with_ast_only_and_never_executed(tmp_path, capsys):
    adapter = tmp_path / "dcc-mcp-dynamic"
    adapter.mkdir()
    marker = tmp_path / "executed.marker"
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-dynamic"\ndependencies = [\n    "dcc-mcp-core>=0.20.14,<0.21.0",\n]\n',
        encoding="utf-8",
    )
    (adapter / "package.py").write_text(
        "from pathlib import Path\n"
        f'Path(r"{marker}").write_text("boom", encoding="utf-8")\n'
        'requires = [f"dcc_mcp_core-0.20"]\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert not marker.exists()
    assert any(item["code"] == "unparseable_package_py" for item in payload["findings"]), payload["findings"]


def test_github_output_and_missing_contract_fail(tmp_path, capsys):
    gate = _load_script()
    exit_code = gate.main(["--root", str(tmp_path), "--skip-catalog", "--github"])
    output = capsys.readouterr().out
    assert exit_code == 1
    assert "::error::" in output
