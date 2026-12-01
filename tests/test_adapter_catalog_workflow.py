"""Policy tests for the scheduled adapter catalog promotion workflow."""

from __future__ import annotations

import copy
from pathlib import Path

from scripts.ci import prepare_install_catalog as publisher
from scripts.ci import prepare_release_candidates as candidates

ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/update-adapter-catalog.yml"


def test_workflow_is_main_bound_and_opens_one_review_pr_without_auto_merge():
    text = WORKFLOW.read_text(encoding="utf-8")

    assert "github.repository == 'dcc-mcp/dcc-mcp-core'" in text
    assert "github.ref == 'refs/heads/main'" in text
    assert "automation/adapter-catalog-pins" in text
    assert "gh pr create" in text
    assert "gh pr edit" in text
    assert "--auto" not in text
    assert "gh pr merge" not in text
    assert "gh api" not in text


def test_workflow_fixes_both_git_identities_and_keeps_pr_token_out_of_artifacts():
    text = WORKFLOW.read_text(encoding="utf-8")

    assert "GIT_AUTHOR_NAME: loonghao" in text
    assert "GIT_AUTHOR_EMAIL: hal.long@outlook.com" in text
    assert "GIT_COMMITTER_NAME: loonghao" in text
    assert "GIT_COMMITTER_EMAIL: hal.long@outlook.com" in text
    assert text.count("${{ secrets.PERSONAL_ACCESS_TOKEN }}") == 1
    assert "echo ${{ secrets.PERSONAL_ACCESS_TOKEN }}" not in text


def test_workflow_limits_credentials_and_pins_artifact_actions():
    workflow = publisher._load_document(WORKFLOW.read_text(encoding="utf-8"))
    assert workflow["permissions"] == {"contents": "read"}

    steps = workflow["jobs"]["refresh"]["steps"]
    checkout = next(step for step in steps if step.get("name") == "Check out the exact main revision")
    assert checkout["uses"] == "actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803"
    assert checkout["with"] == {"ref": "${{ github.sha }}", "persist-credentials": False}

    discovery = next(step for step in steps if step.get("name") == "Build verified candidate catalog bytes")
    assert discovery["env"] == {"GITHUB_TOKEN": "${{ github.token }}"}

    upload = next(step for step in steps if step.get("name") == "Upload verification receipt")
    assert upload["uses"] == "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9"

    promotion = next(step for step in steps if step.get("name") == "Reconcile one review PR")
    assert promotion["env"]["GH_TOKEN"] == "${{ secrets.PERSONAL_ACCESS_TOKEN }}"
    assert 'credential_file="$(mktemp)"' in promotion["run"]
    assert 'export GIT_CONFIG_VALUE_1="store --file=${credential_file}"' in promotion["run"]


def test_workflow_reuses_verified_evidence_and_rejects_unreviewed_paths():
    text = WORKFLOW.read_text(encoding="utf-8")

    assert "pypi-attestations==0.0.32" in text
    assert "scripts/ci/update_adapter_catalog.py" in text
    assert "prepare_install_catalog.py" not in text  # the helper calls its owned preflight directly
    assert text.find("docs/guide/adapter-compatibility-matrix.md") >= 0
    assert "docs/adapter-coverage.json" in text
    assert "unexpected path" in text
    assert "hashFiles(format(" not in text
    assert "id: verification-receipt" in text
    assert "steps.verification-receipt.outputs.available == 'true'" in text
    assert "--max-workers 6" in text
    assert "--discovery-timeout-seconds 1200" in text
    assert "publisher_preflight: failed" in (ROOT / "docs/guide/adapter-release-index.md").read_text(encoding="utf-8")


def test_workflow_cleans_stale_pr_only_after_a_valid_receipt_and_outside_dry_run():
    workflow = publisher._load_document(WORKFLOW.read_text(encoding="utf-8"))
    reconciliation = next(
        step for step in workflow["jobs"]["refresh"]["steps"] if step.get("name") == "Reconcile one review PR"
    )

    condition = reconciliation["if"]
    assert "always()" in condition
    assert "inputs.dry_run == false" in condition
    assert "steps.verification-receipt-schema.outcome == 'success'" in condition
    assert "steps.upload-verification-receipt.outcome == 'success'" in condition
    assert "gh pr close" in reconciliation["run"]
    assert "git diff --quiet" in reconciliation["run"]
    assert reconciliation["run"].find("git diff --quiet") < reconciliation["run"].find("git push")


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
