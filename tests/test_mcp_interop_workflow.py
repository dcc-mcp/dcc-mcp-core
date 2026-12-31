"""CI workflow contracts for MCP 2026 interop, Rust tests, and Sentry E2E."""

from __future__ import annotations

from pathlib import Path
import re

import yaml

REPO_ROOT = Path(__file__).resolve().parents[1]
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"


def _ci_jobs() -> dict:
    return yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))["jobs"]


def _job_step(job_id: str, name: str) -> dict:
    return next(step for step in _ci_jobs()[job_id]["steps"] if step.get("name") == name)


def test_modern_sdk_gate_is_explicit_bounded_and_keeps_normal_rust_tests():
    step = _job_step("rust-check", "MCP 2026 official SDK interoperability")
    assert step["if"] == "matrix.rust-validation == 'full' && fromJSON(needs.plan.outputs.checks).http"
    assert step["timeout-minutes"] == 15
    assert step["env"]["DCC_MCP_SDK_SMOKE"] == "1"
    assert not step.get("continue-on-error")
    run = step["run"]
    assert all(
        s in run
        for s in (
            "vx npm --prefix tests/interop/mcp-2026 ci --ignore-scripts",
            "vx node tests/interop/mcp-2026/request-oracle.mjs",
            "--no-default-features --features mcp-2026-07-28",
            "--test stateless_response_contract",
            "--test stateless_request_boundary",
            "--test stateless_param_headers",
        )
    )

    rust_tests = _job_step("rust-check", "Rust tests")
    assert rust_tests["if"] == "matrix.rust-validation == 'full'"
    assert rust_tests["shell"] == "bash"
    assert not rust_tests.get("continue-on-error")
    assert "set -o pipefail" in rust_tests["run"]
    assert "vx just test-rust 2>&1 | tee rust-test-results.log" in rust_tests["run"]


def test_rust_terminal_diagnostics_preserve_names_without_enabling_success_output():
    env = _job_step("rust-check", "Rust tests")["env"]
    assert env["NEXTEST_FINAL_STATUS_LEVEL"] == "all"
    assert "NEXTEST_SUCCESS_OUTPUT" not in env
    assert "NEXTEST_RETRIES" not in env

    artifact = _job_step("rust-check", "Upload Rust test diagnostics")
    assert artifact["if"] == "failure() && matrix.rust-validation == 'full'"
    assert artifact["with"]["path"] == "rust-test-results.log"
    assert artifact["with"]["retention-days"] == 3


def test_parameter_sdk_script_has_bounded_deadline_and_pinned_public_client():
    script = (REPO_ROOT / "tests/interop/mcp-2026/param-client.mjs").read_text(encoding="utf-8")
    for token in (
        "30_000",
        "process.exit(1)",
        "@modelcontextprotocol/client",
        "toolDefinition: definition",
        "Mcp-Param-Tenant",
    ):
        assert token in script


def test_sentry_real_ingest_job_has_bounded_deadlines_and_requires_target_test():
    assert _ci_jobs()["sentry-e2e"]["timeout-minutes"] == 20
    command = _job_step("sentry-e2e", "Run Sentry real-ingest E2E")["run"]
    assert "timeout --signal=TERM --kill-after=60s 15m" in command
    # Nested under `sentry_init::tests`; a bare selector can exit 0 with zero tests run.
    assert "sentry_init::tests::sentry_real_ingest_e2e" in command
    assert re.search(r"grep\s+-Eq\s+['\"]running \[1-9\]\[0-9\]\* tests?", command)
    assert "exit 1" in command
