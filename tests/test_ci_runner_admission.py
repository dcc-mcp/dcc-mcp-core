"""Regression tests for classifying hosted runner admission vs executed failures."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys

import pytest
from scripts.ci.classify_ci_runner_admission import EXECUTED_FAILURE
from scripts.ci.classify_ci_runner_admission import RUNNER_UNASSIGNED
from scripts.ci.classify_ci_runner_admission import UNKNOWN
from scripts.ci.classify_ci_runner_admission import classify_job
from scripts.ci.classify_ci_runner_admission import classify_run

ROOT = Path(__file__).resolve().parents[1]


def _job(**overrides):
    job = {
        "id": 164572438209,
        "name": "Python 3.7 native (macos-x86_64)",
        "conclusion": "cancelled",
        "created_at": "2027-01-01T13:31:23Z",
        "started_at": "2027-01-01T13:31:23Z",
        "completed_at": "2027-01-01T13:46:25Z",
        "runner_id": 0,
        "runner_name": "",
        "steps": [],
        "annotations": [],
    }
    job.update(overrides)
    return job


def test_runner_unassigned_with_zero_steps_and_acquisition_annotation_is_infrastructure_not_code():
    annotated = classify_job(_job(annotations=[{"message": "macOS arm64 capacity constraints"}]))
    assert annotated["classification"] == RUNNER_UNASSIGNED
    assert annotated["runner_assigned"] is False
    assert annotated["step_count"] == 0
    assert annotated["queue_seconds"] == 0.0
    assert annotated["elapsed_seconds"] == 902.0
    assert annotated["acquisition_annotation"] is True

    # A zero-step cancelled job without an acquisition annotation may be a
    # manual cancel or concurrency cancel, so it stays unknown.
    assert classify_job(_job())["classification"] == UNKNOWN


def test_executed_failure_and_unknown_are_never_dismissed_as_infrastructure():
    executed = classify_job(
        _job(
            conclusion="failure",
            runner_id=1000547486,
            runner_name="GitHub Actions 1000547486",
            steps=[{"name": "Run tests", "conclusion": "failure"}],
        )
    )
    assert executed["classification"] == EXECUTED_FAILURE

    # A cancelled job that reached a runner but ran no steps has no attribution.
    assert classify_job(_job(runner_id=1000547486, runner_name="runner", steps=[]))["classification"] == UNKNOWN
    # A zero-step cancelled job with no acquisition annotation stays unknown.
    assert classify_job(_job(conclusion="cancelled"))["classification"] == UNKNOWN
    # Successful jobs are not failures.
    assert (
        classify_job(_job(conclusion="success", runner_id=1, runner_name="r", steps=[{}]))["classification"] == UNKNOWN
    )
    # An unassigned job that fails without cancellation or annotation stays unknown.
    assert (
        classify_job(_job(conclusion="failure", annotations=[{"message": "compiler error"}]))["classification"]
        == UNKNOWN
    )
    # Incomplete receipts cannot be attributed to runner capacity.
    partial = _job(annotations=[{"message": "no runner capacity"}])
    del partial["runner_id"]
    assert classify_job(partial)["classification"] == UNKNOWN


def test_run_attribution_preserves_the_hard_gate_and_reports_queue_vs_execution():
    annotation = [{"message": "runner acquisition failed: macOS arm64 capacity constraints"}]
    cancelled_queue = _job(annotations=annotation)
    cancelled_py38 = _job(
        id=164575138936,
        name="Test (macos-latest, py3.8)",
        created_at="2027-01-01T13:39:08Z",
        started_at="2027-01-01T13:39:08Z",
        completed_at="2027-01-01T13:54:29Z",
        annotations=annotation,
    )
    aggregate = _job(
        id=164577723988,
        name="Python 3.7 compatibility",
        conclusion="failure",
        created_at="2027-01-01T13:46:25Z",
        started_at="2027-01-01T13:46:32Z",
        completed_at="2027-01-01T13:46:36Z",
        runner_id=1000000001,
        runner_name="GitHub Actions 1000000001",
        steps=[
            {"name": "Set up job", "conclusion": "success"},
            {"name": "Require every Python 3.7 gate", "conclusion": "failure"},
        ],
    )
    report = classify_run([cancelled_queue, cancelled_py38, aggregate])
    assert report["attribution"] == "code_or_unknown"
    assert [job["name"] for job in report["runner_unassigned"]] == [cancelled_queue["name"], cancelled_py38["name"]]
    assert [job["name"] for job in report["executed_failures"]] == [aggregate["name"]]
    assert report["unknown_failures"] == []
    assert classify_run([cancelled_py38])["attribution"] == "runner_unavailable"

    # An empty, still running, or otherwise unrecognized run must fail closed.
    assert classify_run([])["attribution"] == UNKNOWN
    assert classify_run([_job(conclusion=None)])["attribution"] == UNKNOWN
    assert classify_run([_job(conclusion="action_required")])["attribution"] == UNKNOWN

    # A passing exact-head run never claims an infrastructure failure.
    passed = classify_run([_job(conclusion="success", runner_id=1000547486, runner_name="r", steps=[{}])])
    assert passed["attribution"] == "passed"
    skipped = classify_run([_job(conclusion="skipped")])
    assert skipped["attribution"] == "passed"


def test_malformed_receipts_fail_closed():
    with pytest.raises(TypeError, match="mapping"):
        classify_job(None)
    with pytest.raises(TypeError, match="sequence"):
        classify_run("not-a-sequence")
    with pytest.raises(ValueError, match="steps list"):
        classify_job({"steps": "not-a-list"})


def test_cli_reads_jobs_json_from_stdin(tmp_path: Path):
    jobs = [_job(annotations=[{"message": "runner acquisition failed: macOS arm64 capacity"}])]
    result = subprocess.run(
        [sys.executable, "-m", "scripts.ci.classify_ci_runner_admission", "--format", "json"],
        input=json.dumps({"jobs": jobs}),
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=True,
    )
    report = json.loads(result.stdout)
    assert report["attribution"] == "runner_unavailable"
    assert report["runner_unassigned"][0]["classification"] == RUNNER_UNASSIGNED

    text_result = subprocess.run(
        [sys.executable, "-m", "scripts.ci.classify_ci_runner_admission"],
        input=json.dumps({"jobs": [_job(conclusion=None)]}),
        capture_output=True,
        text=True,
        cwd=ROOT,
        check=True,
    )
    assert "Python 3.7 native (macos-x86_64): unknown (conclusion=None" in text_result.stdout
    assert "attribution: unknown" in text_result.stdout
