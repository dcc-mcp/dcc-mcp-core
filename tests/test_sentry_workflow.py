"""CI contract for the bounded real-ingest Sentry probe."""

from __future__ import annotations

from pathlib import Path
import re

import yaml

CI_WORKFLOW = Path(__file__).resolve().parents[1] / ".github" / "workflows" / "ci.yml"


def _sentry_e2e_job() -> dict:
    return yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))["jobs"]["sentry-e2e"]


def _sentry_e2e_command() -> str:
    return next(s for s in _sentry_e2e_job()["steps"] if s.get("name") == "Run Sentry real-ingest E2E")["run"]


def test_sentry_real_ingest_job_has_bounded_process_and_job_deadlines() -> None:
    assert _sentry_e2e_job()["timeout-minutes"] == 20
    command = _sentry_e2e_command()
    assert "timeout --signal=TERM --kill-after=60s 15m" in command
    assert "sentry_real_ingest_e2e" in command


def test_sentry_real_ingest_job_requires_the_target_test_to_run() -> None:
    command = _sentry_e2e_command()

    # The test is nested under `sentry_init::tests`; a bare selector can
    # produce a green cargo-test exit status while running zero tests.
    assert "sentry_init::tests::sentry_real_ingest_e2e" in command
    assert re.search(r"grep\s+-Eq\s+['\"]running \[1-9\]\[0-9\]\* tests?", command)
    assert "exit 1" in command
