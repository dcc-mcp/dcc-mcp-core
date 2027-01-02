"""Release workflow structure tests."""

from __future__ import annotations

import re

from conftest import REPO_ROOT
from dcc_mcp_core import yaml_loads

RELEASE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release.yml"
PYPI_ACTION = "pypa/gh-action-pypi-publish"
GITHUB_RELEASE_ACTION = "softprops/action-gh-release@v3"
# The workflow SHA is reserved for sparse `.workflow-tools` checkouts; every
# packaged source tree must come from the immutable release tag.
IMMUTABLE_SOURCE_REF = "${{ needs.release-please.outputs.tag_name }}"
TOOLING_SOURCE_REF = "${{ github.workflow_sha }}"
CORE_BACKFILL_EXPRESSION = "github.event_name == 'workflow_dispatch' && inputs.release_tag != ''"
ASSETS_BACKFILL_GUARD = " && inputs.backfill_assets != true"
# The default GITHUB_TOKEN is refused on the release-update call that precedes
# every asset upload, so the release PAT is handed to the action instead.
GITHUB_RELEASE_TOKEN = "${{ secrets.PERSONAL_ACCESS_TOKEN || github.token }}"
REUSE_RELEASE_ASSETS_EXPRESSION = (
    "${{ github.event_name == 'workflow_dispatch' && inputs.release_tag != ''" + ASSETS_BACKFILL_GUARD + " }}"
)
# Assets are only ever replaced for the explicit asset backfill. A normal
# release must overwrite nothing, or the safety-net upload in
# publish-github-release-assets would delete and re-upload every asset the
# per-platform jobs just attached.
OVERWRITE_FILES_EXPRESSION = "${{ github.event_name == 'workflow_dispatch' && inputs.backfill_assets == true }}"


def _release_jobs() -> dict:
    workflow = yaml_loads(RELEASE_WORKFLOW.read_text(encoding="utf-8"))
    return workflow["jobs"]


def _uses_action(step: dict, action: str) -> bool:
    """Report whether ``step`` invokes ``action``, whatever ref pins it.

    The publish action moved from the mutable ``release/v1`` tag to an immutable
    commit SHA with a ``# v1.14.2`` trailing comment, so the ref is not a stable
    identifier to compare against.
    """
    uses = str(step.get("uses") or "")
    return uses.split("#", 1)[0].strip().startswith(f"{action}@")


def _pypi_steps(job: dict) -> list[dict]:
    return [step for step in job.get("steps", []) if _uses_action(step, PYPI_ACTION)]


def _github_release_steps(jobs: dict) -> list[dict]:
    return [step for job in jobs.values() for step in job.get("steps", []) if step.get("uses") == GITHUB_RELEASE_ACTION]


def _branch_body(script: str, condition: str) -> str:
    """Return the shell body guarded by ``if [`` ``condition`` `` ]; then``.

    The publish summary is one multi-line bash script, so asserting on the whole
    run string cannot tell a gate from a warning. This slices out the guarded
    block so a best-effort route can be distinguished from a blocking one.
    """
    lines = script.splitlines()
    header = f'if [ "{condition}" ]; then'
    start = next((index for index, line in enumerate(lines) if line.strip() == header), None)
    assert start is not None, f"no branch guarded by {condition!r}"
    indent = len(lines[start]) - len(lines[start].lstrip())
    for offset in range(start + 1, len(lines)):
        line = lines[offset]
        if line.strip() == "fi" and (len(line) - len(line.lstrip())) == indent:
            return "\n".join(lines[start + 1 : offset])
    raise AssertionError(f"branch guarded by {condition!r} has no closing 'fi'")


def test_release_workflow_preserves_existing_github_release_assets() -> None:
    """Assets are preserved by default and replaced only for an asset backfill.

    `softprops/action-gh-release@v3` silently skips any same-named asset when
    `overwrite_files` is false and still exits 0, so an unconditional false
    turns the opt-in backfill into a no-op that reports success while the
    release keeps its old bytes. An unconditional true is just as wrong: the
    safety-net upload would delete and re-upload every asset the per-platform
    jobs just attached.
    """
    # One upload step per asset-producing job: build-binaries and
    # build-semantic-wheels attach their own artefacts, and
    # publish-github-release-assets is the safety net.
    steps = _github_release_steps(_release_jobs())
    assert len(steps) == 3
    for step in steps:
        assert step["with"]["overwrite_files"] == OVERWRITE_FILES_EXPRESSION
        assert step["with"]["fail_on_unmatched_files"] is True


def test_release_workflow_uploads_assets_with_the_release_token() -> None:
    """Every Release upload must use the PAT, not the default GITHUB_TOKEN.

    softprops/action-gh-release@v3 starts each upload with
    PATCH /repos/{owner}/{repo}/releases/{release_id}. When the default token
    is refused there, the whole asset set is dropped while every build still
    reports success: v0.20.34 shipped with 0 assets.
    """
    steps = _github_release_steps(_release_jobs())
    assert len(steps) == 3
    for step in steps:
        assert step["with"]["token"] == GITHUB_RELEASE_TOKEN


def test_release_workflow_manual_backfill_reuses_core_release_assets() -> None:
    build_wheels = _release_jobs()["build-wheels"]
    assert (
        build_wheels["with"]["release-tag-name"] == "${{ inputs.release_tag || needs.release-please.outputs.tag_name }}"
    )
    assert build_wheels["with"]["reuse-release-assets"] == REUSE_RELEASE_ASSETS_EXPRESSION
    # Windows signing secrets are forwarded to the reusable build so public
    # release wheels are signed and verified fail-closed. Keep this as a dict
    # literal: the workflow-expression sync gate reads the pinned RELEASE_TOKEN
    # expression from this assertion via AST.
    assert build_wheels["secrets"] == {
        "RELEASE_TOKEN": "${{ secrets.PERSONAL_ACCESS_TOKEN }}",
        "WINDOWS_SIGNING_PROVIDER": "${{ secrets.WINDOWS_SIGNING_PROVIDER }}",
        "WINDOWS_SIGNING_PUBLISHER": "${{ secrets.WINDOWS_SIGNING_PUBLISHER }}",
        "WINDOWS_SIGNING_THUMBPRINT": "${{ secrets.WINDOWS_SIGNING_THUMBPRINT }}",
        "WINDOWS_SIGNING_TIMESTAMP_URL": "${{ secrets.WINDOWS_SIGNING_TIMESTAMP_URL }}",
        "WINDOWS_SIGNING_CERT_THUMBPRINT": "${{ secrets.WINDOWS_SIGNING_CERT_THUMBPRINT }}",
        "WINDOWS_SIGNING_MACHINE_STORE": "${{ secrets.WINDOWS_SIGNING_MACHINE_STORE }}",
        "WINDOWS_SIGNING_PFX_BASE64": "${{ secrets.WINDOWS_SIGNING_PFX_BASE64 }}",
        "WINDOWS_SIGNING_PFX_PASSWORD": "${{ secrets.WINDOWS_SIGNING_PFX_PASSWORD }}",
        "WINDOWS_SIGNING_REQUIRED": "${{ secrets.WINDOWS_SIGNING_REQUIRED }}",
    }


def test_release_checkouts_are_bound_to_the_immutable_tag() -> None:
    """Every source tree, metadata check and built artefact must come from the tag.

    A dispatch on `main` after a tag exists can otherwise build a newer workflow
    SHA while publishing it under the older tag. The workflow SHA may run the
    release CI, but the packaged source tree and every version/notes check are
    separately bound to the immutable release tag/commit.
    """
    jobs = _release_jobs()
    for job_id in (
        "build-admin-ui",
        "build-binaries",
        "build-semantic-wheels",
        "validate-release-notices",
        "validate-release-version",
        "document-release-notes-addendum",
    ):
        checkout = next(step for step in jobs[job_id]["steps"] if step.get("uses") == "actions/checkout@v6")
        assert checkout["with"]["ref"] == IMMUTABLE_SOURCE_REF

    assert jobs["build-wheels"]["with"]["checkout-ref"] == IMMUTABLE_SOURCE_REF


def test_asset_backfill_uses_current_workflow_only_for_tooling() -> None:
    """Tooling may run from the workflow SHA, but never the packaged source.

    The `github.workflow_sha` checkouts are sparse `.workflow-tools` trees used
    to run verifier scripts; they must not check out the product source.
    """
    jobs = _release_jobs()
    release_please = jobs["release-please"]
    assert release_please["outputs"]["source_ref"] == "${{ steps.decide.outputs.source_ref }}"

    decide = next(step for step in release_please["steps"] if step.get("name") == "Decide release outputs")
    assert decide["env"]["GITHUB_SHA"] == "${{ github.sha }}"
    assert 'source_ref="$tag_name"' in decide["run"]
    assert 'source_ref="$GITHUB_SHA"' not in decide["run"]

    tool_checkouts = [
        (job_id, step)
        for job_id, job in jobs.items()
        for step in job.get("steps", [])
        if step.get("uses") == "actions/checkout@v6" and step.get("with", {}).get("ref") == TOOLING_SOURCE_REF
    ]
    assert tool_checkouts
    for job_id, step in tool_checkouts:
        assert step["with"].get("path") == ".workflow-tools", job_id
        assert step["with"].get("persist-credentials") is False, job_id


def test_manual_backfill_is_explicitly_core_only() -> None:
    jobs = _release_jobs()
    for job_id in ("build-admin-ui", "build-binaries", "build-semantic-wheels"):
        condition = jobs[job_id]["if"]
        assert f"!({CORE_BACKFILL_EXPRESSION}{ASSETS_BACKFILL_GUARD})" in condition

    summary_step = jobs["publish"]["steps"][0]
    summary = summary_step["run"]
    assert 'core_backfill="$CORE_BACKFILL"' in summary
    # `core_backfill` is a workflow expression, so it must reach the script as an
    # env binding rather than being interpolated into the shell body.
    assert summary_step["env"]["CORE_BACKFILL"] == (f"${{{{ {CORE_BACKFILL_EXPRESSION}{ASSETS_BACKFILL_GUARD} }}}}")
    assert 'server" != "skipped"' in summary
    assert 'semantic" != "skipped"' in summary
    assert 'release_assets" != "skipped"' in summary


def test_backfill_assets_input_defaults_to_core_only() -> None:
    """`backfill_assets` is the opt-in that widens a core-only backfill."""
    workflow = yaml_loads(RELEASE_WORKFLOW.read_text(encoding="utf-8"))
    backfill_assets = workflow["on"]["workflow_dispatch"]["inputs"]["backfill_assets"]
    assert backfill_assets["type"] == "boolean"
    assert backfill_assets["default"] is False
    assert backfill_assets["required"] is False


def test_release_workflow_verifies_the_published_asset_set() -> None:
    jobs = _release_jobs()
    verify = jobs["verify-release-assets"]

    assert "always()" in verify["if"]
    # The legacy core-only PyPI backfill deliberately leaves the existing
    # Release untouched, so it is the one route without the gate.
    assert f"!({CORE_BACKFILL_EXPRESSION}{ASSETS_BACKFILL_GUARD})" in verify["if"]
    assert verify["needs"] == ["release-please", "publish-github-release-assets"]
    # `publish` aggregates every publication route, so the gate is part of it.
    assert "verify-release-assets" in jobs["publish"]["needs"]
    assert 'assets_verified" != "success"' in jobs["publish"]["steps"][0]["run"]

    script = next(step for step in verify["steps"] if "check_release_assets.py" in step.get("run", ""))
    assert '--version "$RELEASE_VERSION"' in script["run"]


def test_release_workflow_publishes_each_pypi_project_in_its_own_job() -> None:
    jobs = _release_jobs()
    expected = {
        "publish-core-pypi": {
            "needs": ["release-please", "validate-release-version", "build-wheels", "validate-release-notices"],
            "url": "https://pypi.org/p/dcc-mcp-core",
            "artifact_pattern": "wheels-*",
            "artifact_path": "dist",
            "packages_dir": "dist",
        },
        "publish-server-pypi": {
            "needs": ["release-please", "validate-release-version", "build-binaries", "validate-release-notices"],
            "url": "https://pypi.org/p/dcc-mcp-server",
            "artifact_pattern": "server-wheel-*",
            "artifact_path": "dist-server",
            "packages_dir": "dist-server",
        },
        "publish-semantic-pypi": {
            "needs": [
                "release-please",
                "validate-release-version",
                "build-semantic-wheels",
                "validate-release-notices",
            ],
            "url": "https://pypi.org/p/dcc-mcp-core-semantic",
            "artifact_pattern": "semantic-wheel-*",
            "artifact_path": "dist-semantic",
            "packages_dir": "dist-semantic",
        },
    }

    for job_id, config in expected.items():
        job = jobs[job_id]
        assert job["runs-on"] == "ubuntu-latest"
        assert job["needs"] == config["needs"]
        assert job["environment"] == {"name": "pypi", "url": config["url"]}
        assert job["permissions"] == {
            "id-token": "write",
            "actions": "read",
            "contents": "read",
        }

        download = job["steps"][0]
        assert download["uses"] == "actions/download-artifact@v8"
        assert download["with"]["pattern"] == config["artifact_pattern"]
        assert download["with"]["path"] == config["artifact_path"]
        assert download["with"]["merge-multiple"] is True

        publish_steps = _pypi_steps(job)
        assert len(publish_steps) == 1
        publish = publish_steps[0]
        assert "continue-on-error" not in publish
        assert publish["with"] == {
            "packages-dir": config["packages_dir"],
            "verbose": True,
            "print-hash": True,
            "skip-existing": True,
        }

    assert sum(len(_pypi_steps(job)) for job in jobs.values()) == 3


def test_core_pypi_publish_validates_complete_distribution_set_before_upload() -> None:
    publish = _release_jobs()["publish-core-pypi"]
    steps = publish["steps"]
    validate_index = next(
        index for index, step in enumerate(steps) if "check_release_distribution_set.py" in step.get("run", "")
    )
    upload_index = next(index for index, step in enumerate(steps) if _uses_action(step, PYPI_ACTION))

    assert validate_index < upload_index
    assert "--dist-dir dist" in steps[validate_index]["run"]
    assert "--version" in steps[validate_index]["run"]


def test_release_workflow_keeps_github_release_safety_net_after_pypi_jobs() -> None:
    jobs = _release_jobs()
    safety = jobs["publish-github-release-assets"]
    assert safety["needs"] == [
        "release-please",
        "build-wheels",
        "build-binaries",
        "build-semantic-wheels",
        "validate-release-notices",
        "publish-core-pypi",
        "publish-server-pypi",
        "publish-semantic-pypi",
    ]
    assert "always()" in safety["if"]
    assert safety["permissions"] == {
        "actions": "read",
        "contents": "write",
        "id-token": "write",
        "attestations": "write",
    }
    downloads = [step for step in safety["steps"] if step.get("uses") == "actions/download-artifact@v8"]
    download_patterns = {step["with"]["pattern"]: step["with"]["path"] for step in downloads}
    assert download_patterns["server-binary-*"] == "dist-binaries"
    attestation_steps = {step["id"]: step for step in safety["steps"] if step.get("uses") == "actions/attest@v4"}
    assert {step["with"]["subject-path"] for step in attestation_steps.values()} == {
        "dist-binaries/dcc-mcp-update-manifest-linux-x86_64.json",
        "dist-binaries/dcc-mcp-update-manifest-windows-x86_64.json",
        "dist-binaries/dcc-mcp-update-manifest-macos-universal2.json",
    }
    publish_bundles = next(
        step for step in safety["steps"] if step.get("name") == "Publish detached update-manifest bundles"
    )
    assert ".sigstore.json" in publish_bundles["run"]
    safety_upload = next(step for step in safety["steps"] if step.get("uses") == "softprops/action-gh-release@v3")
    assert "dist-binaries/*" in safety_upload["with"]["files"]

    summary = jobs["publish"]
    assert summary["needs"] == [
        "release-please",
        "publish-core-pypi",
        "publish-server-pypi",
        "publish-semantic-pypi",
        "publish-github-release-assets",
        "validate-release-notices",
        "verify-release-assets",
    ]
    assert "always()" in summary["if"]
    summary_step = summary["steps"][0]
    # Each route's result reaches the script through `env:`; interpolating these
    # job results into the shell body would let GitHub substitute text before
    # bash runs, which is the injection shape this workflow forbids.
    assert summary_step["env"]["RESULT_CORE_PYPI"] == "${{ needs.publish-core-pypi.result }}"
    assert summary_step["env"]["RESULT_SERVER_PYPI"] == "${{ needs.publish-server-pypi.result }}"
    assert summary_step["env"]["RESULT_SEMANTIC_PYPI"] == "${{ needs.publish-semantic-pypi.result }}"
    assert summary_step["env"]["RESULT_RELEASE_ASSETS"] == "${{ needs.publish-github-release-assets.result }}"
    assert summary_step["env"]["RESULT_RELEASE_NOTICES"] == "${{ needs.validate-release-notices.result }}"
    # A new blocking route must also be gated, or it can fail silently.
    assert "publish-winget" not in jobs


def test_release_workflow_builds_deployable_zips_per_platform() -> None:
    jobs = _release_jobs()
    build = jobs["build-binaries"]
    includes = build["strategy"]["matrix"]["include"]
    assert [entry["platform"] for entry in includes] == [
        "linux-x86_64",
        "windows-x86_64",
        "macos-universal2",
    ]

    bundle = next(step for step in build["steps"] if step.get("id") == "server-bundle")
    run = bundle["run"]
    assert "scripts/release/build_server_bundle.py" in run
    assert '--version "$RELEASE_VERSION"' in run
    assert '--platform "$MATRIX_PLATFORM"' in run
    assert '--server-bin "$MATRIX_ARTIFACT_NAME"' in run
    assert bundle["env"]["RELEASE_VERSION"] == "${{ needs.release-please.outputs.version }}"
    assert bundle["env"]["MATRIX_PLATFORM"] == "${{ matrix.platform }}"
    assert bundle["env"]["MATRIX_ARTIFACT_NAME"] == "${{ matrix.artifact_name }}"
    assert "--cli-bin" not in run
    assert "--dccmcp-bin" not in run
    assert "capture-helper" not in run
    assert "ui-control-host" not in run

    raw_upload = next(
        step
        for step in build["steps"]
        if step.get("uses") == "actions/upload-artifact@v4" and step["with"]["name"] == "server-binary-${{ matrix.os }}"
    )
    assert "${{ steps.server-bundle.outputs.bundle_path }}" in raw_upload["with"]["path"]
    assert "${{ steps.cli-bundle.outputs.bundle_path }}" not in raw_upload["with"]["path"]

    release_upload = next(step for step in build["steps"] if step.get("uses") == "softprops/action-gh-release@v3")
    assert "${{ steps.server-bundle.outputs.bundle_path }}" in release_upload["with"]["files"]
    assert "${{ steps.cli-bundle.outputs.bundle_path }}" not in release_upload["with"]["files"]

    notify = next(step for step in jobs["publish"]["steps"] if step["name"] == "Notify Multica release-ready autopilot")
    assert r"^dcc-mcp-server-[0-9A-Za-z.+-]+-(linux-x86_64|windows-x86_64|macos-universal2)\.zip$" in notify["run"]


def test_release_workflow_publishes_server_manifests_without_cli_assets() -> None:
    jobs = _release_jobs()
    build = jobs["build-binaries"]
    manifest = next(step for step in build["steps"] if step.get("id") == "update-manifest")
    assert "scripts/release/generate_update_manifest.py" in manifest["run"]
    assert '"$MATRIX_ARTIFACT_NAME"' in manifest["run"]
    assert "cli_artifact" not in manifest["run"]

    upload = next(step for step in build["steps"] if step.get("uses") == "softprops/action-gh-release@v3")
    assert "${{ steps.update-manifest.outputs.manifest_path }}" in upload["with"]["files"]
    assert "dcc-mcp-cli" not in upload["with"]["files"]


def test_release_workflow_isolates_macos_universal2_binary_build_on_intel_runner() -> None:
    """Keep the universal2 server binary build off the contended arm64 pool."""
    build = _release_jobs()["build-binaries"]
    includes = build["strategy"]["matrix"]["include"]
    mac_entry = next(entry for entry in includes if entry["platform"] == "macos-universal2")
    assert mac_entry["os"] == "macos-15-intel"

    steps_by_name = {step.get("name"): step for step in build["steps"]}
    assert steps_by_name["Build raw binary (macOS universal2)"]["if"] == "matrix.platform == 'macos-universal2'"
    assert steps_by_name["Build raw binary (Linux / Windows)"]["if"] == "matrix.platform != 'macos-universal2'"
    assert steps_by_name["Stage raw binary (Linux / Windows)"]["if"] == "matrix.platform != 'macos-universal2'"
    assert steps_by_name["Build PyPI wheel (macOS universal2)"]["if"] == "matrix.platform == 'macos-universal2'"

    admin_download = next(
        step
        for step in build["steps"]
        if step.get("uses") == "actions/download-artifact@v8" and step["with"]["name"] == "admin-ui-bundle"
    )
    assert "runner.os == 'macOS'" in admin_download["if"]
    admin_env = next(step for step in build["steps"] if "DCC_MCP_ADMIN_UI_PREBUILT=1" in step.get("run", ""))
    assert "runner.os == 'macOS'" in admin_env["if"]


def test_semantic_py37_registry_binding_matches_reusable_lite_builder() -> None:
    jobs = _release_jobs()
    reusable = yaml_loads((REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8"))[
        "jobs"
    ]
    lite = reusable["py37-lite"]["container"]["credentials"]
    # Resolve the reusable workflow's forwarded alias in the caller's scope.
    forwarded = jobs["build-wheels"]["secrets"]["RELEASE_TOKEN"]
    assert forwarded == "${{ secrets.PERSONAL_ACCESS_TOKEN }}"
    expected = lite["password"].replace("secrets.RELEASE_TOKEN", forwarded[4:-3].strip())
    semantic = jobs["build-semantic-wheels"]
    login = next(
        step for step in semantic["steps"] if step.get("name") == "Log in to GHCR for Python 3.7 builder image"
    )
    build = next(step for step in semantic["steps"] if step.get("name") == "Build wheel (Linux py37)")
    assert login["env"]["GHCR_USERNAME"] == lite["username"]
    assert login["env"]["GHCR_TOKEN"] == expected
    assert login["if"] == build["if"] == "matrix.target == 'linux-py37'"
    assert semantic["permissions"]["packages"] == reusable["py37-lite"]["permissions"]["packages"] == "read"
    assert semantic["steps"].index(login) < semantic["steps"].index(build)
    assert semantic["steps"][0]["with"]["ref"] == IMMUTABLE_SOURCE_REF


def test_macos_server_uses_one_verified_build_before_publication():
    steps = _release_jobs()["build-binaries"]["steps"]
    named = {step["name"]: index for index, step in enumerate(steps) if "name" in step}
    wheel = named["Build PyPI wheel (macOS universal2)"]
    raw = named["Build raw binary (macOS universal2)"]
    assert wheel < raw < named["Create deployable server bundle"]
    assert "--locked --target universal2-apple-darwin" in steps[wheel]["run"]
    assert not any("build-server-universal" in step.get("run", "") for step in steps)
    verifier = steps[named["Load pinned Server wheel verifier"]]
    assert verifier["with"]["repository"] == "dcc-mcp/dcc-mcp-server"
    assert re.fullmatch("[0-9a-f]{40}", verifier["with"]["ref"])
    assert verifier["with"]["persist-credentials"] is False
    assert "server_wheel_verify.py extract" in steps[raw]["run"]
    parity = named["Verify macOS wheel, binary and bundle parity"]
    assert named["Check server wheel Python compatibility metadata"] < parity
    assert parity < next(
        i for i, step in enumerate(steps) if step.get("uses", "").startswith("actions/upload-artifact")
    )
    assert "server_wheel_verify.py verify-bundle" in steps[parity]["run"]
    for step in (verifier, steps[raw], steps[parity]):
        assert step["if"] == "matrix.platform == 'macos-universal2'"
        assert not step.get("continue-on-error")
