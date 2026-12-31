"""Policy tests for the scheduled adapter catalog promotion workflow."""

from __future__ import annotations

import copy
from pathlib import Path

from scripts.ci import prepare_install_catalog as publisher
from scripts.ci import prepare_release_candidates as candidates

ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/update-adapter-catalog.yml"


def _workflow() -> dict:
    return publisher._load_document(WORKFLOW.read_text(encoding="utf-8"))


def _steps() -> list[dict]:
    return _workflow()["jobs"]["refresh"]["steps"]


def _step(steps: list[dict], name: str) -> dict:
    return next(step for step in steps if step.get("name") == name)


def test_workflow_is_main_bound_and_opens_one_review_pr_without_auto_merge():
    workflow = _workflow()
    assert workflow["jobs"]["refresh"]["if"] == (
        "github.repository == 'dcc-mcp/dcc-mcp-core' && github.ref == 'refs/heads/main'"
    )
    steps = workflow["jobs"]["refresh"]["steps"]
    all_runs = "\n".join(s.get("run", "") for s in steps)
    run = _step(steps, "Reconcile one review PR")["run"]
    assert all(s in run for s in ('branch="automation/adapter-catalog-pins"', "gh pr create", "gh pr edit"))
    assert all(s not in all_runs for s in ("--auto", "gh pr merge", "gh api"))


def test_workflow_fixes_both_git_identities_and_keeps_pr_token_out_of_artifacts():
    steps = _steps()
    env = _step(steps, "Reconcile one review PR")["env"]
    assert (env["GIT_AUTHOR_NAME"], env["GIT_AUTHOR_EMAIL"]) == ("loonghao", "hal.long@outlook.com")
    assert (env["GIT_COMMITTER_NAME"], env["GIT_COMMITTER_EMAIL"]) == ("loonghao", "hal.long@outlook.com")
    refs = [(s["name"], k, v) for s in steps for k, v in s.get("env", {}).items() if "PERSONAL_ACCESS_TOKEN" in str(v)]
    assert refs == [("Reconcile one review PR", "GH_TOKEN", "${{ secrets.PERSONAL_ACCESS_TOKEN }}")]
    assert all("PERSONAL_ACCESS_TOKEN" not in s.get("run", "") for s in steps)


def test_workflow_limits_credentials_and_pins_artifact_actions():
    workflow = _workflow()
    steps = workflow["jobs"]["refresh"]["steps"]
    checkout = _step(steps, "Check out the exact main revision")
    promotion = _step(steps, "Reconcile one review PR")
    assert workflow["permissions"] == {"contents": "read"}
    assert checkout["uses"] == "actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803"
    assert checkout["with"] == {"ref": "${{ github.sha }}", "persist-credentials": False}
    assert _step(steps, "Build verified candidate catalog bytes")["env"] == {"GITHUB_TOKEN": "${{ github.token }}"}
    assert _step(steps, "Upload verification receipt")["uses"] == (
        "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9"
    )
    assert promotion["env"]["GH_TOKEN"] == "${{ secrets.PERSONAL_ACCESS_TOKEN }}"
    assert 'credential_file="$(mktemp)"' in promotion["run"]
    assert 'export GIT_CONFIG_VALUE_1="store --file=${credential_file}"' in promotion["run"]


def test_workflow_reuses_verified_evidence_and_rejects_unreviewed_paths():
    steps = _steps()
    build_run = _step(steps, "Build verified candidate catalog bytes")["run"]
    paths_run = _step(steps, "Verify only reviewed paths changed")["run"]
    assert "pypi-attestations==0.0.32" in _step(steps, "Install bounded verification tools")["run"]
    assert all(
        s in build_run
        for s in ("scripts/ci/update_adapter_catalog.py", "--max-workers 6", "--discovery-timeout-seconds 1200")
    )
    assert all("prepare_install_catalog.py" not in s.get("run", "") for s in steps)
    assert all(
        s in paths_run
        for s in ("docs/guide/adapter-compatibility-matrix.md", "docs/adapter-coverage.json", "unexpected path")
    )
    assert _step(steps, "Detect verification receipt")["id"] == "verification-receipt"
    assert "steps.verification-receipt.outputs.available == 'true'" in _step(steps, "Validate the receipt schema")["if"]
    assert "hashFiles(format(" not in "\n".join(str(s.get("if", "")) for s in steps)
    assert "publisher_preflight: failed" in (ROOT / "docs/guide/adapter-release-index.md").read_text(encoding="utf-8")


def test_workflow_cleans_stale_pr_only_after_a_valid_receipt_and_outside_dry_run():
    step = _step(_steps(), "Reconcile one review PR")
    assert all(
        s in step["if"]
        for s in (
            "always()",
            "inputs.dry_run == false",
            "steps.verification-receipt-schema.outcome == 'success'",
            "steps.upload-verification-receipt.outcome == 'success'",
        )
    )
    assert "gh pr close" in step["run"]
    assert 0 <= step["run"].find("git diff --quiet") < step["run"].find("git push")


def test_automatic_sources_bind_every_pip_catalog_entry():
    index = publisher._load_document((ROOT / "compatibility/adapter-release-index.json").read_text(encoding="utf-8"))
    catalog = publisher._load_document((ROOT / "dcc-mcp-catalog.yml").read_text(encoding="utf-8"))

    bindings = {source["name"] for source in index["sources"]}
    automatic = {source["name"] for source in index["sources"] if source.get("automatic") is True}
    installable = {entry["name"] for entry in catalog["entries"] if entry.get("install", {}).get("type") == "pip"}
    assert bindings == installable
    assert automatic <= installable
    assert all("version" not in source and "sha256" not in source for source in index["sources"])
    assert {source["name"] for source, _, active in candidates._sources(index, catalog) if active} == automatic

    disabled = copy.deepcopy(index)
    freecad = next(source for source in disabled["sources"] if source["name"] == "dcc-mcp-freecad")
    freecad["automatic"] = False
    validated = candidates._sources(disabled, catalog)
    exclusions = candidates._automation_exclusions(catalog, validated)
    assert "dcc-mcp-freecad" not in {source["name"] for source, _, active in validated if active}
    assert {"name": "dcc-mcp-freecad", "reason": "automatic_pin_disabled"} in exclusions
