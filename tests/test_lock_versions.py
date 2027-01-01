"""Lockfile version drift gate contract tests."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path

import pytest

from conftest import REPO_ROOT

SCRIPT_PATH = REPO_ROOT / "scripts" / "ci" / "check_lock_versions.py"
VERSION_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "version-consistency.yml"


def _load_checker_module():
    spec = importlib.util.spec_from_file_location("check_lock_versions", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _write_cargo_workspace(
    root: Path,
    *,
    members: list[str],
    workspace_version: str,
    member_versions: dict,
) -> None:
    (root / "Cargo.toml").write_text(
        f'[workspace]\nmembers = {members!r}\nresolver = "2"\n\n[workspace.package]\nversion = "{workspace_version}"\n',
        encoding="utf-8",
    )
    for member, version in member_versions.items():
        declared = "version.workspace = true" if version is None else f'version = "{version}"'
        (root / member).mkdir(parents=True, exist_ok=True)
        (root / member / "Cargo.toml").write_text(
            f'[package]\nname = "{Path(member).name}"\n{declared}\n',
            encoding="utf-8",
        )


def _write_cargo_lock(root: Path, pinned: dict) -> None:
    entries = [f'[[package]]\nname = "{name}"\nversion = "{version}"\n' for name, version in pinned.items()]
    (root / "Cargo.lock").write_text("version = 4\n\n" + "\n".join(entries), encoding="utf-8")


def _write_uv_pkg(
    root: Path,
    *,
    pkg_dir: str,
    name: str,
    declared: str,
    lock_version: str,
) -> None:
    (root / "pkg" / pkg_dir).mkdir(parents=True, exist_ok=True)
    (root / "pkg" / pkg_dir / "pyproject.toml").write_text(
        f'[project]\nname = "{name}"\nversion = "{declared}"\n',
        encoding="utf-8",
    )
    lock_path = root / "uv.lock"
    existing = lock_path.read_text(encoding="utf-8") if lock_path.exists() else ""
    existing += (
        "[[package]]\n"
        f'name = "{name}"\n'
        f'version = "{lock_version}"\n'
        'source = { registry = "https://pypi.org/simple" }\n\n'
    )
    lock_path.write_text(existing, encoding="utf-8")


def _write_changelog(root: Path, versions: list[str]) -> None:
    lines = ["# Changelog\n"]
    lines += [f"## [{version}](https://example.com/compare/v{version}) (2026-09-22)\n" for version in versions]
    (root / "CHANGELOG.md").write_text("\n".join(lines), encoding="utf-8")


def test_cargo_lock_matching_versions_passes(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_cargo_workspace(
        tmp_path,
        members=["crates/a", "crates/hack"],
        workspace_version="0.20.34",
        member_versions={"crates/a": None, "crates/hack": "0.1.0"},
    )
    _write_cargo_lock(tmp_path, {"a": "0.20.34", "hack": "0.1.0"})

    assert checker.check_cargo_lock_versions(tmp_path) == []


def test_cargo_lock_drifted_crate_is_reported(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_cargo_workspace(
        tmp_path,
        members=["crates/a"],
        workspace_version="0.20.34",
        member_versions={"crates/a": None},
    )
    _write_cargo_lock(tmp_path, {"a": "0.20.33"})

    errors = checker.check_cargo_lock_versions(tmp_path)

    assert len(errors) == 1
    assert "0.20.33" in errors[0]
    assert "0.20.34" in errors[0]


def test_cargo_lock_missing_member_is_reported(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_cargo_workspace(
        tmp_path,
        members=["crates/a"],
        workspace_version="0.20.34",
        member_versions={"crates/a": None},
    )
    _write_cargo_lock(tmp_path, {})

    assert any("missing workspace member" in error for error in checker.check_cargo_lock_versions(tmp_path))


def test_uv_lock_at_last_released_version_passes(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.33", "0.20.34"])
    # The in-flight 0.20.34 is excluded, so pinning the last published
    # release is the expected state during a release-please PR.
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.34",
        lock_version="0.20.33",
    )

    assert checker.check_uv_lock_published_versions(tmp_path) == []


def test_uv_lock_behind_last_released_version_fails(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.33", "0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.34",
        lock_version="0.20.12",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.20.33",
                available=["0.20.12", "0.20.33"],
                declared="0.20.34",
            )
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "0.20.12" in errors[0]
    assert "0.20.33" in errors[0]
    assert "uv lock --upgrade-package dcc-mcp-server" in errors[0]


def test_uv_lock_one_release_behind_the_floor_is_tolerated(tmp_path: Path) -> None:
    checker = _load_checker_module()
    # The state release-please PR #2585 was born in and the state main sat in
    # after #2593 merged: the repo declares 0.20.36 and writes its changelog
    # heading while the pins still track 0.20.34, one release behind the
    # 0.20.35 floor, because the bump moved the floor and not the lock.
    _write_changelog(tmp_path, ["0.20.36", "0.20.35", "0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.36",
        lock_version="0.20.34",
    )
    notices: list = []

    assert checker.check_uv_lock_published_versions(tmp_path, notices=notices) == []
    assert len(notices) == 1
    assert "0.20.34" in notices[0]
    assert "0.20.35" in notices[0]
    assert "release-please" in notices[0]


def test_uv_lock_two_releases_behind_the_floor_is_drift(tmp_path: Path) -> None:
    checker = _load_checker_module()
    # Same declared version, one release further behind: the bump cannot
    # explain this distance, so verified registry evidence must fail it.
    _write_changelog(tmp_path, ["0.20.36", "0.20.35", "0.20.34", "0.20.33"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.36",
        lock_version="0.20.33",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.20.35",
                available=["0.20.33", "0.20.34", "0.20.35"],
                declared="0.20.36",
            )
        }
    )
    notices: list = []

    errors = checker.check_uv_lock_published_versions(
        tmp_path, notices=notices, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "0.20.33" in errors[0]
    assert "0.20.35" in errors[0]
    assert notices == []


def test_uv_lock_several_releases_stale_is_drift(tmp_path: Path) -> None:
    checker = _load_checker_module()
    # PIP-3620: the pins sat on 0.20.12 across twelve releases.
    _write_changelog(tmp_path, ["0.20.36", "0.20.35", "0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.36",
        lock_version="0.20.12",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.20.35",
                available=["0.20.12", "0.20.34", "0.20.35"],
                declared="0.20.36",
            )
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "0.20.12" in errors[0]


@pytest.mark.parametrize(
    "env",
    [
        # The verdict must not depend on where the gate runs: a release PR and
        # the push to main it produces carry the same lockfile, and judging
        # them differently is what turned a green PR red on every release.
        {"GITHUB_HEAD_REF": "release-please--branches--main"},
        {"GITHUB_REF": "refs/heads/release-please--branches--main"},
        {"GITHUB_HEAD_REF": "task/whatever"},
        {},
    ],
)
def test_main_judges_the_lockfile_the_same_on_every_ref(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, env: dict
) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.36", "0.20.35", "0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.36",
        lock_version="0.20.34",
    )
    monkeypatch.delenv("GITHUB_HEAD_REF", raising=False)
    monkeypatch.delenv("GITHUB_REF", raising=False)
    for name, value in env.items():
        monkeypatch.setenv(name, value)

    assert checker.main([str(tmp_path)]) == 0


def test_uv_lock_without_earlier_release_is_skipped(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.34",
        lock_version="0.20.12",
    )

    assert checker.check_uv_lock_published_versions(tmp_path) == []


def test_uv_lock_package_absent_from_lock_is_skipped(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.33", "0.20.34"])
    (tmp_path / "pkg" / "unresolved").mkdir(parents=True)
    (tmp_path / "pkg" / "unresolved" / "pyproject.toml").write_text(
        '[project]\nname = "not-in-lock"\nversion = "0.20.34"\n',
        encoding="utf-8",
    )

    assert checker.check_uv_lock_published_versions(tmp_path) == []


@pytest.mark.parametrize(
    ("versions", "expected"),
    [
        # Numeric ordering, not lexicographic: 0.10.0 > 0.9.0 and 0.20.34 > 0.20.9.
        (["0.9.0", "0.10.0"], "0.10.0"),
        (["0.20.9", "0.20.34", "0.20.33"], "0.20.34"),
    ],
)
def test_version_key_orders_numeric_parts(tmp_path: Path, versions: list[str], expected: str) -> None:
    checker = _load_checker_module()

    newest = max(versions, key=checker._version_key)

    assert newest == expected


@pytest.mark.parametrize(
    ("released", "in_flight", "expected"),
    [
        # The in-flight version is skipped, so the floor is the last release.
        (["0.20.33", "0.20.34"], "0.20.34", "0.20.33"),
        # Once the in-flight version is published it is still excluded, so the
        # floor stays one release behind and the gate does not fire on main.
        (["0.20.33", "0.20.34"], "0.20.35", "0.20.34"),
        # Lexicographic traps must not win.
        (["0.20.9", "0.20.33"], "0.20.34", "0.20.33"),
    ],
)
def test_newest_released_except_skips_in_flight_version(
    tmp_path: Path, released: list[str], in_flight: str, expected: str
) -> None:
    checker = _load_checker_module()

    assert checker._newest_released_except(released, in_flight) == expected


def test_newest_released_except_without_candidates(tmp_path: Path) -> None:
    checker = _load_checker_module()

    assert checker._newest_released_except(["0.20.34"], "0.20.34") is None


def test_main_reports_errors_and_returns_failure(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.20.33", "0.20.34"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.20.34",
        lock_version="0.20.12",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-core-semantic": _pkg_evidence(
                "dcc-mcp-core-semantic",
                latest="0.20.33",
                available=["0.20.12", "0.20.33"],
                declared="0.20.34",
            )
        }
    )
    evidence_path = tmp_path / "registry_evidence.json"
    evidence_path.write_text(json.dumps(evidence), encoding="utf-8")

    assert checker.main([str(tmp_path), "--registry-evidence", str(evidence_path)]) == 1
    assert "::error::" in capsys.readouterr().err


def test_main_warns_and_passes_inside_the_release_bump_window(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    # Merge commit c5d7d8b8: declared 0.20.37, published 0.20.36, pins 0.20.35.
    # release-please moved the floor, not the lock, so main must stay green and
    # say why.
    _write_changelog(tmp_path, ["0.20.37", "0.20.36", "0.20.35"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.20.37",
        lock_version="0.20.35",
    )

    assert checker.main([str(tmp_path)]) == 0
    stderr = capsys.readouterr().err
    assert "::warning::" in stderr
    assert "::error::" not in stderr


def test_main_succeeds_on_clean_repository(capsys) -> None:
    checker = _load_checker_module()

    rc = checker.main([str(REPO_ROOT)])
    stderr = capsys.readouterr().err

    assert rc == 0, f"check_lock_versions.py failed with: {stderr}"


def test_main_succeeds_with_frozen_registry_evidence_fixture(tmp_path: Path) -> None:
    import json

    checker = _load_checker_module()
    repo = tmp_path / "repo"
    repo.mkdir()
    _write_changelog(repo, ["0.22.8", "0.22.7", "0.22.6"])
    _write_uv_pkg(
        repo,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.8",
        lock_version="0.22.6",
    )
    _write_uv_pkg(
        repo,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.22.8",
        lock_version="0.22.7",
    )
    packages = {
        "dcc-mcp-server": {
            "registry_url": "https://pypi.org/pypi/dcc-mcp-server/json",
            "latest_version": "0.22.6",
            "available_versions": ["0.22.0", "0.22.1", "0.22.2", "0.22.3", "0.22.4", "0.22.5", "0.22.6"],
            "declared_version": "0.22.8",
        },
        "dcc-mcp-core-semantic": {
            "registry_url": "https://pypi.org/pypi/dcc-mcp-core-semantic/json",
            "latest_version": "0.22.7",
            "available_versions": [
                "0.22.0",
                "0.22.1",
                "0.22.2",
                "0.22.3",
                "0.22.4",
                "0.22.5",
                "0.22.6",
                "0.22.7",
            ],
            "declared_version": "0.22.8",
        },
    }
    evidence_path = tmp_path / "registry_evidence.json"
    evidence_path.write_text(
        json.dumps({"schema_version": 1, "source": "pypi-json", "packages": packages}),
        encoding="utf-8",
    )

    assert checker.main([str(repo), "--registry-evidence", str(evidence_path)]) == 0


def test_version_workflow_runs_the_lock_version_gate() -> None:
    workflow = VERSION_WORKFLOW.read_text(encoding="utf-8")
    emitter = "scripts/ci/emit_lock_registry_evidence.py --output"
    filename = "lock-registry-evidence.json"
    env_name = _load_checker_module().REGISTRY_EVIDENCE_ENV

    emitter_command = next(
        (line.strip() for line in workflow.splitlines() if emitter in line),
        None,
    )
    assert emitter_command is not None
    assert filename in emitter_command

    checker_step = next(
        (step for step in workflow.split("      - name:") if "scripts/ci/check_lock_versions.py" in step),
        None,
    )
    assert checker_step is not None
    env_line = next(
        (line.strip() for line in checker_step.splitlines() if line.strip().startswith(f"{env_name}:")),
        None,
    )
    assert env_line is not None, "checker step must receive the evidence path via env"
    assert filename in env_line
    assert "${{ runner.temp }}" in env_line


def _make_evidence(packages: dict, *, schema_version: int = 1, source: str = "pypi-json") -> dict:
    return {
        "schema_version": schema_version,
        "source": source,
        "packages": packages,
    }


def _pkg_evidence(
    name: str,
    *,
    latest: str,
    available: list[str],
    declared: str | None = None,
    registry_url: str | None = None,
) -> dict:
    entry: dict = {
        "registry_url": registry_url or f"https://pypi.org/pypi/{name}/json",
        "latest_version": latest,
        "available_versions": available,
    }
    if declared is not None:
        entry["declared_version"] = declared
    return entry


def test_uv_lock_with_verified_partial_publication_passes_with_warnings(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8", "0.22.7", "0.22.6"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.22.9",
        lock_version="0.22.7",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.5", "0.22.6"],
                declared="0.22.9",
            ),
            "dcc-mcp-core-semantic": _pkg_evidence(
                "dcc-mcp-core-semantic",
                latest="0.22.7",
                available=["0.22.6", "0.22.7"],
                declared="0.22.9",
            ),
        }
    )
    notices: list = []

    errors = checker.check_uv_lock_published_versions(
        tmp_path, notices=notices, registry_evidence=evidence, require_registry_evidence=True
    )

    assert errors == []
    assert len(notices) == 2
    assert any("dcc-mcp-server" in notice and "0.22.6" in notice for notice in notices)
    assert any("dcc-mcp-core-semantic" in notice and "0.22.7" in notice for notice in notices)


def test_uv_lock_genuine_stale_pin_fails_even_when_github_release_unpublished(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8", "0.22.7", "0.22.6", "0.22.5"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.5",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.5", "0.22.6"],
                declared="0.22.9",
            ),
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "0.22.5" in errors[0]
    assert "0.22.6" in errors[0]


def test_uv_lock_partial_release_checks_each_distribution_independently(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8", "0.22.7", "0.22.6"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    # semantic IS published at 0.22.8 on PyPI, while server is still only at 0.22.6.
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.6"],
                declared="0.22.9",
            ),
            "dcc-mcp-core-semantic": _pkg_evidence(
                "dcc-mcp-core-semantic",
                latest="0.22.8",
                available=["0.22.6", "0.22.7", "0.22.8"],
                declared="0.22.9",
            ),
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "dcc-mcp-core-semantic" in errors[0]
    assert "0.22.8" in errors[0]


def test_uv_lock_rejects_unavailable_or_malformed_registry_evidence(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )

    # Required but missing entirely
    assert any(
        "unavailable" in err
        for err in checker.check_uv_lock_published_versions(
            tmp_path, registry_evidence=None, require_registry_evidence=True
        )
    )

    # Missing package entry
    assert any(
        "missing verified entry" in err
        for err in checker.check_uv_lock_published_versions(
            tmp_path, registry_evidence=_make_evidence({}), require_registry_evidence=True
        )
    )

    # Wrong provenance URL
    bad_url = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.6"],
                declared="0.22.9",
                registry_url="https://example.invalid/simple/dcc-mcp-server/",
            )
        }
    )
    assert any(
        "unexpected provenance URL" in err
        for err in checker.check_uv_lock_published_versions(
            tmp_path, registry_evidence=bad_url, require_registry_evidence=True
        )
    )

    # Inconsistent latest_version vs available_versions (incomplete/corrupt evidence)
    bad_latest = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.8",
                available=["0.22.6"],
                declared="0.22.9",
            )
        }
    )
    assert any(
        "invalid latest_version" in err
        for err in checker.check_uv_lock_published_versions(
            tmp_path, registry_evidence=bad_latest, require_registry_evidence=True
        )
    )


def test_uv_lock_rejects_candidate_declared_version_mismatch(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    stale_evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.6"],
                declared="0.22.8",
            )
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=stale_evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "0.22.8" in errors[0]
    assert "0.22.9" in errors[0]


@pytest.mark.parametrize("declared_value", [None, ""])
def test_uv_lock_rejects_missing_or_empty_declared_version(tmp_path: Path, declared_value: str | None) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    entry = _pkg_evidence("dcc-mcp-server", latest="0.22.6", available=["0.22.6"], declared=declared_value)
    if declared_value == "":
        entry["declared_version"] = ""

    errors = checker.check_uv_lock_published_versions(
        tmp_path,
        registry_evidence=_make_evidence({"dcc-mcp-server": entry}),
        require_registry_evidence=True,
    )

    assert len(errors) == 1
    assert "non-empty declared_version" in errors[0]


def test_uv_lock_rejects_manufactured_pin_absent_from_pypi(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.8",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.6"],
                declared="0.22.9",
            )
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "not present in verified PyPI releases" in errors[0]


def test_fetch_pypi_registry_evidence_skips_yanked_and_fails_on_error(tmp_path: Path) -> None:
    import io
    import json
    from urllib.error import URLError

    checker = _load_checker_module()
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )

    class _FakeResponse(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *args):
            self.close()

    def _ok_opener(request, timeout=10.0):
        payload = {
            "info": {"version": "0.22.6"},
            "releases": {
                "0.22.6": [{"yanked": False}],
                "0.22.7": [{"yanked": True}],
            },
        }
        return _FakeResponse(json.dumps(payload).encode("utf-8"))

    evidence = checker.fetch_pypi_registry_evidence(tmp_path, opener=_ok_opener)
    assert evidence["packages"]["dcc-mcp-server"]["available_versions"] == ["0.22.6"]
    assert evidence["packages"]["dcc-mcp-server"]["declared_version"] == "0.22.9"

    def _fail_opener(request, timeout=10.0):
        raise URLError("offline")

    with pytest.raises(checker.RegistryEvidenceError, match="failed to fetch"):
        checker.fetch_pypi_registry_evidence(tmp_path, opener=_fail_opener)


def test_main_registry_evidence_cli_missing_file_fails_closed(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    missing = tmp_path / "does-not-exist.json"

    rc = checker.main([str(tmp_path), "--registry-evidence", str(missing)])

    assert rc == 1
    assert "::error::" in capsys.readouterr().err


def test_registry_evidence_checks_every_locked_pin_not_just_newest(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.8", "0.22.7"])
    pkg_dir = tmp_path / "pkg" / "dcc-mcp-server-bin"
    pkg_dir.mkdir(parents=True)
    (pkg_dir / "pyproject.toml").write_text(
        '[project]\nname = "dcc-mcp-server"\nversion = "0.22.8"\n',
        encoding="utf-8",
    )
    (tmp_path / "uv.lock").write_text(
        '[[package]]\nname = "dcc-mcp-server"\nversion = "0.22.4"\n\n'
        '[[package]]\nname = "dcc-mcp-server"\nversion = "0.22.7"\n',
        encoding="utf-8",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": {
                "registry_url": "https://pypi.org/pypi/dcc-mcp-server/json",
                "latest_version": "0.22.7",
                "available_versions": ["0.22.7"],
                "declared_version": "0.22.8",
            }
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert len(errors) == 1
    assert "'0.22.4'" in errors[0]
    assert "not present in verified PyPI releases" in errors[0]


def test_registry_evidence_allows_verified_pin_above_floor_without_older_releases(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.8"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-new-pkg",
        name="dcc-mcp-new-pkg",
        declared="0.22.9",
        lock_version="0.22.9",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-new-pkg": {
                "registry_url": "https://pypi.org/pypi/dcc-mcp-new-pkg/json",
                "latest_version": "0.22.9",
                "available_versions": ["0.22.9"],
                "declared_version": "0.22.9",
            }
        }
    )

    errors = checker.check_uv_lock_published_versions(
        tmp_path, registry_evidence=evidence, require_registry_evidence=True
    )

    assert errors == []


def test_clean_repository_with_partial_release_registry_evidence(tmp_path: Path, capsys) -> None:
    """The current release candidate's exact pin and PyPI-verified floor."""
    checker = _load_checker_module()
    repo = tmp_path / "repo"
    repo.mkdir()
    _write_changelog(repo, ["0.22.9", "0.22.8", "0.22.7", "0.22.6"])
    _write_uv_pkg(
        repo,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    _write_uv_pkg(
        repo,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.22.9",
        lock_version="0.22.7",
    )
    evidence_path = REPO_ROOT / "tests/fixtures/lock-registry-evidence/0-22-9-partial-release.json"

    rc = checker.main([str(repo), "--registry-evidence", str(evidence_path)])
    stderr = capsys.readouterr().err

    assert rc == 0, f"verified partial release evidence rejected: {stderr}"
    assert "::warning::" in stderr
    assert "::error::" not in stderr


def test_main_env_registry_evidence_contract(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys) -> None:
    """CI supplies one trusted snapshot via env; offline tests stay deterministic."""
    checker = _load_checker_module()
    repo = tmp_path / "repo"
    repo.mkdir()
    _write_changelog(repo, ["0.22.9", "0.22.8"])
    _write_uv_pkg(
        repo,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )
    evidence = _make_evidence(
        {
            "dcc-mcp-server": _pkg_evidence(
                "dcc-mcp-server",
                latest="0.22.6",
                available=["0.22.6"],
                declared="0.22.9",
            )
        }
    )
    evidence_path = tmp_path / "registry_evidence.json"
    evidence_path.write_text(json.dumps(evidence), encoding="utf-8")
    monkeypatch.setenv(checker.REGISTRY_EVIDENCE_ENV, str(evidence_path))

    assert checker.main([str(repo)]) == 0, capsys.readouterr().err

    monkeypatch.setenv(checker.REGISTRY_EVIDENCE_ENV, str(tmp_path / "missing.json"))
    assert checker.main([str(repo)]) == 1
    assert "::error::" in capsys.readouterr().err

    monkeypatch.delenv(checker.REGISTRY_EVIDENCE_ENV)
    assert checker.main([str(repo), "--registry-evidence", str(evidence_path)]) == 0


@pytest.mark.parametrize("explicit_flag", ["--query-pypi", "--registry-evidence"])
def test_env_evidence_conflicts_with_explicit_evidence_options(
    explicit_flag: str, monkeypatch: pytest.MonkeyPatch, capsys
) -> None:
    """Environment evidence must never silently bypass an explicit evidence option."""
    checker = _load_checker_module()
    evidence_path = Path("unused-evidence.json")
    monkeypatch.setenv(checker.REGISTRY_EVIDENCE_ENV, str(evidence_path))
    argv = [str(REPO_ROOT), explicit_flag]
    if explicit_flag == "--registry-evidence":
        argv.append(str(evidence_path))

    assert checker.main(argv) == 1
    assert "mutually exclusive" in capsys.readouterr().err


def test_offline_check_reports_observed_floor_without_claiming_a_verdict(tmp_path: Path, capsys) -> None:
    """Offline mode cannot know PyPI availability; it emits diagnostics only."""
    checker = _load_checker_module()
    _write_changelog(tmp_path, ["0.22.9", "0.22.8", "0.22.7", "0.22.6"])
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-core-semantic",
        name="dcc-mcp-core-semantic",
        declared="0.22.9",
        lock_version="0.22.7",
    )
    _write_uv_pkg(
        tmp_path,
        pkg_dir="dcc-mcp-server-bin",
        name="dcc-mcp-server",
        declared="0.22.9",
        lock_version="0.22.6",
    )

    assert checker.main([str(tmp_path)]) == 0, capsys.readouterr().err
    stderr = capsys.readouterr().err
    assert "without verified PyPI evidence" in stderr
    assert "0.22.6" in stderr
    assert "0.22.7" in stderr
    assert "::error::" not in stderr
