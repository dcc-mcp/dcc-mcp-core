"""Invariants for the committed unified skill audit report.

The parent audit acceptance requires one artifact that merges static scan,
per-finding conclusions and task-chain evidence, with before/after retained.
The baseline report alone has findings with no conclusion; this test pins the
properties that stop a future regeneration from silently dropping them.
"""

from __future__ import annotations

import json
from pathlib import Path

REPO_ROOT = Path(__file__).parents[1]
REPORT = REPO_ROOT / "benchmarks" / "skills" / "skill-audit-report.json"
BASELINE = REPO_ROOT / "benchmarks" / "skills" / "skill-audit-baseline.json"
TASK_CHAIN_AFTER = REPO_ROOT / "benchmarks" / "skills" / "skill-task-chain-after.json"


def _load(path):
    with path.open("r", encoding="utf-8") as handle:
        return json.load(handle)


def test_report_covers_every_baseline_finding():
    baseline = _load(BASELINE)
    report = _load(REPORT)
    keys = {(f["path"], f["evidence"]) for f in report["findings"]}
    for finding in baseline["findings"]:
        assert (finding["path"], finding["evidence"]) in keys


def test_every_finding_is_adjudicated():
    report = _load(REPORT)
    for finding in report["findings"]:
        assert finding["verdict"] != "unadjudicated", finding["path"]
        assert finding["affected_files"], finding["path"]
        assert finding["change"].strip(), finding["path"]
    assert report["finding_summary"]["unresolved"] == 0


def test_report_keeps_task_chain_before_after():
    report = _load(REPORT)
    task_chain = report["task_chain"]
    assert task_chain["fixture_runs"] == 12
    assert task_chain["before_after"]["groups"]
    for group in task_chain["before_after"]["groups"].values():
        for metric in group.values():
            assert "before" in metric
            assert "after" in metric
    # Host/HTTP-dependent metrics stay explicit rather than becoming zero.
    assert set(task_chain["not_measured"]) >= {
        "licensed_host_acceptance",
        "gateway_rest_round_trip_ms",
        "desktop_automation_success_rate",
    }


def test_task_chain_after_matches_committed_measurement():
    report = _load(REPORT)
    measured = _load(TASK_CHAIN_AFTER)
    assert report["task_chain"]["fixture_runs"] == measured["fixture_runs"]
    assert set(report["task_chain"]["groups"]) == set(measured["groups"])


def test_static_before_after_retained():
    report = _load(REPORT)
    assert report["static"]["before"]["fixture_count"] == 0
    assert report["static"]["after"]["broken_or_missing_contracts"] == 0
