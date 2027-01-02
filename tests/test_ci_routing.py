"""Check the CI plan without importing Core or downloading a toolchain."""

from __future__ import annotations

import json
import subprocess

import pytest
from scripts.ci import plan_checks as routing
import yaml


def workflow(name):
    return yaml.safe_load((routing.ROOT / ".github/workflows" / (name + ".yml")).read_text(encoding="utf-8"))


def test_docs_and_localized_assets_need_no_native_jobs():
    paths = [
        "README.md",
        "README_zh.md",
        "README_pt-BR.md",
        "docs/guide/what-is-dcc-mcp-core.md",
        "docs/zh/guide/what-is-dcc-mcp-core.md",
        "docs/assets/brand/dcc-mcp-logo.png",
        "docs/public/logo.svg",
        "llms.txt",
        "llms-full.txt",
    ]
    assert routing.plan(paths) == {"checks": {"docs": True}, "features": [], "packages": [], "tests": []}
    assert routing.plan(["docs/package-lock.json"])["checks"] == {"docs": True, "site": True}


def test_agent_instruction_files_run_contracts_and_agents_md_checks_gateway():
    pytest.importorskip("tomllib")
    agents = routing.plan(["AGENTS.md"])
    assert {"docs", "agent_docs", "rust"} <= agents["checks"].keys()
    assert {"dcc-mcp-gateway", "dcc-mcp-core"} <= set(agents["packages"])

    for path in (
        "CLAUDE.md",
        "GEMINI.md",
        "COPILOT.md",
        "CODEBUDDY.md",
        "CURSOR.md",
        "ANTHROPIC.md",
        "OPENAI.md",
        "AI_AGENT_GUIDE.md",
    ):
        result = routing.plan([path])
        assert result == {"checks": {"docs": True, "agent_docs": True}, "features": [], "packages": [], "tests": []}

    for path in (".cursorrules", ".clinerules", ".windsurfrules"):
        assert set(routing.plan([path])["checks"]) == routing.FULL


def test_embedded_qt_dispatcher_and_shared_studio_css_route_to_consumers():
    pytest.importorskip("tomllib")
    dispatcher = routing.plan(["python/dcc_mcp_core/host/qt_dispatcher.py"])
    assert {"rust", "server", "sidecar", "python", "wheel", "py37"} <= dispatcher["checks"].keys()
    assert {"dcc-mcp-host-rpc", "dcc-mcp-server", "dcc-mcp-sidecar"} <= set(dispatcher["packages"])

    studio_css = routing.plan(["admin-ui/src/styles/studio.css"])
    assert {"admin", "docs", "rust"} <= studio_css["checks"].keys()
    assert "dcc-mcp-gateway-admin" in studio_css["packages"]


def test_rust_changes_follow_locked_consumers_and_union_with_docs():
    pytest.importorskip("tomllib")
    paths = ["crates/dcc-mcp-tunnel-protocol/src/lib.rs"]
    expected = ["dcc-mcp-tunnel-agent", "dcc-mcp-tunnel-protocol", "dcc-mcp-tunnel-relay"]
    assert routing.plan(paths)["packages"] == expected
    combined = routing.plan([*paths, "README_zh.md"])
    assert combined["checks"] == {"rust": True, "docs": True}
    assert combined["packages"] == expected


def test_shared_rust_change_reaches_native_consumers_and_feature_tests():
    pytest.importorskip("tomllib")
    result = routing.plan(["crates/dcc-mcp-transport/src/lib.rs"])
    assert {"dcc-mcp-core", "dcc-mcp-server", "dcc-mcp-node"} <= set(result["packages"])
    assert {"wheel", "py37", "bundle", "suite", "server", "node", "features"} <= result["checks"].keys()
    assert {item["package"] for item in result["features"]} == {"dcc-mcp-gateway-admin", "dcc-mcp-gateway"}
    assert "semantic" not in result["checks"]


def test_local_python_and_binary_changes_keep_only_their_producers():
    checks = routing.plan(["python/dcc_mcp_core/docs_resources.py"])["checks"]
    assert {"python", "suite", "py37", "wheel", "bundle"} <= checks.keys()
    assert not routing.INTEGRATIONS.intersection(checks)
    pytest.importorskip("tomllib")
    server = routing.plan(["crates/dcc-mcp-server/src/main.rs"])
    assert set(server["checks"]) == {"rust", "server", "bundle"}


def test_contract_doc_and_stub_route_to_owning_checks():
    pytest.importorskip("tomllib")
    matrix = routing.plan(["docs/guide/adapter-compatibility-matrix.md"])
    assert matrix == {"checks": {"docs": True, "catalog": True}, "features": [], "packages": [], "tests": []}

    stub = routing.plan(["python/dcc_mcp_core/_core.pyi"])
    assert {"python", "wheel", "suite", "py37", "eval", "rust", "stubs"} <= stub["checks"].keys()
    assert stub["packages"] == ["dcc-mcp-core"]


def test_catalog_pin_sync_runs_catalog_and_docs_without_full_or_native_matrix(monkeypatch, tmp_path):
    pytest.importorskip("tomllib")
    # Exact file set from adapter catalog pin sync PRs (for example #3191).
    pin_sync_paths = [
        "dcc-mcp-catalog.yml",
        "docs/adapter-coverage.json",
        "docs/adapter-coverage.md",
        "docs/guide/adapter-compatibility-matrix.md",
    ]
    assert routing.plan(pin_sync_paths) == {
        "checks": {"catalog": True, "docs": True},
        "features": [],
        "packages": [],
        "tests": [],
    }
    assert routing.plan(["dcc-mcp-catalog.yml"]) == {
        "checks": {"catalog": True},
        "features": [],
        "packages": [],
        "tests": [],
    }

    # A changed adapter bound can require matching Rust and discovery fixtures.
    # These six inputs together reproduced the full native matrix on #3252.
    updated = [
        *pin_sync_paths,
        "crates/dcc-mcp-catalog/tests/catalog_core_requirement.rs",
        "tests/fixtures/discovery-decision/game-engines.json",
    ]
    assert routing.plan(updated) == routing.plan(pin_sync_paths)
    assert set(routing.plan([*updated, "crates/dcc-mcp-catalog/build.rs"])["checks"]) == routing.FULL
    assert "wheel" in routing.plan([*updated, "crates/dcc-mcp-transport/src/lib.rs"])["checks"]
    assert "full" in routing.plan([*updated, "tests/fixtures/discovery-decision/unknown.json"])["checks"]

    # Mixed changes union catalog checks with the affected Rust consumers.
    mixed = routing.plan(["dcc-mcp-catalog.yml", "crates/dcc-mcp-tunnel-protocol/src/lib.rs"])
    assert mixed["checks"] == {"catalog": True, "rust": True}
    assert mixed["packages"] == ["dcc-mcp-tunnel-agent", "dcc-mcp-tunnel-protocol", "dcc-mcp-tunnel-relay"]

    # Policy/build/lock inputs alongside catalog edits still force FULL.
    assert set(routing.plan(["dcc-mcp-catalog.yml", "Cargo.lock"])["checks"]) == routing.FULL

    # Catalog data is embedded runtime input, so docs-only must be false.
    event_path = tmp_path / "event.json"
    event_path.write_text("{}", encoding="utf-8")
    output = tmp_path / "outputs"
    for key, value in {"EVENT_PATH": event_path, "EVENT_NAME": "pull_request", "SHA": "tip", "OUTPUT": output}.items():
        monkeypatch.setenv("GITHUB_" + key, str(value))
    monkeypatch.setattr(routing, "changed_paths", lambda *_: pin_sync_paths)
    routing.main()
    values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
    assert values["docs-only"] == "false"


@pytest.mark.parametrize(
    "path",
    [
        ".github/workflows/release.yml",
        ".github/workflows/build-wheels.yml",
        "scripts/ci/plan_checks.py",
        "scripts/ci/release_push_preflight.py",
        "scripts/ci/check_release_assets.py",
        "scripts/ci/check_release_distribution_set.py",
        "pyproject.toml",
    ],
)
def test_release_gate_and_build_inputs_keep_full_native_and_py37_checks(monkeypatch, tmp_path, path):
    """A change to release/provenance gates or build inputs must never narrow CI.

    The catalog-only lane added for pin syncs must not swallow edits to the
    release workflow or its verifiers, and docs-only must remain false so
    native release checks stay scheduled.
    """
    result = routing.plan([path])
    assert set(result["checks"]) == routing.FULL
    assert "full" in result["checks"]
    assert result["tests"] == []

    event_path = tmp_path / "event.json"
    event_path.write_text("{}", encoding="utf-8")
    output = tmp_path / "outputs"
    for key, value in {"EVENT_PATH": event_path, "EVENT_NAME": "pull_request", "SHA": "tip", "OUTPUT": output}.items():
        monkeypatch.setenv("GITHUB_" + key, str(value))
    monkeypatch.setattr(routing, "changed_paths", lambda *_: [path])
    routing.main()
    values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
    assert values["docs-only"] == "false"


def test_test_only_runs_the_changed_module_and_its_dcc():
    module = "tests/test_integration_dcc_godot.py"
    result = routing.plan([module, "README.md"])
    assert result["tests"] == [module]
    assert set(result["checks"]) == {"docs", "python", "wheel", "bundle", "godot"}
    combined = routing.plan([module, "python/dcc_mcp_core/server_base.py"])
    assert combined["checks"]["suite"]
    assert combined["checks"]["py37"]
    assert "rust" not in combined["checks"]
    assert combined["tests"] == []


@pytest.mark.parametrize(
    "paths",
    [
        [],
        ["Cargo.lock"],
        ["uv.lock"],
        ["vx.lock"],
        ["crates/dcc-mcp-http/Cargo.toml"],
        [".github/workflows/ci.yml"],
        ["scripts/ci/plan_checks.py"],
        ["tests/conftest.py"],
        ["tests/test_deleted.py"],
        ["build.rs", "README.md"],
        ["contracts/released.json"],
        ["crates/dcc-mcp-gateway/src/gateway/native_resources/agent_workflows.md"],
        ["skills/demo/SKILL.md"],
    ],
)
def test_unknown_build_and_shared_inputs_force_full_checks(paths):
    result = routing.plan(paths)
    assert set(result["checks"]) == routing.FULL
    assert result["packages"] == []
    assert len(result["features"]) == 4


def test_merge_diff_uses_first_parent_and_includes_the_old_path(monkeypatch):
    event = {"pull_request": {"base": {"sha": "base"}, "head": {"sha": "head", "ref": "topic"}}}
    calls = []

    def git(*args):
        calls.append(args)
        return {
            ("rev-parse", "HEAD"): b"merge",
            ("rev-parse", "merge^1"): b"base",
            ("rev-parse", "merge^2"): b"head",
            ("diff", "--no-renames", "--name-only", "-z", "base", "merge", "--"): b"docs/moved file.md\0src/lib.rs\0",
        }[args]

    monkeypatch.setattr(routing, "git", git)
    assert routing.changed_paths("pull_request", event, "merge") == ["docs/moved file.md", "src/lib.rs"]
    event["pull_request"]["head"]["ref"] = "release-please--branches--main"
    assert not routing.changed_paths("pull_request", event, "merge")
    assert not routing.changed_paths("workflow_dispatch", {}, "merge")
    assert len([args for args in calls if args[0] == "diff"]) == 1


def test_push_spans_multiple_commits_and_missing_diff_falls_back(monkeypatch, tmp_path):
    before = "a" * 40
    event = {"before": before, "after": "tip"}
    event_path = tmp_path / "event.json"
    event_path.write_text(json.dumps(event), encoding="utf-8")
    output = tmp_path / "outputs"
    for key, value in {"EVENT_PATH": event_path, "EVENT_NAME": "push", "SHA": "tip", "OUTPUT": output}.items():
        monkeypatch.setenv("GITHUB_" + key, str(value))

    def git(*args):
        if args[0] == "rev-parse":
            return b"tip"
        if args[0] == "diff":
            assert args[-3:] == (before, "tip", "--")
            raise subprocess.CalledProcessError(128, args)
        return b""

    monkeypatch.setattr(routing, "git", git)
    routing.main()
    values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
    assert json.loads(values["checks"])["full"]
    assert values["docs-only"] == "false"

    monkeypatch.setattr(routing, "changed_paths", lambda *_: ["docs/zh/guide/what-is-dcc-mcp-core.md"])
    routing.main()
    values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
    assert values["docs-only"] == "true"


def test_protected_checks_are_emitted_and_planning_failures_block_lint():
    ci = workflow("ci")
    for event in ("pull_request", "push"):
        assert ci[True][event] == {"branches": ["main"]}
    jobs = ci["jobs"]
    required = {
        "Line endings",
        "Lint",
        "py37 syntax check",
        "cargo-deny",
        "Server binary dependency policy",
        "Released schema immutability",
    }
    assert required <= {job["name"] for job in jobs.values()}
    assert jobs["lint"]["if"].startswith("always()")
    assert jobs["lint"]["steps"][0]["run"] == "exit 1"
    for name, job in jobs.items():
        if name not in ("plan", "lint"):
            assert "plan" in job["needs"]
            assert "needs.plan.outputs.checks" in job["if"]
    lint_steps = {step.get("name"): step for step in jobs["lint"]["steps"]}
    assert "checks).agent_docs" in lint_steps["Agent instruction file contracts"]["if"]
    assert "tests/test_agent_instruction_files.py" in lint_steps["Agent instruction file contracts"]["run"]
    assert "checks).docs" in lint_steps["Python support doc projections"]["if"]
    assert "!fromJSON(needs.plan.outputs.checks).py37" in lint_steps["Python support doc projections"]["if"]
    assert "scripts/ci/check_python_support.py" in lint_steps["Python support doc projections"]["run"]
    assert "always()" in jobs["python37-gate"]["if"]
    assert "needs.python37-native.result" in jobs["python37-gate"]["steps"][0]["run"]
    assert "checks).catalog" in jobs["adapter-core-requirement"]["if"]
    assert "checks).full" in jobs["adapter-core-requirement"]["if"]
    catalog_job = jobs["catalog-check"]
    assert catalog_job["runs-on"] == "ubuntu-latest"
    assert "checks).catalog" in catalog_job["if"]
    assert "!fromJSON(needs.plan.outputs.checks).full" in catalog_job["if"]
    catalog_runs = "\n".join(step.get("run", "") for step in catalog_job["steps"])
    assert "tests/test_public_adapter_catalog.py" in catalog_runs
    assert "cargo test --locked -p dcc-mcp-catalog" in catalog_runs
    assert "cargo test --locked -p dcc-mcp-gateway --lib gateway::handlers::feedback::tests::" in catalog_runs


def test_companion_workflows_do_not_rebuild_on_every_push():
    for name in ("check-file-size", "skills-bench", "vx-just-toolchain"):
        events = workflow(name)[True]
        assert events["push"]["paths"] == events["pull_request"]["paths"]
    rust_cov_paths = workflow("rust-coverage")[True]["push"]["paths"]
    assert "crates/**" in rust_cov_paths
    assert "python/dcc_mcp_core/schemas/**" in rust_cov_paths
    assert "python/dcc_mcp_core/host/qt_dispatcher.py" in rust_cov_paths
    site_inputs = {"docs/**", "llms.txt", "llms-full.txt", "admin-ui/src/styles/studio.css"}
    assert site_inputs <= set(workflow("deploy-docs")[True]["push"]["paths"])
    docs_ci_events = workflow("docs-ci")[True]
    assert site_inputs <= set(docs_ci_events["pull_request"]["paths"])
    assert site_inputs <= set(docs_ci_events["push"]["paths"])
    assert "docs" in workflow("docs-ci")["jobs"]["build"]["if"]
    bench_paths = workflow("skills-bench")[True]["push"]["paths"]
    assert "crates/dcc-mcp-naming/**" in bench_paths
    assert "crates/dcc-mcp-paths/**" in bench_paths
    steps = workflow("version-consistency")["jobs"]["version-consistency"]["steps"]
    assert "checks).full" in next(step["if"] for step in steps if step.get("uses", "").startswith("vx-org/vx"))


def test_ci_wheel_retention_does_not_change_release_defaults():
    action = yaml.safe_load((routing.ROOT / ".github/actions/build-wheel/action.yml").read_text(encoding="utf-8"))
    assert action["inputs"]["upload-wheel"]["default"] == "true"
    assert action["inputs"]["retention-days"]["default"] == "30"
    jobs = workflow("ci")["jobs"]
    for job, key, value in (("build-wheel", "retention-days", "1"), ("python37-native", "upload-wheel", "false")):
        build = next(s for s in jobs[job]["steps"] if s.get("uses") == "./.github/actions/build-wheel")
        assert build["with"][key] == value


def test_main_push_concurrency_does_not_cancel_prior_native_scope():
    """A follow-up catalog-only push must not cancel an earlier native main push.

    `plan_checks.py` diffs only the single push event's `before..after` delta, so
    a catalog-only push B does not cover a preceding native code push A.
    """
    ci = workflow("ci")
    concurrency = ci["concurrency"]
    assert concurrency["cancel-in-progress"] == "${{ github.event_name == 'pull_request' }}"

    catalog_push = routing.plan(["dcc-mcp-catalog.yml", "docs/guide/adapter-compatibility-matrix.md"])
    assert catalog_push["checks"].get("catalog") is True
    assert catalog_push["checks"].get("rust", False) is False
    assert catalog_push["packages"] == []

    pytest.importorskip("tomllib")
    native_push = routing.plan(["crates/dcc-mcp-core/src/lib.rs"])
    assert native_push["checks"].get("rust") is True
