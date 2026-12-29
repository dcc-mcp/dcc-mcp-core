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
   requirement fails closed. Pure-pip adapters may omit a Rez ``package.py``;
   in that case only ``pyproject.toml`` bounds are checked.

Exit codes: 0 = clean, 1 = validation or contract failure, 2 = usage error.

Python 3.7+ compatible. Requires PyYAML to parse catalog YAML files.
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

try:
    import yaml
except ImportError:  # pragma: no cover - verified by unit test
    yaml = None  # type: ignore[assignment]

CONTRACT_RELATIVE_PATH = Path("compatibility") / "core-bounds.json"
CATALOG_RELATIVE_PATH = Path("dcc-mcp-catalog.yml")
CORE_BOUNDS_RELATIVE_PATH = Path("python") / "dcc_mcp_core" / "deployment" / "core_bounds.py"

_PACKAGE_PY_MAX_DEPTH = 3
_REQUIRES_DIST_RE = re.compile(r"""^\s*["']([A-Za-z0-9._\-]+)\s*(.*?)["']\s*,?\s*$""")
# Mirrors ``core_bounds._REQUEST_SUFFIX`` so hyphenated package names such as
# ``dcc-mcp-core-0.20.14..0.21.0`` keep their full name before matching.
_REQUEST_SUFFIX = re.compile(r"-\d[\d.]*(?:\.\.\d[\d.]*)?$")
_MUTATING_LIST_METHODS = frozenset({"append", "clear", "extend", "insert", "pop", "remove", "reverse", "sort"})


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


def _load_yaml_unique_keys(text: str) -> Any:
    """Parse YAML while rejecting duplicate mapping keys at any nesting level."""

    class _UniqueKeySafeLoader(yaml.SafeLoader):  # type: ignore[name-defined,misc]
        pass

    def _construct_mapping(loader: Any, node: Any, deep: bool = False) -> dict[Any, Any]:
        mapping: dict[Any, Any] = {}
        for key_node, value_node in node.value:
            key = loader.construct_object(key_node, deep=deep)
            if key in mapping:
                raise yaml.constructor.ConstructorError(
                    "while constructing a mapping",
                    node.start_mark,
                    f"found duplicate key {key!r}",
                    key_node.start_mark,
                )
            mapping[key] = loader.construct_object(value_node, deep=deep)
        return mapping

    _UniqueKeySafeLoader.add_constructor(
        yaml.resolver.BaseResolver.DEFAULT_MAPPING_TAG,
        _construct_mapping,
    )
    return yaml.load(text, Loader=_UniqueKeySafeLoader)


def parse_catalog_entries(catalog_path: Path) -> list[dict[str, Any]]:
    """Parse catalog entries from ``dcc-mcp-catalog.yml`` using PyYAML."""
    if yaml is None:
        raise RuntimeError("PyYAML is required to parse catalog YAML; install it with `python -m pip install pyyaml`")
    data = _load_yaml_unique_keys(catalog_path.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError("catalog root must be a YAML mapping")
    raw_entries = data.get("entries")
    if not isinstance(raw_entries, list):
        raise ValueError("catalog must define an 'entries' list")
    entries: list[dict[str, Any]] = []
    for index, item in enumerate(raw_entries):
        if not isinstance(item, dict):
            raise ValueError(f"catalog entry at index {index} must be a YAML mapping")
        entries.append(item)
    return entries


def _is_strict_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _resolve_policy_values(
    policy: dict[str, Any],
    core_bounds: Any,
    *,
    scope: str | None = None,
) -> tuple[bool, bool, int, list[Finding]]:
    """Extract validated policy values, falling back to ``core_bounds`` defaults on error."""
    findings: list[Finding] = []
    raw_lower = policy.get("require_lower_bound", core_bounds.REQUIRE_LOWER_BOUND)
    if isinstance(raw_lower, bool):
        require_lower = raw_lower
    else:
        require_lower = bool(core_bounds.REQUIRE_LOWER_BOUND)
        if scope is not None:
            findings.append(
                Finding(
                    "error",
                    scope,
                    "invalid_contract",
                    f"require_lower_bound must be a boolean, got {type(raw_lower).__name__}",
                )
            )

    raw_upper = policy.get("require_upper_bound", core_bounds.REQUIRE_UPPER_BOUND)
    if isinstance(raw_upper, bool):
        require_upper = raw_upper
    else:
        require_upper = bool(core_bounds.REQUIRE_UPPER_BOUND)
        if scope is not None:
            findings.append(
                Finding(
                    "error",
                    scope,
                    "invalid_contract",
                    f"require_upper_bound must be a boolean, got {type(raw_upper).__name__}",
                )
            )

    raw_max_minor = policy.get("max_minor_lines", core_bounds.MAX_MINOR_LINES)
    if _is_strict_int(raw_max_minor) and raw_max_minor >= 1:
        max_minor = int(raw_max_minor)
    else:
        max_minor = int(core_bounds.MAX_MINOR_LINES)
        if scope is not None:
            findings.append(
                Finding(
                    "error",
                    scope,
                    "invalid_contract",
                    f"max_minor_lines must be a positive integer, got {raw_max_minor!r}",
                )
            )

    return require_lower, require_upper, max_minor, findings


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

    require_lower, require_upper, max_minor, policy_findings = _resolve_policy_values(
        policy, core_bounds, scope="core-bounds.json"
    )
    findings.extend(policy_findings)

    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            findings.append(
                Finding(
                    "error",
                    "core-bounds.json",
                    "invalid_contract",
                    f"reported_cases[{index}] must be a JSON object",
                )
            )
            continue
        adapter = str(case.get("adapter", "<unknown>"))
        version = str(case.get("adapter_version", "<unknown>"))
        case_scope = f"{adapter}-{version}"
        expected_map = case.get("expected_codes")
        if expected_map is None:
            expected_map = {}
        elif not isinstance(expected_map, dict):
            findings.append(
                Finding(
                    "error",
                    case_scope,
                    "invalid_contract",
                    "expected_codes must be a JSON object",
                )
            )
            continue
        for field in ("packaging_requirement", "package_environment_request"):
            raw_declaration = case.get(field, "")
            if not isinstance(raw_declaration, str):
                findings.append(
                    Finding(
                        "error",
                        case_scope,
                        "invalid_contract",
                        f"{field} must be a string",
                    )
                )
                continue
            raw_expected_codes = expected_map.get(field, [])
            if not isinstance(raw_expected_codes, list) or any(
                not isinstance(item, str) for item in raw_expected_codes
            ):
                findings.append(
                    Finding(
                        "error",
                        case_scope,
                        "invalid_contract",
                        f"expected_codes.{field} must be a list of strings",
                    )
                )
                continue
            expected_codes = list(raw_expected_codes)
            report = core_bounds.evaluate(
                raw_declaration,
                require_lower_bound=require_lower,
                require_upper_bound=require_upper,
                max_minor_lines=max_minor,
            )
            actual_codes = list(report["codes"])
            if actual_codes != expected_codes:
                findings.append(
                    Finding(
                        "error",
                        case_scope,
                        "reported_case_drift",
                        f"{field} '{raw_declaration}': expected {expected_codes}, got {actual_codes}",
                    )
                )

    return contract, findings


def check_catalog(catalog_path: Path, core_bounds: Any, policy: dict[str, Any]) -> tuple[int, list[Finding]]:
    """Validate every ``core_requirement`` entry in *catalog_path*."""
    findings: list[Finding] = []
    if not catalog_path.is_file():
        findings.append(Finding("error", str(catalog_path), "missing_catalog", "catalog file does not exist"))
        return 0, findings

    yaml_errors: tuple[type[BaseException], ...] = (OSError, ValueError, RuntimeError)
    if yaml is not None:
        yaml_errors = (*yaml_errors, yaml.YAMLError)
    try:
        entries = parse_catalog_entries(catalog_path)
    except yaml_errors as exc:
        findings.append(Finding("error", str(catalog_path), "unreadable_catalog", str(exc)))
        return 0, findings

    require_lower, require_upper, max_minor, _ = _resolve_policy_values(policy, core_bounds)

    checked = 0
    for entry in entries:
        name = str(entry.get("name", "<unknown>"))
        if "core_requirement" not in entry:
            continue
        checked += 1
        requirement = entry["core_requirement"]
        if not isinstance(requirement, str):
            findings.append(
                Finding(
                    "error",
                    f"catalog:{name}",
                    "invalid_core_requirement",
                    f"core_requirement must be a string, got {type(requirement).__name__}",
                )
            )
            continue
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
    """Return ``[project].dependencies`` entries of *pyproject*.

    Falls back to text scanning only when no TOML parser is installed. Once a
    TOML parser is available, parse errors fail closed by raising ``ValueError``.
    """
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
        raw_text = pyproject.read_text(encoding="utf-8")
    except OSError as exc:
        raise ValueError(f"failed to read {pyproject.name}: {exc}") from exc
    try:
        document = tomllib.loads(raw_text)
    except ValueError as exc:
        raise ValueError(f"failed to parse {pyproject.name}: {exc}") from exc
    if not isinstance(document, dict):
        raise ValueError(f"{pyproject.name} root must be a table")
    project = document.get("project")
    if project is None:
        return []
    if not isinstance(project, dict):
        raise ValueError(f"{pyproject.name} [project] must be a table")
    dependencies = project.get("dependencies")
    if dependencies is None:
        return []
    if not isinstance(dependencies, list):
        raise ValueError(f"{pyproject.name} [project].dependencies must be a list")
    if any(not isinstance(entry, str) for entry in dependencies):
        raise ValueError(f"{pyproject.name} [project].dependencies entries must be strings")
    return list(dependencies)


def _extract_inline_toml_list(text: str) -> str | None:
    """Return the ``[...]`` slice starting at index 0 if closed on this line."""
    quote: str | None = None
    escaped = False
    for index, ch in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif ch == "\\" and quote == '"':
                escaped = True
            elif ch == quote:
                quote = None
            continue
        if ch in ('"', "'"):
            quote = ch
        elif ch == "]":
            return text[: index + 1]
    return None


def _split_toml_array_items(text: str) -> list[str]:
    """Split a TOML array slice on top-level commas outside quotes and comments."""
    items: list[str] = []
    start = 0
    quote: str | None = None
    escaped = False
    for index, ch in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif ch == "\\" and quote == '"':
                escaped = True
            elif ch == quote:
                quote = None
            continue
        if ch in ('"', "'"):
            quote = ch
        elif ch == "#":
            tail = text[start:index].strip()
            if tail:
                items.append(tail)
            return items
        elif ch == ",":
            item = text[start:index].strip()
            if item:
                items.append(item)
            start = index + 1
    tail = text[start:].strip()
    if tail:
        items.append(tail)
    return items


def _project_dependencies_from_text(pyproject: Path) -> list[str]:
    """Return ``[project].dependencies`` entries without a TOML parser."""
    try:
        lines = pyproject.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise ValueError(f"failed to read {pyproject.name}: {exc}") from exc
    entries: list[str] = []
    in_project = False
    in_dependencies = False
    seen_project = False
    seen_dependencies = False
    for raw in lines:
        line = raw.strip()
        if line.startswith("[") and line.endswith("]"):
            if line == "[project]":
                if seen_project:
                    raise ValueError(f"duplicate [project] table in {pyproject.name}")
                seen_project = True
                in_project = True
            else:
                in_project = False
            in_dependencies = False
            continue
        if not in_project:
            continue
        if in_dependencies:
            if line.startswith("]"):
                in_dependencies = False
                continue
            for item in _split_toml_array_items(line):
                match = _REQUIRES_DIST_RE.match(item)
                if match is not None:
                    entries.append(f"{match.group(1)} {match.group(2)}".strip())
            continue
        dep_match = re.match(r"^dependencies\s*=\s*(\[.*)$", line)
        if dep_match is not None:
            if seen_dependencies:
                raise ValueError(f"duplicate [project].dependencies assignment in {pyproject.name}")
            seen_dependencies = True
            inline_list = _extract_inline_toml_list(dep_match.group(1))
            if inline_list is not None:
                try:
                    parsed = ast.literal_eval(inline_list)
                except (SyntaxError, ValueError) as exc:
                    raise ValueError(f"failed to parse inline dependencies in {pyproject.name}: {exc}") from exc
                if not isinstance(parsed, list) or any(not isinstance(item, str) for item in parsed):
                    raise ValueError(f"{pyproject.name} [project].dependencies must be a list of strings")
                entries.extend(parsed)
                in_dependencies = False
            else:
                for item in _split_toml_array_items(dep_match.group(1)[1:]):
                    match = _REQUIRES_DIST_RE.match(item)
                    if match is not None:
                        entries.append(f"{match.group(1)} {match.group(2)}".strip())
                in_dependencies = True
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


def _extract_literal_string_list(value: ast.AST) -> list[str] | None:
    if not isinstance(value, (ast.List, ast.Tuple)):
        return None
    entries: list[str] = []
    for element in value.elts:
        text = _ast_string_value(element)
        if text is None:
            return None
        entries.append(text)
    return entries


def _targets_name(target: ast.AST, name: str) -> bool:
    if isinstance(target, ast.Name):
        return target.id == name
    if isinstance(target, (ast.Tuple, ast.List)):
        return any(_targets_name(element, name) for element in target.elts)
    return False


def _node_touches_requires_dynamically(node: ast.AST) -> bool:
    """Return True if *node* references, mutates, or rebinds ``requires`` outside a literal assign."""
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda)):
        return False
    if isinstance(node, ast.Name) and node.id == "requires":
        return True
    if isinstance(node, ast.Assign) and any(_targets_name(target, "requires") for target in node.targets):
        return True
    if isinstance(node, ast.AnnAssign) and _targets_name(node.target, "requires"):
        return True
    if isinstance(node, ast.AugAssign) and _targets_name(node.target, "requires"):
        return True
    if isinstance(node, ast.Delete) and any(_targets_name(target, "requires") for target in node.targets):
        return True
    if (
        isinstance(node, ast.Call)
        and isinstance(node.func, ast.Attribute)
        and isinstance(node.func.value, ast.Name)
        and node.func.value.id == "requires"
        and node.func.attr in _MUTATING_LIST_METHODS
    ):
        return True
    if (
        isinstance(node, ast.Subscript)
        and isinstance(node.value, ast.Name)
        and node.value.id == "requires"
        and isinstance(node.ctx, (ast.Store, ast.Del))
    ):
        return True
    return any(_node_touches_requires_dynamically(child) for child in ast.iter_child_nodes(node))


def _package_py_requires(package_py: Path) -> list[str] | None:
    """Return literal ``requires`` strings from ``package.py`` using ``ast`` only.

    Scans the full module body so multiple assignments, conditional overrides,
    augmented assignments, aliases, or in-place mutations fail closed (return ``None``).
    """
    try:
        tree = ast.parse(package_py.read_text(encoding="utf-8"), filename=str(package_py))
    except (OSError, SyntaxError):
        return None
    found: list[str] | None = None
    for node in tree.body:
        if isinstance(node, ast.Assign):
            if any(_targets_name(target, "requires") for target in node.targets):
                if found is not None or len(node.targets) != 1 or not isinstance(node.targets[0], ast.Name):
                    return None
                parsed = _extract_literal_string_list(node.value)
                if parsed is None:
                    return None
                found = parsed
                continue
        elif isinstance(node, ast.AnnAssign) and _targets_name(node.target, "requires"):
            if found is not None or not isinstance(node.target, ast.Name) or node.value is None:
                return None
            parsed = _extract_literal_string_list(node.value)
            if parsed is None:
                return None
            found = parsed
            continue
        if _node_touches_requires_dynamically(node):
            return None
    return found


def _find_package_py(root: Path) -> Path | None:
    """Return the shallowest ``package.py`` under *root*, if any."""
    candidates = sorted(
        (path for path in root.rglob("package.py") if len(path.relative_to(root).parts) <= _PACKAGE_PY_MAX_DEPTH),
        key=lambda path: (len(path.relative_to(root).parts), path.relative_to(root).as_posix()),
    )
    return candidates[0] if candidates else None


def _core_requirements_from_dependencies(dependencies: Sequence[str], core_names: set[str]) -> list[str]:
    matched: list[str] = []
    for entry in dependencies:
        name = re.split(r"[\s\[<>=!~;]", entry.strip(), maxsplit=1)[0].strip()
        if name.replace("-", "_").lower() in core_names:
            matched.append(entry.strip())
    return matched


def _core_requirements_from_package(requires: Sequence[str], core_names: set[str]) -> list[str]:
    matched: list[str] = []
    for entry in requires:
        stripped = entry.strip()
        candidate = _REQUEST_SUFFIX.sub("", stripped)
        name = re.split(r"[\[\(\)<>=!~;\s]", candidate, maxsplit=1)[0].strip()
        if name.replace("-", "_").lower() in core_names:
            matched.append(stripped)
    return matched


def check_adapter_root(root: Path, core_bounds: Any, policy: dict[str, Any]) -> list[Finding]:
    """Compare an adapter checkout's ``pyproject.toml`` and ``package.py`` declarations."""
    distribution = core_bounds.CORE_DISTRIBUTION
    import_name = core_bounds.CORE_IMPORT_NAME
    core_names = {distribution.replace("-", "_").lower(), import_name.replace("-", "_").lower()}

    scope = root.name or str(root)
    pyproject = root / "pyproject.toml"
    if not pyproject.is_file():
        return [Finding("error", scope, "missing_pyproject", "no pyproject.toml to read a declared requirement from")]

    try:
        dependencies = _project_dependencies(pyproject)
    except ValueError as exc:
        return [Finding("error", scope, "invalid_pyproject", str(exc))]

    declared_entries = _core_requirements_from_dependencies(dependencies, core_names)
    if not declared_entries:
        return [
            Finding(
                "error",
                scope,
                "missing_declared_requirement",
                f"{pyproject.name} declares no {distribution} requirement in [project].dependencies",
            )
        ]

    require_lower, require_upper, max_minor, _ = _resolve_policy_values(policy, core_bounds)

    findings: list[Finding] = []
    for declared_text in declared_entries:
        declared_report = core_bounds.evaluate(
            declared_text,
            require_lower_bound=require_lower,
            require_upper_bound=require_upper,
            max_minor_lines=max_minor,
        )
        if not declared_report["ok"]:
            codes = ",".join(str(code) for code in declared_report["codes"])
            findings.append(
                Finding("error", scope, codes or "invalid_declared_requirement", declared_report["message"])
            )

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
                (
                    f"{package_py.name} has no single literal 'requires' list "
                    "to read a package-environment requirement from"
                ),
            )
        )
        return findings

    observed_entries = _core_requirements_from_package(requires, core_names)
    if not observed_entries:
        findings.append(
            Finding(
                "error",
                scope,
                "missing_package_environment_requirement",
                f"{package_py.name} does not require {import_name}",
            )
        )
        return findings

    for declared_text in declared_entries:
        for observed_text in observed_entries:
            comparison = core_bounds.compare_declarations(declared_text, observed_text)
            if not comparison["ok"]:
                expected = core_bounds.to_package_environment(declared_text)
                hint = f" Expected '{expected}'." if expected else ""
                findings.append(
                    Finding(
                        "error",
                        scope,
                        str(comparison["drift"]),
                        (
                            f"{pyproject.name} declares '{declared_text}', but {package_py.name} "
                            f"declares '{observed_text}'.{hint}"
                        ),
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
