#!/usr/bin/env python3
"""Classify GitHub Actions job receipts without mistaking queue stalls for code failures.

Authoritative inputs are the GitHub Actions REST job receipt and Check
annotations: ``runner_id`` / ``runner_name``, step count, timestamps, and
optional acquisition annotations. A job that never got a runner and executed
zero steps is an infrastructure admission failure; a job that executed steps
and failed is a code/test failure; anything else stays ``unknown``.

This report is diagnostic only. It never changes the hard validation gate:
the exact source revision must still pass every required job.
"""

from __future__ import annotations

import argparse
from datetime import datetime
import json
from pathlib import Path
import sys
from typing import Any
from typing import Mapping
from typing import Sequence

RUNNER_UNASSIGNED = "runner_unassigned"
EXECUTED_FAILURE = "executed_failure"
UNKNOWN = "unknown"
ACQUISITION_MARKERS = (
    "runner",
    "capacity",
    "queued",
    "no runner",
    "unavailable",
)


def _parse_timestamp(value: Any) -> datetime | None:
    if not isinstance(value, str) or not value:
        return None
    text = value.replace("Z", "+00:00")
    try:
        return datetime.fromisoformat(text)
    except ValueError:
        return None


def _elapsed_seconds(start: Any, end: Any) -> float | None:
    started = _parse_timestamp(start)
    completed = _parse_timestamp(end)
    if started is None or completed is None:
        return None
    seconds = (completed - started).total_seconds()
    return seconds if seconds >= 0 else None


def _is_runner_assigned(job: Mapping[str, Any]) -> bool | None:
    runner_id = job.get("runner_id")
    runner_name = job.get("runner_name")
    if isinstance(runner_id, int) and runner_id > 0:
        return True
    if isinstance(runner_name, str) and runner_name.strip():
        return True
    if "runner_id" in job and runner_id in (0, None) and "runner_name" in job and runner_name in ("", None):
        return False
    return None


def _has_acquisition_annotation(job: Mapping[str, Any]) -> bool:
    for annotation in job.get("annotations", []) or []:
        if not isinstance(annotation, Mapping):
            continue
        message = str(annotation.get("message", "")).lower()
        if any(marker in message for marker in ACQUISITION_MARKERS):
            return True
    return False


def classify_job(job: Mapping[str, Any]) -> dict[str, Any]:
    """Classify one GitHub Actions job receipt and separate queue vs execution time."""
    if not isinstance(job, Mapping):
        raise TypeError("job receipt must be a mapping")

    steps = job.get("steps")
    if not isinstance(steps, list):
        raise ValueError("job receipt must contain a steps list")
    step_count = len(steps)
    conclusion = job.get("conclusion")
    assigned = _is_runner_assigned(job)
    queue_seconds = _elapsed_seconds(job.get("created_at"), job.get("started_at"))
    elapsed_seconds = _elapsed_seconds(job.get("started_at"), job.get("completed_at"))
    annotation = _has_acquisition_annotation(job)

    report: dict[str, Any] = {
        "id": job.get("id"),
        "name": job.get("name"),
        "conclusion": conclusion,
        "classification": UNKNOWN,
        "runner_assigned": assigned,
        "step_count": step_count,
        "queue_seconds": queue_seconds,
        "elapsed_seconds": elapsed_seconds,
        "acquisition_annotation": annotation,
    }

    if conclusion not in ("cancelled", "failure", "timed_out"):
        return report
    # GitHub sets started_at to the queue timestamp for unassigned jobs, so
    # queue_seconds is 0 there and elapsed_seconds is the time spent unqueued
    # before cancellation. Both are reported separately and never summed.
    if assigned is False and step_count == 0 and conclusion == "cancelled" and annotation:
        report["classification"] = RUNNER_UNASSIGNED
    elif assigned is True and step_count > 0:
        report["classification"] = EXECUTED_FAILURE
    return report


def classify_run(jobs: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
    """Classify a run's job receipts and its overall failure attribution."""
    if not isinstance(jobs, (list, tuple)):
        raise TypeError("jobs must be a sequence of job receipts")
    classified = [classify_job(job) for job in jobs]
    failed = [item for item in classified if item["classification"] != UNKNOWN]
    runner_failures = [item for item in failed if item["classification"] == RUNNER_UNASSIGNED]
    executed_failures = [item for item in failed if item["classification"] == EXECUTED_FAILURE]
    unknown_failures = [
        item
        for item in classified
        if item["classification"] == UNKNOWN and item["conclusion"] not in ("success", "skipped", "neutral")
    ]
    if executed_failures:
        attribution = "code_or_unknown"
    elif unknown_failures:
        attribution = UNKNOWN
    elif runner_failures:
        attribution = "runner_unavailable"
    elif not classified:
        attribution = UNKNOWN
    else:
        attribution = "passed"
    return {
        "attribution": attribution,
        "runner_unassigned": runner_failures,
        "executed_failures": executed_failures,
        "unknown_failures": unknown_failures,
        "jobs": classified,
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Print the diagnostic classification for a GitHub Actions jobs receipt."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--jobs",
        type=Path,
        help="JSON file containing a GitHub Actions jobs list (default: stdin)",
    )
    parser.add_argument("--format", choices=("text", "json"), default="text")
    args = parser.parse_args(argv)
    raw = args.jobs.read_text(encoding="utf-8") if args.jobs else sys.stdin.read()
    payload = json.loads(raw)
    jobs = payload["jobs"] if isinstance(payload, Mapping) and "jobs" in payload else payload
    report = classify_run(jobs)
    if args.format == "json":
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        for job in report["jobs"]:
            if job["classification"] != UNKNOWN or job["conclusion"] not in ("success", "skipped", "neutral"):
                print(
                    f"{job['name']}: {job['classification']} "
                    f"(conclusion={job['conclusion']}, runner_assigned={job['runner_assigned']}, "
                    f"steps={job['step_count']}, queue_seconds={job['queue_seconds']}, "
                    f"elapsed_seconds={job['elapsed_seconds']})"
                )
        print(f"attribution: {report['attribution']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
