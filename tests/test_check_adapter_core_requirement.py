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


@pytest.mark.parametrize(
    "catalog_text",
    [
        # Entry begins with core_requirement instead of name.
        'version: "1"\nentries:\n  - core_requirement: ">=0.20.0"\n    name: "dcc-mcp-first-field"\n',
        # Zero-indented YAML sequence under entries.
        'version: "1"\nentries:\n- name: "dcc-mcp-zero-indent"\n  core_requirement: ">=0.20.0,<1.0.0"\n',
    ],
)
def test_catalog_yaml_non_canonical_layouts_are_checked(tmp_path, capsys, catalog_text):
    catalog = tmp_path / "dcc-mcp-catalog.yml"
    catalog.write_text(catalog_text, encoding="utf-8")
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(catalog), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert payload["catalog_entries_checked"] == 1
    assert any(item["code"] in ("missing_upper_bound", "upper_bound_too_wide") for item in payload["findings"]), (
        payload["findings"]
    )


def test_catalog_missing_entries_or_pyyaml_fails_closed(tmp_path, capsys, monkeypatch):
    catalog = tmp_path / "dcc-mcp-catalog.yml"
    catalog.write_text('version: "1"\nitems: []\n', encoding="utf-8")
    gate = _load_script()

    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(catalog), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "unreadable_catalog" for item in payload["findings"]), payload["findings"]

    monkeypatch.setattr(gate, "yaml", None)
    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(catalog), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "unreadable_catalog" and "PyYAML" in item["message"] for item in payload["findings"])


def test_corrupt_pyproject_fails_closed(tmp_path, capsys):
    adapter = tmp_path / "dcc-mcp-corrupt"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        "[project]\n"
        'name = "dcc-mcp-corrupt"\n'
        'dependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n'
        'dependencies = ["dcc-mcp-core>=0.20.14"]\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "invalid_pyproject" for item in payload["findings"]), payload["findings"]


def test_find_package_py_prefers_root_over_subdirectory(tmp_path, capsys):
    adapter = tmp_path / "dcc-mcp-depth"
    examples = adapter / "examples"
    examples.mkdir(parents=True)
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-depth"\ndependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n',
        encoding="utf-8",
    )
    # Lexicographically earlier subdir package.py is aligned, but root drifted.
    (examples / "package.py").write_text('requires = ["dcc_mcp_core-0.20.14..0.21.0"]\n', encoding="utf-8")
    (adapter / "package.py").write_text('requires = ["dcc_mcp_core-0"]\n', encoding="utf-8")

    gate = _load_script()
    assert gate._find_package_py(adapter) == adapter / "package.py"
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "environment_wider" for item in payload["findings"]), payload["findings"]


def test_malformed_contract_emits_structured_json_findings(tmp_path, capsys):
    compat = tmp_path / "compatibility"
    compat.mkdir()
    (compat / "core-bounds.json").write_text(
        json.dumps(
            {
                "distribution": "dcc-mcp-core",
                "import_name": "dcc_mcp_core",
                "adapter_requirement_policy": {
                    "require_lower_bound": True,
                    "require_upper_bound": "yes",
                    "max_minor_lines": None,
                },
                "reported_cases": [
                    "not-an-object",
                    {
                        "adapter": "dcc-mcp-bad",
                        "adapter_version": "0.1.0",
                        "packaging_requirement": ">=0.20.14,<0.21.0",
                        "package_environment_request": "dcc_mcp_core-0",
                        "expected_codes": ["not-a-dict"],
                    },
                    {
                        "adapter": "dcc-mcp-bad-item",
                        "adapter_version": "0.1.0",
                        "packaging_requirement": ">=0.20.14,<0.21.0",
                        "package_environment_request": "dcc_mcp_core-0",
                        "expected_codes": {"packaging_requirement": [5]},
                    },
                ],
            }
        ),
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(tmp_path), "--skip-catalog", "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    codes = {item["code"] for item in payload["findings"]}
    assert "policy_mismatch" in codes
    assert "invalid_contract" in codes


def test_single_line_dependencies_text_fallback(tmp_path):
    pyproject = tmp_path / "pyproject.toml"
    pyproject.write_text(
        '[project]\nname = "dcc-mcp-inline"\ndependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"] # inline comment\n',
        encoding="utf-8",
    )
    gate = _load_script()
    assert gate._project_dependencies_from_text(pyproject) == ["dcc-mcp-core>=0.20.14,<0.21.0"]


def test_duplicate_yaml_keys_fail_closed(tmp_path, capsys):
    catalog = tmp_path / "dcc-mcp-catalog.yml"
    catalog.write_text(
        'version: "1"\nentries:\n  - name: "dcc-mcp-adapter"\n    core_requirement: ">=0.20.0"\nentries: []\n',
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--catalog", str(catalog), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(
        item["code"] == "unreadable_catalog" and "duplicate key" in item["message"] for item in payload["findings"]
    )


def test_text_fallback_rejects_duplicate_inline_dependencies(tmp_path):
    pyproject = tmp_path / "pyproject.toml"
    pyproject.write_text(
        "[project]\n"
        'dependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n'
        'dependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n',
        encoding="utf-8",
    )
    gate = _load_script()
    with pytest.raises(ValueError, match="duplicate"):
        gate._project_dependencies_from_text(pyproject)


def test_text_fallback_keeps_opening_line_multiline_dependency(tmp_path):
    pyproject = tmp_path / "pyproject.toml"
    pyproject.write_text(
        "[project]\n"
        'dependencies = ["dcc-mcp-core",\n'
        "    \"dcc-mcp-core>=0.20.14,<0.21.0; python_version < '3.11'\",\n"
        "]\n",
        encoding="utf-8",
    )
    gate = _load_script()
    deps = gate._project_dependencies_from_text(pyproject)
    assert "dcc-mcp-core" in deps
    assert any(">=0.20.14,<0.21.0" in item for item in deps), deps


@pytest.mark.parametrize(
    "package_source",
    [
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nrequires = ["dcc_mcp_core-0"]\n',
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nrequires.append("dcc_mcp_core-0")\n',
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nrequires += ["dcc_mcp_core-0"]\n',
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nif True:\n    requires = ["dcc_mcp_core-0"]\n',
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nrequires[0] = "dcc_mcp_core-0"\n',
        'requires = ["dcc_mcp_core-0.20.14..0.21.0"]\nalias = requires\nalias.append("dcc_mcp_core-0")\n',
    ],
)
def test_package_py_multiple_or_dynamic_requires_fail_closed(tmp_path, capsys, package_source):
    adapter = tmp_path / "dcc-mcp-reassign"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-reassign"\ndependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n',
        encoding="utf-8",
    )
    (adapter / "package.py").write_text(package_source, encoding="utf-8")
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "unparseable_package_py" for item in payload["findings"]), payload["findings"]


def test_multiple_conditional_core_dependencies_all_checked(tmp_path, capsys):
    adapter = tmp_path / "dcc-mcp-conditional"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        "[project]\n"
        'name = "dcc-mcp-conditional"\n'
        "dependencies = [\n"
        "    \"dcc-mcp-core>=0.20.14,<0.21.0; python_version < '3.11'\",\n"
        "    \"dcc-mcp-core>=0.20.14; python_version >= '3.11'\",\n"
        "]\n",
        encoding="utf-8",
    )
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == 1
    assert any(item["code"] == "missing_upper_bound" for item in payload["findings"]), payload["findings"]


@pytest.mark.parametrize(
    "request_token, expected_exit, expected_code",
    [
        ("dcc-mcp-core-0.20.14..0.21.0", 0, None),
        ("dcc-mcp-core-0", 1, "environment_wider"),
    ],
)
def test_hyphenated_package_environment_request_recognized(
    tmp_path, capsys, request_token, expected_exit, expected_code
):
    adapter = tmp_path / "dcc-mcp-hyphen"
    adapter.mkdir()
    (adapter / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-hyphen"\ndependencies = ["dcc-mcp-core>=0.20.14,<0.21.0"]\n',
        encoding="utf-8",
    )
    (adapter / "package.py").write_text(f'requires = ["{request_token}"]\n', encoding="utf-8")
    gate = _load_script()
    exit_code = gate.main(["--root", str(ROOT), "--skip-catalog", "--adapter-root", str(adapter), "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert exit_code == expected_exit, payload["findings"]
    if expected_code is not None:
        assert any(item["code"] == expected_code for item in payload["findings"]), payload["findings"]
