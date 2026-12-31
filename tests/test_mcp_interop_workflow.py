"""Keep the pinned modern SDK check in the required full Linux lane."""

from __future__ import annotations

from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[1]
CI_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "ci.yml"


def _rust_check_step(name: str) -> dict:
    steps = yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))["jobs"]["rust-check"]["steps"]
    return next(step for step in steps if step.get("name") == name)


def test_modern_sdk_gate_is_explicit_bounded_and_keeps_normal_rust_tests():
    step = _rust_check_step("MCP 2026 official SDK interoperability")
    assert step["if"] == "matrix.rust-validation == 'full' && fromJSON(needs.plan.outputs.checks).http"
    assert step["timeout-minutes"] == 15
    assert step["env"]["DCC_MCP_SDK_SMOKE"] == "1"
    assert not step.get("continue-on-error")
    run = step["run"]
    assert "vx npm --prefix tests/interop/mcp-2026 ci --ignore-scripts" in run
    assert "vx node tests/interop/mcp-2026/request-oracle.mjs" in run
    assert "--no-default-features --features mcp-2026-07-28" in run
    for target in ("stateless_response_contract", "stateless_request_boundary", "stateless_param_headers"):
        assert f"--test {target}" in run

    rust_tests = _rust_check_step("Rust tests")
    assert rust_tests["if"] == "matrix.rust-validation == 'full'"
    assert rust_tests["shell"] == "bash"
    assert not rust_tests.get("continue-on-error")
    assert "set -o pipefail" in rust_tests["run"]
    assert "vx just test-rust 2>&1 | tee rust-test-results.log" in rust_tests["run"]


def test_rust_terminal_diagnostics_preserve_names_without_enabling_success_output():
    env = _rust_check_step("Rust tests")["env"]
    assert env["NEXTEST_FINAL_STATUS_LEVEL"] == "all"
    assert "NEXTEST_SUCCESS_OUTPUT" not in env
    assert "NEXTEST_RETRIES" not in env

    artifact = _rust_check_step("Upload Rust test diagnostics")
    assert artifact["if"] == "failure() && matrix.rust-validation == 'full'"
    assert artifact["with"]["path"] == "rust-test-results.log"
    assert artifact["with"]["retention-days"] == 3


def test_parameter_sdk_script_has_bounded_deadline_and_pinned_public_client():
    script = (REPO_ROOT / "tests/interop/mcp-2026/param-client.mjs").read_text(encoding="utf-8")
    assert "30_000" in script
    assert "process.exit(1)" in script
    assert "@modelcontextprotocol/client" in script
    assert "toolDefinition: definition" in script
    assert "Mcp-Param-Tenant" in script
