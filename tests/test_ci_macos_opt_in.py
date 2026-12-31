"""Contract tests for PR-level macOS runner opt-in in .github/workflows/ci.yml."""

from __future__ import annotations

import json
from pathlib import Path
import re

import pytest

yaml = pytest.importorskip("yaml")

REPO_ROOT = Path(__file__).resolve().parent.parent
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"

# The three matrices whose macOS lanes are gated on non-PR events / ci:macos.
GATED_MATRIX_PATHS = (
    ("rust-check", "include"),
    ("build-wheel", "os"),
    ("python-test", "include"),
)

# Expected matrix entries on a normal PR (without ci:macos) and with opt-in.
NORMAL_MATRICES = {
    "rust-check": [
        {"os": "ubuntu-latest", "rust-validation": "full"},
        {"os": "windows-latest", "rust-validation": "smoke"},
    ],
    "build-wheel": ["ubuntu-latest", "windows-2022"],
    "python-test": [
        {"os": "ubuntu-24.04", "python-version": "3.8", "wheel_os": "ubuntu-latest"},
        {"os": "ubuntu-latest", "python-version": "3.10", "wheel_os": "ubuntu-latest"},
        {"os": "ubuntu-latest", "python-version": "3.13", "wheel_os": "ubuntu-latest"},
        {"os": "ubuntu-latest", "python-version": "3.14", "wheel_os": "ubuntu-latest"},
        {"os": "windows-2022", "python-version": "3.8", "wheel_os": "windows-2022"},
        {"os": "windows-2022", "python-version": "3.14", "wheel_os": "windows-2022"},
    ],
}
OPT_IN_MATRICES = {
    "rust-check": [
        {"os": "ubuntu-latest", "rust-validation": "full"},
        {"os": "windows-latest", "rust-validation": "smoke"},
        {"os": "macos-latest", "rust-validation": "smoke"},
    ],
    "build-wheel": ["ubuntu-latest", "windows-2022", "macos-latest"],
    "python-test": [
        *NORMAL_MATRICES["python-test"],
        {"os": "macos-latest", "python-version": "3.8", "wheel_os": "macos-latest"},
        {"os": "macos-latest", "python-version": "3.14", "wheel_os": "macos-latest"},
    ],
}

_EXPRESSION = re.compile(r"^\$\{\{\s*(.+?)\s*\}\}$")
_JSON_LITERAL = re.compile(r"'(\[.*?\])'")
_GUARD = "(github.event_name != 'pull_request' || contains(github.event.pull_request.labels.*.name, 'ci:macos'))"


def _load_workflow() -> dict:
    data = yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))
    assert isinstance(data, dict)
    return data


def _eval_matrix_expression(expression: str, event_name: str, has_ci_macos: bool, suite: bool = True) -> object:
    """Evaluate the workflow's fromJSON(cond && 'json' || 'json') expression."""
    match = _EXPRESSION.match(expression)
    assert match is not None, f"matrix must be a GitHub Actions expression: {expression!r}"
    body = match.group(1)
    assert body.startswith("fromJSON(") and body.endswith(")"), body
    inner = body[len("fromJSON(") : -1]
    prefix = "!fromJSON(needs.plan.outputs.checks).suite && "
    if inner.startswith(prefix):
        reduced, _, inner = inner[len(prefix) :].partition(" || ")
        if not suite:
            return json.loads(reduced.strip("'"))
    assert inner.startswith(_GUARD + " && "), f"unexpected macOS opt-in guard: {inner!r}"
    rest = inner[len(_GUARD) + len(" && ") :]
    true_literal, separator, false_literal = rest.partition(" || ")
    assert separator == " || ", f"unexpected fromJSON expression: {inner!r}"
    chosen = true_literal if (event_name != "pull_request" or has_ci_macos) else false_literal
    literal_match = _JSON_LITERAL.fullmatch(chosen.strip())
    assert literal_match is not None, f"unexpected matrix literal: {chosen!r}"
    return json.loads(literal_match.group(1))


def test_ci_workflow_does_not_trigger_on_label_events() -> None:
    workflow = _load_workflow()
    # GitHub adds opened/synchronize/reopened for pull_request when types is omitted;
    # adding labeled would rerun the entire workflow for every unrelated PR label.
    assert "labeled" not in workflow[True].get("pull_request", {}).get("types", [])
    assert workflow["concurrency"]["cancel-in-progress"] == "${{ github.event_name == 'pull_request' }}"


@pytest.mark.parametrize(
    ("event_name", "has_ci_macos", "expected"),
    [
        ("pull_request", False, NORMAL_MATRICES),
        ("pull_request", True, OPT_IN_MATRICES),
        ("push", False, OPT_IN_MATRICES),
        ("workflow_dispatch", False, OPT_IN_MATRICES),
    ],
)
def test_macos_matrix_lanes_are_gated_by_label_and_event(
    event_name: str, has_ci_macos: bool, expected: dict[str, object]
) -> None:
    workflow = _load_workflow()
    jobs = workflow["jobs"]
    for job_name, key in GATED_MATRIX_PATHS:
        actual = _eval_matrix_expression(jobs[job_name]["strategy"]["matrix"][key], event_name, has_ci_macos)
        assert actual == expected[job_name], job_name


def test_changed_test_modules_use_only_the_matching_linux_wheel():
    jobs = _load_workflow()["jobs"]
    expected = {
        "build-wheel": ["ubuntu-latest"],
        "python-test": [{"os": "ubuntu-latest", "python-version": "3.14", "wheel_os": "ubuntu-latest"}],
    }
    for job, key in GATED_MATRIX_PATHS[1:]:
        expression = jobs[job]["strategy"]["matrix"][key]
        assert _eval_matrix_expression(expression, "push", False, suite=False) == expected[job]
