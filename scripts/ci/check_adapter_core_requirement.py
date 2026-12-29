#!/usr/bin/env python3
"""Validate adapter core version bounds against the shared core-bounds contract.

Three independent, read-only checks backed by ``compatibility/core-bounds.json``
and ``dcc_mcp_core.deployment.core_bounds``:

1. **Contract check** (default)
   Verifies ``compatibility/core-bounds.json`` parses, matches the defaults in
   ``core_bounds``, and every ``reported_cases`` row reproduces its declared
   ``expected_codes``.

2. **Catalog check** (default ``dcc-mcp-catalog.yml``)
   Scans every catalog entry that declares ``core_requirement`` and evaluates it
   against the bounded version policy. Any out-of-bounds, missing-bound,
   inverted, or unsupported (including prerelease) specifier fails closed.

3. **Adapter checkout check** (``--adapter-root PATH``, repeatable)
   Compares ``[project].dependencies`` in ``pyproject.toml`` with the literal
   ``requires`` list/tuple in ``package.py``. ``package.py`` is parsed with
   :mod:`ast` only and is never imported or executed. Any unreadable or drifted
   requirement fails closed.

Exit codes: 0 = clean, 1 = validation or contract failure, 2 = usage error.

Stdlib only, Python 3.7+ compatible.
"""

from __future__ import annotations

import argparse
import ast
import importlib.util
import json
from pathlib import Path
import re
import sys
from typing import Any
from typing import Sequence

CONTRACT_RELATIVE_PATH = Path("compatibility") / "core-bounds.json"
CATALOG_RELATIVE_PATH = Path("dcc-mcp-catalog.yml")
CORE_BOUNDS_RELATIVE_PATH = Path("python") / "dcc_mcp_core" / "deployment" / "core_bounds.py"

_PACKAGE_PY_MAX_DEPTH = 3
_REQUIRES_DIST_RE = re.compile(r"""^\s*["']([A-Za-z0-9._\-]+)\s*(.*?)["']\s*,?\s*$""")
_ENTRY_NAME_RE = re.compile(r"""^\s{2}-\s+name:\s*(.+?)\s*$""")
_ENTRY_FIELD_RE = re.compile(r"""^\s{4}(core_requirement|min_core_version):\s*(.+?)\s*$""")
_TOP_LEVEL_KEY_RE = re.compile(r"""^[A-Za-z_][A-Za-z0-9_-]*:""")


class Finding:
    """One reported finding emitted by the gate."""

    def __init__(self, severity: str, scope: str, code: str, message: str) -> None:
        self.severity = severity
        self.scope = scope
        self.code = code
        self.message = message

    def as_dict(self) -> dict[str, str]:
        return {
            "severity": self.severity,
            "scope": self.scope,
            "code": self.code,
            "message": self.message,
        }

    def render(self, github: bool = False) -> str:
        text = f"{self.scope}: {self.message}"
        if github and self.severity in ("error", "warning"):
            return f"::{self.severity}::{text}"
        return f"{self.severity.upper()} {self.code}: {text}"


def repository_root() -> Path:
    """Return the repository root containing this script."""
    return Path(__file__).resolve().parents[2]


def _load_core_bounds(root: Path) -> Any:
    """Load ``core_bounds.py`` directly from the repository tree."""
    module_path = root / CORE_BOUNDS_RELATIVE_PATH
    if not module_path.is_file():
        raise FileNotFoundError(f"core_bounds module not found: {module_path}")
    spec = importlib.util.spec_from_file_location("_check_adapter_core_bounds", str(module_path))
    if spec is None or spec.loader is None:
        raise RuntimeError(f"unable to load module spec for {module_path}")
    module = importlib.util.module_from_spec(spec)
    # Python 3.7 dataclasses/NamedTuple forward refs resolve through sys.modules.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def _unquote_yaml_scalar(raw: str) -> str:
    """Strip inline comments and surrounding quotes from a simple YAML scalar."""
    text = raw.strip()
    if not text:
        return ""
    if text[0] in ("'", '"'):
        quote = text[0]
        end = text.find(quote, 1)
        if end != -1:
            return text[1:end]
        return text[1:].strip()
    return text.split("#", 1)[0].strip()


def parse_catalog_entries(catalog_path: Path) -> list[dict[str, str]]:
    """Parse entry names and core version fields from ``dcc-mcp-catalog.yml``."""
    entries: list[dict[str, str]] = []
    in_entries = False
    current: dict[str, str] | None = None

    for raw_line in catalog_path.read_text(encoding="utf-8").splitlines():
        stripped = raw_line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if _TOP_LEVEL_KEY_RE.match(raw_line):
            in_entries = stripped.startswith("entries:")
            if not in_entries and current is not None:
                entries.append(current)
                current = None
            continue
        if not in_entries:
            continue
        name_match = _ENTRY_NAME_RE.match(raw_line)
        if name_match is not None:
            if current is not None:
                entries.append(current)
            current = {"name": _unquote_yaml_scalar(name_match.group(1))}
            continue
        if current is None:
            continue
        field_match = _ENTRY_FIELD_RE.match(raw_line)
        if field_match is not None:
            current[field_match.group(1)] = _unquote_yaml_scalar(field_match.group(2))

    if current is not None:
        entries.append(current)
    return entries


def check_contract(contract_path: Path, core_bounds: Any) -> tuple[dict[str, Any] | None, list[Finding]]:
    """Validate ``compatibility/core-bounds.json`` against ``core_bounds``."""
    findings: list[Finding] = []
    try:
        contract = json.loads(contract_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        findings.append(Finding("error", str(contract_path), "invalid_contract", f"failed to load contract: {exc}"))
        return None, findings

    if not isinstance(contract, dict):
        findings.append(Finding("error", str(contract_path), "invalid_contract", "contract root must be a JSON object"))
        return None, findings

    if contract.get("distribution") != core_bounds.CORE_DISTRIBUTION:
        findings.append(
            Finding(
                "error",
                "core-bounds.json",
                "contract_mismatch",
                "distribution '{}' != '{}'".format(contract.get("distribution"), core_bounds.CORE_DISTRIBUTION),
            )
        )
    if contract.get("import_name") != core_bounds.CORE_IMPORT_NAME:
        findings.append(
            Finding(
                "error",
                "core-bounds.json",
                "contract_mismatch",
                "import_name '{}' != '{}'".format(contract.get("import_name"), core_bounds.CORE_IMPORT_NAME),
            )
        )

    policy = contract.get("adapter_requirement_policy")
    if not isinstance(policy, dict):
        findings.append(
            Finding("error", "core-bounds.json", "invalid_contract", "missing adapter_requirement_policy object")
        )
        return contract, findings

    for key, expected in (
        ("require_lower_bound", core_bounds.REQUIRE_LOWER_BOUND),
        ("require_upper_bound", core_bounds.REQUIRE_UPPER_BOUND),
        ("max_minor_lines", core_bounds.MAX_MINOR_LINES),
    ):
        if policy.get(key) != expected:
            findings.append(
                Finding(
                    "error",
                    "core-bounds.json",
                    "policy_mismatch",
                    f"{key} '{policy.get(key)}' != '{expected}'",
                )
            )

    cases = contract.get("reported_cases")
    if not isinstance(cases, list) or not cases:
        findings.append(
            Finding("error", "core-bounds.json", "invalid_contract", "reported_cases must be a non-empty list")
        )
        return contract, findings

    require_lower = bool(policy.get("require_lower_bound", core_bounds.REQUIRE_LOWER_BOUND))
    require_upper = bool(policy.get("require_upper_bound", core_bounds.REQUIRE_UPPER_BOUND))
    max_minor = int(policy.get("max_minor_lines", core_bounds.MAX_MINOR_LINES))

    for case in cases:
        adapter = str(case.get("adapter", "<unknown>"))
        version = str(case.get("adapter_version", "<unknown>"))
        expected_map = case.get("expected_codes") or {}
        for field in ("packaging_requirement", "package_environment_request"):
            declaration = str(case.get(field, ""))
            expected_codes = list(expected_map.get(field, []))
            report = core_bounds.evaluate(
                declaration,
                require_lower_bound=require_lower,
                require_upper_bound=require_upper,
                max_minor_lines=max_minor,
            )
            actual_codes = list(report["codes"])
            if actual_codes != expected_codes:
                findings.append(
                    Finding(
                        "error",
                        f"{adapter}-{version}",
                        "reported_case_drift",
                        f"{field} '{declaration}': expected {expected_codes}, got {actual_codes}",
                    )
                )

    return contract, findings


def check_catalog(catalog_path: Path, core_bounds: Any, policy: dict[str, Any]) -> tuple[int, list[Finding]]:
    """Validate every ``core_requirement`` entry in *catalog_path*."""
    findings: list[Finding] = []
    if not catalog_path.is_file():
        findings.append(Finding("error", str(catalog_path), "missing_catalog", "catalog file does not exist"))
        return 0, findings

    try:
        entries = parse_catalog_entries(catalog_path)
    except OSError as exc:
        findings.append(Finding("error", str(catalog_path), "unreadable_catalog", str(exc)))
        return 0, findings

    require_lower = bool(policy.get("require_lower_bound", core_bounds.REQUIRE_LOWER_BOUND))
    require_upper = bool(policy.get("require_upper_bound", core_bounds.REQUIRE_UPPER_BOUND))
    max_minor = int(policy.get("max_minor_lines", core_bounds.MAX_MINOR_LINES))

    checked = 0
    for entry in entries:
        name = entry.get("name", "<unknown>")
        requirement = entry.get("core_requirement")
        if requirement is None:
            continue
        checked += 1
        report = core_bounds.evaluate(
            requirement,
            require_lower_bound=require_lower,
            require_upper_bound=require_upper,
            max_minor_lines=max_minor,
        )
        if not report["ok"]:
            codes = ",".join(str(code) for code in report["codes"])
            findings.append(
                Finding(
                    "error",
                    f"catalog:{name}",
                    codes or "invalid_core_requirement",
                    report["message"],
                )
            )
    return checked, findings


def _project_dependencies(pyproject: Path) -> list[str]:
    """Return ``[project].dependencies`` entries of *pyproject*."""
    tomllib: Any = None
    try:
        import tomllib as _tomllib  # type: ignore[import-not-found]

        tomllib = _tomllib
    except ModuleNotFoundError:  # pragma: no cover - Python < 3.11
        try:
            import tomli as _tomli  # type: ignore[import-not-found,no-redef]

            tomllib = _tomli
        except ImportError:
            return _project_dependencies_from_text(pyproject)
    try:
        document = tomllib.loads(pyproject.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return _project_dependencies_from_text(pyproject)
    project = document.get("project") or {}
    dependencies = project.get("dependencies")
    if not isinstance(dependencies, list):
        return []
    return [str(entry) for entry in dependencies]


def _project_dependencies_from_text(pyproject: Path) -> list[str]:
    """Return ``[project].dependencies`` entries without a TOML parser."""
    try:
        lines = pyproject.read_text(encoding="utf-8").splitlines()
    except OSError:
        return []
    entries: list[str] = []
    in_project = False
    in_dependencies = False
    for raw in lines:
        line = raw.strip()
        if line.startswith("[") and line.endswith("]"):
            in_project = line == "[project]"
            in_dependencies = False
            continue
        if not in_project:
            continue
        if in_dependencies:
            if line.startswith("]"):
                in_dependencies = False
                continue
            match = _REQUIRES_DIST_RE.match(line)
            if match is not None:
                entries.append(f"{match.group(1)} {match.group(2)}".strip())
            continue
        if re.match(r"^dependencies\s*=\s*\[", line):
            in_dependencies = True
            if line.endswith("]"):
                in_dependencies = False
    return entries


def _ast_string_value(node: ast.AST) -> str | None:
    """Return string value from a literal AST node (Python 3.7+ compatible)."""
    if sys.version_info < (3, 8):  # pragma: no cover - Python 3.7 lane
        if isinstance(node, ast.Str):
            return str(node.s)
        return None
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def _package_py_requires(package_py: Path) -> list[str] | None:
    """Return literal ``requires`` strings from ``package.py`` using ``ast`` only."""
    try:
        tree = ast.parse(package_py.read_text(encoding="utf-8"), filename=str(package_py))
    except (OSError, SyntaxError):
        return None
    for node in tree.body:
        if not isinstance(node, ast.Assign):
            continue
        targets = [target for target in node.targets if isinstance(target, ast.Name)]
        if not any(target.id == "requires" for target in targets):
            continue
        value = node.value
        if not isinstance(value, (ast.List, ast.Tuple)):
            return None
        entries: list[str] = []
        for element in value.elts:
            text = _ast_string_value(element)
            if text is None:
                return None
            entries.append(text)
        return entries
    return None


def _find_package_py(root: Path) -> Path | None:
    """Return the shallowest ``package.py`` under *root*, if any."""
    candidates = sorted(
        path for path in root.rglob("package.py") if len(path.relative_to(root).parts) <= _PACKAGE_PY_MAX_DEPTH
    )
    return candidates[0] if candidates else None


def _core_requirement_from_dependencies(dependencies: Sequence[str], core_names: set[str]) -> str | None:
    for entry in dependencies:
        name = re.split(r"[\s\[<>=!~;]", entry.strip(), maxsplit=1)[0].strip()
        if name.replace("-", "_").lower() in core_names:
            return entry.strip()
    return None


def _core_requirement_from_package(requires: Sequence[str], core_names: set[str]) -> str | None:
    for entry in requires:
        name = entry.split("-", 1)[0].strip()
        if name.replace("-", "_").lower() in core_names:
            return entry.strip()
    return None


def check_adapter_root(root: Path, core_bounds: Any, policy: dict[str, Any]) -> list[Finding]:
    """Compare an adapter checkout's ``pyproject.toml`` and ``package.py`` declarations."""
    distribution = core_bounds.CORE_DISTRIBUTION
    import_name = core_bounds.CORE_IMPORT_NAME
    core_names = {distribution.replace("-", "_").lower(), import_name.replace("-", "_").lower()}

    scope = root.name or str(root)
    pyproject = root / "pyproject.toml"
    if not pyproject.is_file():
        return [Finding("error", scope, "missing_pyproject", "no pyproject.toml to read a declared requirement from")]

    dependencies = _project_dependencies(pyproject)
    declared_text = _core_requirement_from_dependencies(dependencies, core_names)
    if declared_text is None:
        return [
            Finding(
                "error",
                scope,
                "missing_declared_requirement",
                f"{pyproject.name} declares no {distribution} requirement in [project].dependencies",
            )
        ]

    require_lower = bool(policy.get("require_lower_bound", core_bounds.REQUIRE_LOWER_BOUND))
    require_upper = bool(policy.get("require_upper_bound", core_bounds.REQUIRE_UPPER_BOUND))
    max_minor = int(policy.get("max_minor_lines", core_bounds.MAX_MINOR_LINES))

    findings: list[Finding] = []
    declared_report = core_bounds.evaluate(
        declared_text,
        require_lower_bound=require_lower,
        require_upper_bound=require_upper,
        max_minor_lines=max_minor,
    )
    if not declared_report["ok"]:
        codes = ",".join(str(code) for code in declared_report["codes"])
        findings.append(Finding("error", scope, codes or "invalid_declared_requirement", declared_report["message"]))

    package_py = _find_package_py(root)
    if package_py is None:
        return findings

    requires = _package_py_requires(package_py)
    if requires is None:
        findings.append(
            Finding(
                "error",
                scope,
                "unparseable_package_py",
                f"{package_py.name} has no literal 'requires' list to read a package-environment requirement from",
            )
        )
        return findings

    observed_text = _core_requirement_from_package(requires, core_names)
    if observed_text is None:
        findings.append(
            Finding(
                "error",
                scope,
                "missing_package_environment_requirement",
                f"{package_py.name} does not require {import_name}",
            )
        )
        return findings

    comparison = core_bounds.compare_declarations(declared_text, observed_text)
    if not comparison["ok"]:
        expected = core_bounds.to_package_environment(declared_text)
        hint = f" Expected '{expected}'." if expected else ""
        findings.append(
            Finding(
                "error",
                scope,
                str(comparison["drift"]),
                f"{pyproject.name} declares '{declared_text}', but {package_py.name} declares '{observed_text}'.{hint}",
            )
        )
    return findings


def build_parser() -> argparse.ArgumentParser:
    """Build the command-line argument parser."""
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument(
        "--root",
        type=Path,
        default=None,
        help="Repository root containing compatibility/core-bounds.json and core_bounds.py.",
    )
    parser.add_argument(
        "--catalog",
        type=Path,
        default=None,
        help="Path to dcc-mcp-catalog.yml (defaults to <root>/dcc-mcp-catalog.yml).",
    )
    parser.add_argument(
        "--skip-catalog",
        action="store_true",
        help="Skip catalog validation.",
    )
    parser.add_argument(
        "--adapter-root",
        action="append",
        default=[],
        type=Path,
        help="Adapter checkout to compare pyproject.toml against package.py (repeatable).",
    )
    parser.add_argument("--github", action="store_true", help="Emit GitHub workflow annotations.")
    parser.add_argument("--json", action="store_true", help="Emit findings as JSON.")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    """Run the core-bounds check and return the process exit code."""
    args = build_parser().parse_args(argv)
    repo_root = args.root or repository_root()
    core_bounds_root = repo_root if (repo_root / CORE_BOUNDS_RELATIVE_PATH).is_file() else repository_root()

    try:
        core_bounds = _load_core_bounds(core_bounds_root)
    except (OSError, RuntimeError) as exc:
        print(f"core-bounds check failed to load module: {exc}", file=sys.stderr)
        return 2

    contract_path = repo_root / CONTRACT_RELATIVE_PATH
    contract, findings = check_contract(contract_path, core_bounds)
    policy: dict[str, Any] = {}
    if isinstance(contract, dict) and isinstance(contract.get("adapter_requirement_policy"), dict):
        policy = contract["adapter_requirement_policy"]

    catalog_path = args.catalog if args.catalog is not None else (repo_root / CATALOG_RELATIVE_PATH)
    catalog_checked = 0
    if not args.skip_catalog:
        catalog_checked, catalog_findings = check_catalog(catalog_path, core_bounds, policy)
        findings.extend(catalog_findings)

    for adapter_root in args.adapter_root:
        if not adapter_root.is_dir():
            findings.append(Finding("error", str(adapter_root), "missing_root", "not a directory"))
            continue
        findings.extend(check_adapter_root(adapter_root, core_bounds, policy))

    if args.json:
        print(
            json.dumps(
                {
                    "contract": str(contract_path),
                    "catalog": None if args.skip_catalog else str(catalog_path),
                    "catalog_entries_checked": catalog_checked,
                    "findings": [finding.as_dict() for finding in findings],
                },
                indent=2,
            )
        )
    else:
        for finding in findings:
            print(finding.render(github=args.github))
        errors = sum(1 for finding in findings if finding.severity == "error")
        print(f"core-bounds check: {catalog_checked} catalog requirement(s) checked, {errors} error(s)")

    return 1 if any(finding.severity == "error" for finding in findings) else 0


if __name__ == "__main__":
    raise SystemExit(main())
