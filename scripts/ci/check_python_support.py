"""Fail when packaging, CI, or documentation drifts from Python LTS policy."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys
from typing import Any
from typing import Mapping

try:
    from .python_support_contract import ContractError
    from .python_support_contract import load_contract
    from .python_support_contract import minimum_python_spec
    from .python_support_contract import native_ci_matrix
    from .python_support_contract import repository_root
except ImportError:  # pragma: no cover - direct script execution
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from python_support_contract import ContractError
    from python_support_contract import load_contract
    from python_support_contract import minimum_python_spec
    from python_support_contract import native_ci_matrix
    from python_support_contract import repository_root


def expected_fragments(contract: Mapping[str, Any]) -> dict[str, list[str]]:
    """Return required projections of the canonical contract into repo files."""
    support = contract["support"]
    build = contract["build"]
    native = build["native_py37"]
    abi3 = build["abi3"]
    toolchain = contract["test_toolchain"]

    classifiers = [f'"Programming Language :: Python :: {version}"' for version in support["tested_versions"]]
    full_matrix_versions = [
        f'"{version}"' for version in support["tested_versions"] if version != support["minimum_python"]
    ]

    fragments = {
        "CONTRIBUTING.md": [
            "Python 3.7-3.14",
            "native cp37 wheels on Linux/Windows",
        ],
        "Cargo.toml": [
            f'pyo3 = {{ version = "{build["pyo3_series"]}"',
            f'{abi3["feature"]} = ["pyo3/{abi3["feature"]}"]',
        ],
        "Cargo.lock": [
            f'name = "pyo3"\nversion = "{build["pyo3_series"]}.',
        ],
        "justfile": [
            "WHEEL_FEATURES_PY37 :=",
            "build-py37 *EXTRA:",
            "check-python-support:",
        ],
        ".github/workflows/ci.yml": [
            "python37-contract:",
            "python37-native:",
            "python37-gate:",
            "fromJSON(needs.python37-contract.outputs.native-matrix)",
            "install_python37_test_toolchain.py",
            "vx uv pip compile pyproject.toml",
            "--extra semantic",
            "--python-version 3.7",
            "for platform in windows x86_64-manylinux_2_28",
            "pip install pytest pytest-xdist jsonschema",
            f'python-version: "{native["python"]}"',
            native["linux_builder_image"],
        ],
        ".github/workflows/build-wheels.yml": [
            "linux-py37:",
            "windows-py37:",
            "macos-py37:",
            "--profile lite_py37",
            "--platform any",
            native["linux_builder_image"],
        ],
        ".github/workflows/release.yml": [
            "uses: ./.github/workflows/build-wheels.yml",
            "needs.build-wheels.result == 'success'",
            "ref: ${{ github.workflow_sha }}",
            'profile="semantic_native_py37"',
            'profile="semantic_abi3"',
        ],
        ".github/workflows/python-matrix-full.yml": [
            *full_matrix_versions,
            "pip install pytest pytest-xdist jsonschema",
        ],
        ".github/actions/build-wheel/action.yml": [
            "check_python_wheel.py",
            "smoke_python37_runtime.py --profile native_py37",
            "smoke_zero_typing_extensions.py",
            native["linux_builder_image"],
            f"v{native['maturin_version']}",
        ],
        "scripts/release/build_manylinux_semantic_wheel.sh": [
            native["linux_builder_image"],
            "--features python-bindings,ext-module,abi3-py38",
        ],
    }
    for distribution in contract["distributions"].values():
        fragments[distribution["pyproject"]] = [
            f'requires-python = "{minimum_python_spec(dict(contract))}"',
            *classifiers,
        ]
    fragments["pyproject.toml"].extend(
        [
            f'python_version = "{support["minimum_python"]}"',
            f'target-version = "py{support["minimum_python"].replace(".", "")}"',
            "jsonschema>=4.18; python_version>='3.8'",
            f"jsonschema=={toolchain['jsonschema_py37']}; python_version<'3.8'",
            f"pytest=={toolchain['pytest']},<8.0; python_version<'3.8'",
            f"pytest-xdist=={toolchain['pytest_xdist']}; python_version<'3.8'",
            f"typing-extensions=={toolchain['typing_extensions']}; python_version<'3.8'",
        ]
    )
    return fragments


_REQUIRES_PYTHON = re.compile(r"requires-python\s*=\s*['\"]([^'\"]+)['\"]", re.IGNORECASE)
_PYTHON_CLASSIFIER = re.compile(r"Programming Language :: Python :: (3[.]\d+)")
_PY37 = re.compile(r"(?:Python\s*3[.]7|py37)", re.IGNORECASE)
_ISO_DATE = re.compile(r"\b20\d{2}-\d{2}-\d{2}\b")
_EXPIRY_LANGUAGE = re.compile(
    r"(?:until|through|eol|expir(?:e|y)|sunset|deprecat(?:e|ed|ion)|"
    r"drop(?:ped)?|remov(?:e|ed|al)|end(?:s|ed)?\s+(?:on|at)|"
    r"支持至|支持到|截止|终止|弃用|移除)",
    re.IGNORECASE,
)


def _strip_unquoted_comment(line: str) -> str:
    """Remove a TOML/YAML comment while preserving hashes inside strings."""
    quote = ""
    escaped = False
    for index, character in enumerate(line):
        if escaped:
            escaped = False
            continue
        if character == "\\" and quote == '"':
            escaped = True
            continue
        if quote:
            if character == quote:
                quote = ""
            continue
        if character in ("'", '"'):
            quote = character
        elif character == "#":
            return line[:index].rstrip()
    return line.rstrip()


def _active_config_text(text: str) -> str:
    """Drop config comments so required fragments cannot live in comments."""
    return "\n".join(_strip_unquoted_comment(line) for line in text.splitlines())


def _toml_section(text: str, name: str) -> str:
    """Return active lines from one exact TOML section."""
    active = False
    lines: list[str] = []
    for raw_line in text.splitlines():
        line = _strip_unquoted_comment(raw_line)
        section = re.fullmatch(r"\s*\[([^]]+)]\s*", line)
        if section is not None:
            active = section.group(1).strip() == name
            continue
        if active and line.strip():
            lines.append(line)
    return "\n".join(lines)


def _project_requires_python(text: str) -> str | None:
    project = _toml_section(text, "project")
    matches = re.findall(
        r"(?m)^\s*requires-python\s*=\s*(?P<quote>['\"])(?P<value>[^'\"]+)(?P=quote)\s*$",
        project,
    )
    return matches[0][1] if len(matches) == 1 else None


def _project_python_classifiers(text: str) -> set[str]:
    project = _toml_section(text, "project")
    block = re.search(r"(?ms)^\s*classifiers\s*=\s*\[(.*?)]", project)
    return set(_PYTHON_CLASSIFIER.findall(block.group(1))) if block is not None else set()


def _projected_files(root: Path, patterns: list[str]) -> list[Path]:
    """Resolve projection globs once and return stable repository paths."""
    paths: set[Path] = set()
    for pattern in patterns:
        paths.update(path for path in root.glob(pattern) if path.is_file())
    return sorted(paths)


def collect_distribution_projection_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Validate every released distribution and compatibility-sensitive extra."""
    errors: list[str] = []
    expected_python = minimum_python_spec(dict(contract))
    expected_classifiers = set(contract["support"]["tested_versions"])
    distribution_text: dict[str, str] = {}
    for name, distribution in contract["distributions"].items():
        relative = distribution["pyproject"]
        path = root / relative
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as exc:
            errors.append(f"{relative}: cannot read distribution metadata: {exc}")
            continue
        distribution_text[name] = text
        actual_python = _project_requires_python(text)
        if actual_python != expected_python:
            errors.append(f"{relative}: requires-python is {actual_python!r}, expected {expected_python!r}")
        actual_classifiers = _project_python_classifiers(text)
        if actual_classifiers != expected_classifiers:
            missing = sorted(expected_classifiers - actual_classifiers)
            unexpected = sorted(actual_classifiers - expected_classifiers)
            errors.append(f"{relative}: Python classifiers drifted; missing={missing!r}, unexpected={unexpected!r}")

    semantic_policy = contract["optional_dependencies"]["semantic"]
    owner = semantic_policy["owner_distribution"]
    owner_text = _toml_section(distribution_text.get(owner, ""), "project.optional-dependencies")
    semantic_block = re.search(
        r"(?ms)^semantic\s*=\s*\[(.*?)^\]",
        owner_text,
    )
    requirements = []
    if semantic_block is not None:
        entry = re.compile(r"(?m)^\s*(?P<quote>['\"])(?P<value>.*)(?P=quote)\s*,?\s*$")
        requirements = [match.group("value") for match in entry.finditer(semantic_block.group(1))]
    by_name: dict[str, str] = {}
    for requirement in requirements:
        match = re.match(r"([A-Za-z0-9_.-]+)", requirement)
        if match:
            by_name[match.group(1).lower().replace("_", "-")] = requirement

    native_name = semantic_policy["native_dependency"].lower().replace("_", "-")
    if native_name not in by_name:
        errors.append("pyproject.toml: semantic extra must include dcc-mcp-core-semantic")
    fallback_name = semantic_policy["python_fallback_dependency"].lower().replace("_", "-")
    fallback = by_name.get(fallback_name)
    minimum = semantic_policy["fallback_minimum_python"]
    if fallback is None:
        errors.append("pyproject.toml: semantic extra must include the fastembed fallback")
    else:
        _, separator, marker = fallback.partition(";")
        normalized_marker = re.sub(r"\s+", "", marker).replace('"', "'").lower()
        expected_marker = f"python_version>='{minimum}'"
        if not separator or normalized_marker != expected_marker:
            errors.append(
                "pyproject.toml: fastembed fallback must be inactive below "
                f"Python {minimum}; expected marker {expected_marker!r}"
            )
    return errors


def collect_document_projection_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Reject stale core requires-python snippets across agent and user docs."""
    errors: list[str] = []
    projections = contract["projections"]
    exemptions = {Path(value).as_posix() for value in projections["requires_python_exemptions"]}
    expected = minimum_python_spec(dict(contract))
    for path in _projected_files(root, projections["requires_python_globs"]):
        relative = path.relative_to(root).as_posix()
        if relative in exemptions:
            continue
        text = path.read_text(encoding="utf-8")
        for match in _REQUIRES_PYTHON.finditer(text):
            if match.group(1) != expected:
                line = text.count("\n", 0, match.start()) + 1
                errors.append(
                    f"{relative}:{line}: documented requires-python is {match.group(1)!r}, expected {expected!r}"
                )
    return errors


def calendar_expiry_lines(text: str) -> list[int]:
    """Return paragraph start lines that impose a dated Python 3.7 expiry."""
    lines: list[int] = []
    offset = 0
    for block in re.split(r"\n\s*\n", text):
        block_start = text.count("\n", 0, offset) + 1
        block_lines = block.splitlines()
        table_rows = [
            (block_start + index, line) for index, line in enumerate(block_lines) if line.lstrip().startswith("|")
        ]
        candidates = table_rows if table_rows else [(block_start, block)]
        for line_number, candidate in candidates:
            if _PY37.search(candidate) and _ISO_DATE.search(candidate) and _EXPIRY_LANGUAGE.search(candidate):
                lines.append(line_number)
        offset += len(block)
        separator = re.match(r"\n\s*\n", text[offset:])
        if separator:
            offset += len(separator.group(0))
    return lines


def collect_calendar_policy_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Reject any automatic calendar expiry, regardless of the chosen date."""
    errors: list[str] = []
    patterns = contract["projections"]["calendar_policy_globs"]
    for path in _projected_files(root, patterns):
        text = path.read_text(encoding="utf-8")
        relative = path.relative_to(root).as_posix()
        for line in calendar_expiry_lines(text):
            errors.append(f"{relative}:{line}: calendar-based Python 3.7 expiry contradicts LTS policy")
    return errors


def _workflow_job_block(text: str, job_name: str) -> str:
    """Return one top-level GitHub Actions job block without parsing expressions."""
    match = re.search(rf"(?m)^  {re.escape(job_name)}:\s*$", text)
    if match is None:
        return ""
    next_job = re.search(r"(?m)^  [A-Za-z0-9_-]+:\s*$", text[match.end() :])
    end = match.end() + next_job.start() if next_job is not None else len(text)
    return text[match.start() : end]


def _workflow_steps(job_block: str) -> list[str]:
    """Split active job YAML into top-level step blocks."""
    starts = list(re.finditer(r"(?m)^      - (?=(?:name|uses|id):)", job_block))
    return [
        job_block[match.start() : starts[index + 1].start() if index + 1 < len(starts) else len(job_block)]
        for index, match in enumerate(starts)
    ]


def _workflow_tooling_checkout(job_block: str) -> str:
    """Return the unique checkout step bound to ``.workflow-tools``."""
    matches = [step for step in _workflow_steps(job_block) if re.search(r"(?m)^\s+path:\s*[.]workflow-tools\s*$", step)]
    return matches[0] if len(matches) == 1 else ""


def _tooling_checkout_is_current(step: str) -> bool:
    required = (
        r"(?m)^\s+uses:\s*actions/checkout@[^\s]+\s*$",
        r"(?m)^\s+ref:\s*\$\{\{ github[.]workflow_sha }}\s*$",
        r"(?m)^\s+path:\s*[.]workflow-tools\s*$",
        r"(?m)^\s+compatibility\s*$",
        r"(?m)^\s+scripts/ci\s*$",
        r"(?m)^\s+persist-credentials:\s*false\s*$",
    )
    return all(re.search(pattern, step) is not None for pattern in required)


def collect_full_matrix_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Ensure old interpreters consume a prebuilt ABI3 wheel, never rebuild it."""
    relative = ".github/workflows/python-matrix-full.yml"
    try:
        text = (root / relative).read_text(encoding="utf-8")
    except OSError as exc:
        return [f"{relative}: cannot read workflow: {exc}"]
    text = _active_config_text(text)

    errors: list[str] = []
    build = _workflow_job_block(text, "build-wheel")
    test = _workflow_job_block(text, "python-test-full")
    if not build:
        errors.append(f"{relative}: missing build-wheel job")
    else:
        for runner in ("ubuntu-latest", "windows-2022", "macos-latest"):
            if build.count(f"os: {runner}") != 1:
                errors.append(f"{relative}: build-wheel must include {runner} exactly once")
        if build.count("uses: ./.github/actions/build-wheel") != 1:
            errors.append(f"{relative}: build-wheel must invoke the reusable wheel action once")
        if "maturin-extra-args: ${{ matrix.maturin_args }}" not in build:
            errors.append(f"{relative}: build-wheel must forward per-platform maturin arguments")
        windows_row = re.search(
            r"(?ms)- os: windows-2022\s+artifact: python-matrix-wheel-windows\s+"
            r"(?:#[^\n]*\n\s*)*maturin_args: \"\"",
            build,
        )
        if windows_row is None:
            errors.append(f"{relative}: Windows full-matrix wheel must disable --find-interpreter")
        if 'generate-stubs: "false"' not in build:
            errors.append(f"{relative}: reusable full-matrix wheels must not regenerate stubs")
        for artifact in (
            "python-matrix-wheel-linux",
            "python-matrix-wheel-windows",
            "python-matrix-wheel-macos",
        ):
            if build.count(f"artifact: {artifact}") != 1:
                errors.append(f"{relative}: build-wheel must declare artifact {artifact!r} exactly once")

    if not test:
        errors.append(f"{relative}: missing python-test-full job")
    else:
        required = (
            "needs: build-wheel",
            "uses: actions/download-artifact@",
            "pip install dist/*.whl",
            "python -m pytest tests/ -q --tb=short --show-capture=no -n 4 --dist loadfile",
        )
        for fragment in required:
            if fragment not in test:
                errors.append(f"{relative}: python-test-full missing {fragment!r}")
        artifact_mappings = (
            "startsWith(matrix.os, 'windows') && 'python-matrix-wheel-windows'",
            "matrix.os == 'macos-latest' && 'python-matrix-wheel-macos'",
            "|| 'python-matrix-wheel-linux'",
        )
        for mapping in artifact_mappings:
            if mapping not in test:
                errors.append(f"{relative}: python-test-full artifact mapping missing {mapping!r}")
        forbidden = ("vx just", "vx just build", "just build", "stubgen")
        for fragment in forbidden:
            if fragment.lower() in test.lower():
                errors.append(f"{relative}: python-test-full must not run {fragment!r}")

    expected_versions = contract["support"]["tested_versions"][1:]
    version_matrix = re.search(r"(?m)^\s+python-version:\s*\[([^\]\n]+)\]\s*$", test)
    actual_versions = re.findall(r'"(3[.]\d+)"', version_matrix.group(1)) if version_matrix else []
    if actual_versions != expected_versions:
        errors.append(f"{relative}: python-test-full versions are {actual_versions!r}, expected {expected_versions!r}")
    return errors


def collect_wheel_action_errors(root: Path) -> list[str]:
    """Lock the reusable core wheel build to the legacy Linux ABI floor."""
    relative = ".github/actions/build-wheel/action.yml"
    try:
        text = (root / relative).read_text(encoding="utf-8")
    except OSError as exc:
        return [f"{relative}: cannot read action: {exc}"]
    text = _active_config_text(text)
    errors: list[str] = []
    manylinux = re.search(r"(?m)^\s*manylinux:\s*(.+?)\s*$", text)
    manylinux_value = manylinux.group(1) if manylinux is not None else ""
    pins_legacy_linux = bool(
        re.fullmatch(r"['\"]?2014['\"]?", manylinux_value)
        or re.search(
            r"runner[.]os\s*==\s*['\"]Linux['\"]\s*&&\s*['\"]2014['\"]",
            manylinux_value,
        )
    )
    if not pins_legacy_linux:
        errors.append(f"{relative}: core Linux wheels must target manylinux2014 / glibc 2.17")
    if re.search(r"(?m)^\s*manylinux:\s*auto\s*$", text):
        errors.append(f"{relative}: manylinux auto may raise the legacy DCC glibc baseline")
    sccache = re.search(r"(?m)^\s*sccache:\s*(.+?)\s*$", text)
    if sccache is None or "runner.os != 'Linux'" not in sccache.group(1):
        errors.append(f"{relative}: sccache must be disabled in manylinux container builds")
    rust_default = re.search(
        r"(?ms)^\s*rust-version:\s*\n(?:(?!^\s{2}[A-Za-z0-9_-]+:).)*?^\s*default:\s*['\"]?(1[.]95(?:[.][0-9]+)?)['\"]?\s*$",
        text,
    )
    if rust_default is None:
        errors.append(f"{relative}: rust-version default must stay pinned to the Rust 1.95 series")
    maturin_default = re.search(
        r"(?ms)^\s*maturin-version:\s*\n(?:(?!^\s{2}[A-Za-z0-9_-]+:).)*?^\s*default:\s*['\"]?(v1[.]15[.][0-9]+)['\"]?\s*$",
        text,
    )
    if maturin_default is None:
        errors.append(f"{relative}: maturin-version default must stay pinned to the maturin v1.15.x series")
    expected_maturin_expr = (
        "maturin-version: ${{ inputs.python-version == '3.7' && 'v1.15.0' || inputs.maturin-version }}"
    )
    if expected_maturin_expr not in text:
        errors.append(
            f"{relative}: PyO3/maturin-action must pin Python 3.7 to v1.15.0 and consume inputs.maturin-version"
        )
    if "uses: ./.github/actions/setup-windows-python37" not in text:
        errors.append(f"{relative}: Windows Python 3.7 builds must use ./.github/actions/setup-windows-python37")
    for fragment in (
        "--platform",
        "linux-x86_64",
        "windows-x86_64",
        'runner.os }}" == "Windows"',
        'maturin_args=""',
        "python3.7.exe",
        '"$PYTHON37_EXE" -m venv test-env',
        'win_py37="true"',
        '"$venv_python" -m pip install --force-reinstall dist/*.whl',
        '"$venv_python" scripts/ci/smoke_python37_runtime.py --profile native_py37',
    ):
        if fragment not in text:
            errors.append(f"{relative}: wheel validation missing {fragment!r}")
    if "uses: ./.github/actions/setup-macos-python37" not in text:
        errors.append(f"{relative}: macOS Python 3.7 builds must use ./.github/actions/setup-macos-python37")
    text = _active_config_text(text)
    if "arch -x86_64" in text:
        errors.append(f"{relative}: native Intel macOS Python 3.7 must not rely on Rosetta arch -x86_64")
    if 'assert platform.machine() == "x86_64"' not in text:
        errors.append(f"{relative}: macOS Python 3.7 venv must verify native x86_64 architecture")
    return errors


def collect_backfill_tooling_errors(root: Path) -> list[str]:
    """Require every historical-source wheel job to use workflow-owned gates."""
    relative = ".github/workflows/build-wheels.yml"
    try:
        text = (root / relative).read_text(encoding="utf-8")
    except OSError as exc:
        return [f"{relative}: cannot read workflow: {exc}"]
    text = _active_config_text(text)
    errors: list[str] = []
    jobs = ("linux", "windows", "py37-lite", "linux-py37", "windows-py37", "macos", "macos-py37")
    for job_name in jobs:
        block = _workflow_job_block(text, job_name)
        if not block:
            errors.append(f"{relative}: missing {job_name} job")
            continue
        tooling_step = _workflow_tooling_checkout(block)
        if not tooling_step or not _tooling_checkout_is_current(tooling_step):
            errors.append(
                f"{relative}: {job_name} must checkout compatibility and scripts/ci from github.workflow_sha "
                "with path: .workflow-tools"
            )
        if ".workflow-tools/scripts/ci/check_python_wheel.py" not in block:
            errors.append(f"{relative}: {job_name} missing workflow-owned wheel validator")
        build_at = block.find("uses: ./.github/actions/build-wheel")
        if job_name == "py37-lite":
            build_at = block.find("python scripts/build_py37_pure_wheel.py")
        tooling_at = block.find(tooling_step) if tooling_step else -1
        validation_at = block.find(".workflow-tools/scripts/ci/check_python_wheel.py")
        if min(build_at, tooling_at, validation_at) < 0 or max(build_at, tooling_at) >= validation_at:
            errors.append(f"{relative}: {job_name} must build source and fetch workflow tooling before validation")
        elif "authenticode-script:" in block or "Restore current build action for backfills" in block:
            # Backfill jobs that overlay the executing workflow's build action
            # (or pass the workflow-owned Authenticode script into it) must
            # check out `.workflow-tools` before invoking the build action,
            # while the tag still supplies package sources and validation
            # follows both.
            if tooling_at >= build_at:
                errors.append(f"{relative}: {job_name} must checkout workflow tooling before the signing build action")
        elif build_at >= tooling_at:
            errors.append(f"{relative}: {job_name} must build source before fetching workflow tooling")
    for job_name in ("py37-lite", "linux-py37", "windows-py37", "macos-py37"):
        block = _workflow_job_block(text, job_name)
        if (
            ".workflow-tools/scripts/ci/python37_wheel_smoke.py" not in block
            or '--checkout-ref "$CHECKOUT_REF"' not in block
        ):
            errors.append(f"{relative}: {job_name} must use the version/ref-bound historical wheel smoke")
    windows_py37 = _workflow_job_block(text, "windows-py37")
    if windows_py37:
        windows_tooling = _workflow_tooling_checkout(windows_py37)
        if ".github/actions/setup-windows-python37" not in windows_tooling:
            errors.append(
                f"{relative}: windows-py37 must sparse-checkout .github/actions/setup-windows-python37 "
                "from github.workflow_sha"
            )
        if (
            "cp -R .workflow-tools/.github/actions/setup-windows-python37 "
            ".github/actions/setup-windows-python37" not in windows_py37
        ):
            errors.append(
                f"{relative}: windows-py37 must overlay .github/actions/setup-windows-python37 for historical backfills"
            )
    return errors


def collect_windows_python37_archive_errors(root: Path) -> list[str]:
    """Require Windows Python 3.7 CI to install SHA-256 verified vx-org/python archives via vx."""
    action_dir = Path(".github/actions/setup-windows-python37")
    manifest_rel = (action_dir / "archives.json").as_posix()
    action_rel = (action_dir / "action.yml").as_posix()
    script_rel = (action_dir / "install.ps1").as_posix()
    errors: list[str] = []

    try:
        manifest = json.loads((root / manifest_rel).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        errors.append(f"{manifest_rel}: cannot load Windows Python 3.7 archive manifest: {exc}")
        manifest = None
    else:
        if not isinstance(manifest, dict):
            errors.append(f"{manifest_rel}: root value must be an object")
            manifest = None

    if isinstance(manifest, dict):
        if manifest.get("schema_version") != 1:
            errors.append(f"{manifest_rel}: schema_version must be 1")
        if manifest.get("repository") != "vx-org/python":
            errors.append(f"{manifest_rel}: repository must be 'vx-org/python'")
        runtime_name = manifest.get("runtime_name", "")
        if not isinstance(runtime_name, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]*", runtime_name):
            errors.append(f"{manifest_rel}: runtime_name must be a lowercase identifier")
        archives = manifest.get("archives")
        default_version = manifest.get("default_version")
        if not isinstance(archives, dict) or not archives:
            errors.append(f"{manifest_rel}: archives must declare at least one reviewed Windows Python 3.7 entry")
        else:
            if not isinstance(default_version, str) or default_version not in archives:
                errors.append(f"{manifest_rel}: default_version must name an entry in archives")
            mandatory_paths = {"python.exe", "Lib/venv/__init__.py", "include/Python.h", "libs/python37.lib"}
            for key, entry in archives.items():
                if not isinstance(entry, dict):
                    errors.append(f"{manifest_rel}: archive {key!r} must be an object")
                    continue
                python_version = entry.get("python_version", "")
                if not isinstance(python_version, str) or not re.fullmatch(r"3[.]7[.][0-9]+", python_version):
                    errors.append(f"{manifest_rel}: archive {key!r} python_version must match 3.7.x")
                if entry.get("triple") != "x86_64-pc-windows-msvc":
                    errors.append(f"{manifest_rel}: archive {key!r} triple must be 'x86_64-pc-windows-msvc'")
                release_tag = entry.get("release_tag", "")
                if not isinstance(release_tag, str) or not re.fullmatch(r"[A-Za-z0-9._+-]+", release_tag):
                    errors.append(f"{manifest_rel}: archive {key!r} release_tag is invalid")
                asset = entry.get("asset", "")
                if (
                    not isinstance(asset, str)
                    or "x86_64-pc-windows-msvc" not in asset
                    or not re.fullmatch(r"[A-Za-z0-9._+-]+[.](?:tar[.]zst|zip)", asset)
                ):
                    errors.append(
                        f"{manifest_rel}: archive {key!r} asset must target x86_64-pc-windows-msvc (.tar.zst or .zip)"
                    )
                digest = entry.get("sha256", "")
                if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest) or digest == "0" * 64:
                    errors.append(f"{manifest_rel}: archive {key!r} sha256 must be a non-zero lowercase 64-hex digest")
                strip_prefix = entry.get("strip_prefix", "")
                if (
                    not isinstance(strip_prefix, str)
                    or not strip_prefix
                    or strip_prefix.startswith("/")
                    or ".." in strip_prefix
                ):
                    errors.append(f"{manifest_rel}: archive {key!r} strip_prefix must be a safe relative path")
                required_paths = entry.get("required_paths")
                if not isinstance(required_paths, list) or not all(isinstance(item, str) for item in required_paths):
                    errors.append(f"{manifest_rel}: archive {key!r} required_paths must be a list of strings")
                elif not mandatory_paths.issubset(set(required_paths)):
                    missing = sorted(mandatory_paths - set(required_paths))
                    errors.append(f"{manifest_rel}: archive {key!r} required_paths missing {missing!r}")

    try:
        action_text = _active_config_text((root / action_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{action_rel}: cannot read action: {exc}")
    else:
        for required in ("uses: vx-org/vx@", "install.ps1", "archives.json"):
            if required not in action_text:
                errors.append(f"{action_rel}: missing required fragment {required!r}")
        for forbidden in ("actions/setup-python", "python.org/ftp"):
            if forbidden in action_text:
                errors.append(f"{action_rel}: forbidden legacy Python 3.7 source {forbidden!r}")

    try:
        script_text = _active_config_text((root / script_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{script_rel}: cannot read installer script: {exc}")
    else:
        for required in (
            "provider add",
            "install",
            ".vx-artifact.json",
            "sha256",
            "python3.7.exe",
            "Push-Location",
            "Pop-Location",
            "PYTHON37_EXE=",
            "$env:GITHUB_ENV",
        ):
            if required not in script_text:
                errors.append(f"{script_rel}: missing required verification step {required!r}")
        for forbidden in ("actions/setup-python", "python.org/ftp"):
            if forbidden in script_text:
                errors.append(f"{script_rel}: forbidden legacy Python 3.7 source {forbidden!r}")

    return errors


def collect_semantic_release_errors(root: Path) -> list[str]:
    """Keep every semantic release wheel behind the current contract gate."""
    relative = ".github/workflows/release.yml"
    try:
        text = (root / relative).read_text(encoding="utf-8")
    except OSError as exc:
        return [f"{relative}: cannot read workflow: {exc}"]
    text = _active_config_text(text)
    block = _workflow_job_block(text, "build-semantic-wheels")
    if not block:
        return [f"{relative}: missing build-semantic-wheels job"]
    errors: list[str] = []
    tooling_step = _workflow_tooling_checkout(block)
    if not tooling_step or not _tooling_checkout_is_current(tooling_step):
        errors.append(
            f"{relative}: semantic release must checkout compatibility and scripts/ci from "
            "github.workflow_sha with path: .workflow-tools"
        )
    required = (
        ".workflow-tools/scripts/ci/check_python_wheel.py",
        'profile="semantic_abi3"',
        'profile="semantic_native_py37"',
        'platform="linux-x86_64"',
        'platform="windows-x86_64"',
        'platform="macos-native"',
    )
    for fragment in required:
        if fragment not in block:
            errors.append(f"{relative}: semantic release gate missing {fragment!r}")
    build_at = max(block.rfind("maturin build"), block.rfind("build_manylinux_semantic_wheel.sh"))
    tooling_at = block.find(tooling_step) if tooling_step else -1
    validation_at = block.find(".workflow-tools/scripts/ci/check_python_wheel.py")
    upload_at = block.find("name: Upload semantic wheel artefact")
    if min(build_at, tooling_at, validation_at, upload_at) < 0 or not build_at < tooling_at < validation_at < upload_at:
        errors.append(f"{relative}: semantic wheels must build, fetch current tooling, validate, then upload")
    return errors


def collect_expected_fragment_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Check required projections without accepting commented-out config."""
    errors: list[str] = []
    for relative, fragments in expected_fragments(contract).items():
        path = root / relative
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as exc:
            errors.append(f"{relative}: cannot read file: {exc}")
            continue
        if path.suffix.lower() in {".toml", ".yml", ".yaml", ".lock", ".sh"} or path.name == "justfile":
            text = _active_config_text(text)
        for fragment in fragments:
            if fragment not in text:
                errors.append(f"{relative}: missing contract projection {fragment!r}")
    return errors


def collect_wheel_feature_projection_errors(root: Path) -> list[str]:
    """Require pyproject's default maturin features to match the Justfile wheel set."""
    justfile = (root / "justfile").read_text(encoding="utf-8")
    pyproject = (root / "pyproject.toml").read_text(encoding="utf-8")
    opt_match = re.search(r'^OPT_FEATURES\s*:=\s*"([^"]*)"', justfile, re.MULTILINE)
    wheel_match = re.search(
        r'^WHEEL_FEATURES\s*:=\s*"([^"]*)"\s*\+\s*OPT_FEATURES',
        justfile,
        re.MULTILINE,
    )
    maturin_match = re.search(
        r"(?ms)^\[tool\.maturin\]\s*(.*?)(?=^\[|\Z)",
        pyproject,
    )
    if not opt_match or not wheel_match or not maturin_match:
        return ["Justfile/pyproject.toml: cannot resolve canonical wheel feature projections"]
    pyproject_match = re.search(
        r"(?ms)^features\s*=\s*\[(.*?)\]",
        maturin_match.group(1),
    )
    if not pyproject_match:
        return ["pyproject.toml: [tool.maturin] is missing features"]

    expected = {
        feature.strip()
        for value in (wheel_match.group(1), opt_match.group(1))
        for feature in value.split(",")
        if feature.strip()
    }
    actual = set(re.findall(r'"([^"]+)"', pyproject_match.group(1)))
    if actual == expected:
        return []
    missing = sorted(expected - actual)
    extra = sorted(actual - expected)
    return [
        "pyproject.toml: [tool.maturin].features drifted from Justfile "
        f"WHEEL_FEATURES (missing={missing}, extra={extra})"
    ]


def collect_linux_py37_builder_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Ensure Linux Python 3.7 CI and wheel lanes use the self-maintained builder image."""
    native = contract["build"]["native_py37"]
    builder_image = native["linux_builder_image"]
    maturin_tag = f"v{native['maturin_version']}"
    errors: list[str] = []

    ci_rel = ".github/workflows/ci.yml"
    try:
        ci_text = _active_config_text((root / ci_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{ci_rel}: cannot read workflow: {exc}")
        ci_text = ""

    if ci_text:
        for job_name in ("build-py37-wheel", "test-py37", "py37-syntax-check"):
            block = _workflow_job_block(ci_text, job_name)
            if not block:
                errors.append(f"{ci_rel}: missing {job_name} job")
                continue
            if "runs-on: ubuntu-latest" not in block:
                errors.append(f"{ci_rel}: {job_name} must use runs-on: ubuntu-latest")
            if f"image: {builder_image}" not in block:
                errors.append(f"{ci_rel}: {job_name} must run inside {builder_image}")
            if "actions/setup-python" in block:
                errors.append(f"{ci_rel}: {job_name} must not depend on actions/setup-python for Python 3.7")
        native_job = _workflow_job_block(ci_text, "python37-native")
        if not native_job:
            errors.append(f"{ci_rel}: missing python37-native job")
        else:
            for fragment in (
                builder_image,
                "docker exec py37-native-builder",
                "smoke_python37_runtime.py --profile native_py37",
                "python3.7 -m pytest tests/",
            ):
                if fragment not in native_job:
                    errors.append(f"{ci_rel}: python37-native missing Linux builder projection {fragment!r}")

    bw_rel = ".github/workflows/build-wheels.yml"
    try:
        bw_text = _active_config_text((root / bw_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{bw_rel}: cannot read workflow: {exc}")
        bw_text = ""

    if bw_text:
        lite_block = _workflow_job_block(bw_text, "py37-lite")
        if not lite_block:
            errors.append(f"{bw_rel}: missing py37-lite job")
        else:
            if "runs-on: ubuntu-latest" not in lite_block:
                errors.append(f"{bw_rel}: py37-lite must use runs-on: ubuntu-latest")
            if f"image: {builder_image}" not in lite_block:
                errors.append(f"{bw_rel}: py37-lite must run inside {builder_image}")
            if "actions/setup-python" in lite_block:
                errors.append(f"{bw_rel}: py37-lite must not depend on actions/setup-python for Python 3.7")
        linux_block = _workflow_job_block(bw_text, "linux-py37")
        if not linux_block:
            errors.append(f"{bw_rel}: missing linux-py37 job")
        else:
            if "Restore current build action for backfills" not in linux_block:
                errors.append(f"{bw_rel}: linux-py37 must restore current build action for backfills")
            if linux_block.count(builder_image) < 2:
                errors.append(f"{bw_rel}: linux-py37 must run wheel validation and clean-venv smoke in {builder_image}")
            if "docker run --rm -i" not in linux_block:
                errors.append(f"{bw_rel}: linux-py37 must pass -i to docker run so the smoke heredoc reaches bash -s")

    action_rel = ".github/actions/build-wheel/action.yml"
    try:
        action_text = _active_config_text((root / action_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{action_rel}: cannot read action: {exc}")
        action_text = ""

    if action_text:
        expected_setup_python_version = (
            "python-version: ${{ (runner.os == 'Linux' && inputs.python-version == '3.7') "
            "&& '3.12' || inputs.python-version }}"
        )
        if expected_setup_python_version not in action_text:
            errors.append(f"{action_rel}: Linux Python 3.7 must not pass 3.7 to actions/setup-python")
        expected_maturin = (
            f"maturin-version: ${{{{ inputs.python-version == '3.7' && '{maturin_tag}' || inputs.maturin-version }}}}"
        )
        if expected_maturin not in action_text:
            errors.append(f"{action_rel}: Python 3.7 wheel builds must pin maturin-version to {maturin_tag}")
        if action_text.count(builder_image) < 3:
            errors.append(
                f"{action_rel}: Linux Python 3.7 contract, zero-backport, and venv smokes must use {builder_image}"
            )

    semantic_rel = "scripts/release/build_manylinux_semantic_wheel.sh"
    try:
        semantic_text = _active_config_text((root / semantic_rel).read_text(encoding="utf-8"))
    except OSError as exc:
        errors.append(f"{semantic_rel}: cannot read script: {exc}")
        semantic_text = ""

    if semantic_text:
        if f'builder_image="{builder_image}"' not in semantic_text:
            errors.append(f"{semantic_rel}: py37 mode must use {builder_image}")
        if "--features python-bindings,ext-module,abi3-py38" not in semantic_text:
            errors.append(f"{semantic_rel}: abi3 mode must retain abi3-py38")

    return errors


def collect_projection_errors(root: Path, contract: Mapping[str, Any]) -> list[str]:
    """Collect all contract drift errors without failing at the first one."""
    errors = collect_expected_fragment_errors(root, contract)

    errors.extend(collect_distribution_projection_errors(root, contract))
    errors.extend(collect_document_projection_errors(root, contract))
    errors.extend(collect_calendar_policy_errors(root, contract))
    errors.extend(collect_full_matrix_errors(root, contract))
    errors.extend(collect_wheel_action_errors(root))
    errors.extend(collect_backfill_tooling_errors(root))
    errors.extend(collect_windows_python37_archive_errors(root))
    errors.extend(collect_semantic_release_errors(root))
    errors.extend(collect_linux_py37_builder_errors(root, contract))
    errors.extend(collect_wheel_feature_projection_errors(root))

    release_jobs = {
        "linux-x86_64": "linux-py37",
        "windows-x86_64": "windows-py37",
        "macos-x86_64": "macos-py37",
    }
    build_workflow = (root / ".github/workflows/build-wheels.yml").read_text(encoding="utf-8")
    for row in contract["build"]["native_py37"]["pr_matrix"]:
        job_name = release_jobs[row["platform"]]
        marker = f"  {job_name}:\n"
        start = build_workflow.find(marker)
        if start < 0:
            errors.append(f".github/workflows/build-wheels.yml: missing {job_name} job")
            continue
        next_job = build_workflow.find("\n  ", start + len(marker))
        while next_job >= 0:
            line = build_workflow[next_job + 1 :].split("\n", 1)[0]
            if line.startswith("  ") and not line.startswith("    ") and line.endswith(":"):
                break
            next_job = build_workflow.find("\n  ", next_job + 3)
        block = build_workflow[start : next_job if next_job >= 0 else len(build_workflow)]
        for fragment in (
            f"runs-on: {row['runner']}",
            f"target: {row['target']}",
            "python-version: '3.7'",
        ):
            if fragment not in block:
                errors.append(f".github/workflows/build-wheels.yml: {job_name} missing {fragment!r}")
    return errors


def main(argv: list[str] | None = None) -> int:
    """Validate the contract and every critical projection used by CI/release."""
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--github-output",
        type=Path,
        help="append the generated native matrix to this GitHub Actions output file",
    )
    args = parser.parse_args(argv)
    root = repository_root()
    try:
        contract = load_contract(root)
    except ContractError as exc:
        sys.stderr.write(f"python-support-contract: {exc}\n")
        return 1

    errors = collect_projection_errors(root, contract)
    if errors:
        for error in errors:
            sys.stderr.write(f"python-support-contract: {error}\n")
        return 1

    if args.github_output is not None:
        matrix = json.dumps(native_ci_matrix(contract), separators=(",", ":"), sort_keys=True)
        with args.github_output.open("a", encoding="utf-8") as stream:
            stream.write(f"native-matrix={matrix}\n")

    minimum = contract["support"]["minimum_python"]
    maximum = contract["support"]["maximum_tested_python"]
    sys.stdout.write(f"python-support-contract: OK (Python {minimum}-{maximum}, native py37 on Linux + Windows)\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
