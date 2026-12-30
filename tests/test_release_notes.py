"""Release-notes cross-check gate contract tests."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import subprocess
import sys

import pytest

from conftest import REPO_ROOT
from dcc_mcp_core import yaml_loads

SCRIPT_PATH = REPO_ROOT / "scripts" / "ci" / "check_release_notes.py"
RELEASE_PR_GUARD_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release-please-pr-guard.yml"
RELEASE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release.yml"
HIDDEN_TYPES = frozenset({"style", "chore", "test", "ci", "build"})
VISIBLE_TYPES = frozenset({"feat", "fix", "docs", "perf", "refactor"})

UNTYPED_SHA = "521df1fa2156d308b240228fd8ff4c11199bc0c9"
#: Abbreviation length this repository renders in ``git log --oneline``.
SHORT_SHA_LEN = 8
POST_NOTES_SHAS = (
    "c43691079dbbc696f9e07bcac10e1596a50970eb",
    "dc0e6c213d2b86b145110aba713b57c96f9f5853",
)


def _load_checker_module():
    spec = importlib.util.spec_from_file_location("check_release_notes", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    # dataclasses resolves its string annotations through sys.modules, so the
    # module must be registered before its dataclasses are created.
    sys.modules["check_release_notes"] = module
    spec.loader.exec_module(module)
    return module


def _config(root: Path, sections: list[dict]) -> Path:
    import json

    path = root / "release-please-config.json"
    path.write_text(json.dumps({"changelog-sections": sections}), encoding="utf-8")
    return path


def _default_config(root: Path) -> Path:
    return _config(
        root,
        [
            {"type": "feat", "section": "Features", "hidden": False},
            {"type": "fix", "section": "Bug Fixes", "hidden": False},
            {"type": "style", "section": "Styles", "hidden": True},
            {"type": "chore", "section": "Miscellaneous Chores", "hidden": True},
            {"type": "test", "section": "Tests", "hidden": True},
            {"type": "ci", "section": "Continuous Integration", "hidden": True},
            {"type": "build", "section": "Build System", "hidden": True},
        ],
    )


def _tag_present(name: str) -> bool:
    completed = subprocess.run(
        ["git", "-C", str(REPO_ROOT), "rev-parse", "-q", "--verify", name],
        capture_output=True,
        text=True,
    )
    return completed.returncode == 0


def _release_job_commands(job_name: str) -> str:
    """Return what one job in `.github/workflows/release.yml` actually runs.

    Two things this deliberately does not accept as evidence:

    * **another job's steps.** Two jobs in that workflow call this script with
      overlapping arguments for different purposes, so a file-wide substring
      check stays green even when the job under test stops running the check
      entirely - the regression these assertions exist to catch.
    * **comment lines inside a ``run:`` block.** The prose explaining why a
      job passes ``--post-notes-policy warn`` quotes the flag verbatim, so a
      join that keeps comments still passes after the flag itself is flipped
      to ``fail``. Wiring assertions read commands, not documentation.
    """
    workflow = yaml_loads(RELEASE_WORKFLOW.read_text(encoding="utf-8"))
    commands = []
    for step in workflow["jobs"][job_name]["steps"]:
        for line in str(step.get("run", "")).splitlines():
            stripped = line.strip()
            if stripped and not stripped.startswith("#"):
                commands.append(line)
    return "\n".join(commands)


# ── type parsing ────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("subject", "expected"),
    [
        ("feat(catalog): add sop_version", "feat"),
        ("fix(gateway)!: drop rows", "fix"),
        ("docs: correct the caveats", "docs"),
        ("ci(release): run release-please on a daily batch window (#2501)", "ci"),
        ("Publish adapter-install-sop-v2 and freeze the v1 schema artifact", None),
        ("", None),
        ("521df1fa Publish adapter-install-sop-v2", None),
    ],
)
def test_commit_type_reads_the_conventional_prefix(subject: str, expected: str | None) -> None:
    checker = _load_checker_module()

    assert checker.commit_type(subject) == expected


@pytest.mark.parametrize(
    ("subject", "expected"),
    [
        ("chore(main): release 0.20.34 (#2505)", "0.20.34"),
        ("chore(release): release 1.2.3", "1.2.3"),
        ("chore(main): release 0.20.34", "0.20.34"),
        ("fix(gateway): report broken pages (#2548)", None),
        ("chore(main): refresh lockfiles", None),
    ],
)
def test_is_release_commit_reads_the_published_version(subject: str, expected: str | None) -> None:
    checker = _load_checker_module()

    assert checker.is_release_commit(subject) == expected


# ── hidden-type filtering ───────────────────────────────────────────────────


def test_load_hidden_types_matches_the_repository_config() -> None:
    checker = _load_checker_module()

    assert checker.load_hidden_types(REPO_ROOT / "release-please-config.json") == HIDDEN_TYPES


def test_load_hidden_types_rejects_a_config_without_hidden_sections(tmp_path: Path) -> None:
    checker = _load_checker_module()
    config = _config(tmp_path, [{"type": "feat", "section": "Features", "hidden": False}])

    with pytest.raises(checker.ReleaseNotesError):
        checker.load_hidden_types(config)


def test_load_hidden_types_rejects_a_missing_config(tmp_path: Path) -> None:
    checker = _load_checker_module()

    with pytest.raises(checker.ReleaseNotesError):
        checker.load_hidden_types(tmp_path / "release-please-config.json")


def test_hidden_type_commits_are_skipped_instead_of_reported() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="f2704a9a5e2f557e462cc40edca2dfc86bad38c7",
        subject="test(docs-lint): match the resume symbol on word boundaries",
    )

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.hidden == (commit,)
    assert report.failures == ()


def test_release_commit_is_skipped() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="4f9114cb6b4fe71bb9c56ea7a4d139e44a592525", subject="chore(main): release 0.20.34 (#2505)"
    )

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.release_commits == (commit,)
    assert report.failures == ()


# ── breaking markers on hidden types ────────────────────────────────────────


def test_the_breaking_capable_hidden_types_are_the_documented_table() -> None:
    """The table in the module docstring and the constant must not drift apart."""
    checker = _load_checker_module()

    capable = checker.BREAKING_CAPABLE_HIDDEN_TYPES

    assert capable == frozenset({"chore", "build"})
    # An exception may only narrow the hidden set, never invent types.
    assert capable < HIDDEN_TYPES


@pytest.mark.parametrize("subject", ["test(skills)!: align fixtures", "style!: reformat", "ci!: gate the publish"])
def test_a_breaking_marker_does_not_unhide_a_contributor_facing_type(subject: str) -> None:
    """``test!`` / ``style!`` / ``ci!`` stay hidden even though the generator renders them.

    The generator does publish these: ``conventional-changelog-conventionalcommits``
    only discards a commit that carries no note. The gate still skips them, because
    the breaking surface of a fixture, a formatter or a pipeline does not reach a
    consumer of the published artefact. This is the deliberate under-report the
    module docstring records, and the false-positive budget is what it buys.
    """
    checker = _load_checker_module()
    commit = checker.Commit(sha="16d5c287" + "0" * 32, subject=subject)

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.hidden == (commit,)
    assert report.failures == ()


@pytest.mark.parametrize("subject", ["chore!: drop the Python 3.7 wheels", "build(wheel)!: drop the abi3 tag"])
def test_a_breaking_marker_unhides_a_consumer_facing_type(subject: str) -> None:
    """``chore!`` / ``build!`` reach downstream, so the gate cross-checks them."""
    checker = _load_checker_module()
    commit = checker.Commit(sha="ba5eba11" + "0" * 32, subject=subject)

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.hidden == ()
    assert report.checked == (commit,)
    # Not in the notes, so it is reported as a post-notes commit.
    assert report.undocumented == (commit,)


def test_a_documented_breaking_chore_is_not_reported() -> None:
    """The generator renders these with the sha, so a real notes entry clears them."""
    checker = _load_checker_module()
    commit = checker.Commit(sha="ba5eba11" + "0" * 32, subject="chore!: drop the Python 3.7 wheels")
    notes = "* **python:** drop the Python 3.7 wheels ([ba5eba1](https://github.com/o/r/commit/ba5eba110000000000000000000000000000000000))"

    report = checker.check_commits([commit], notes, HIDDEN_TYPES)

    assert report.checked == (commit,)
    assert report.failures == ()


def test_is_breaking_reads_the_title_marker() -> None:
    checker = _load_checker_module()

    assert checker.is_breaking("feat!: rewrite") is True
    assert checker.is_breaking("fix(api)!: drop rows") is True
    assert checker.is_breaking("chore!: drop wheels") is True
    assert checker.is_breaking("chore: bump the lockfile") is False
    assert checker.is_breaking("test(skills)!: align fixtures") is True


@pytest.mark.parametrize(
    "body",
    [
        "BREAKING CHANGE: Python 3.7 wheels are no longer published",
        "BREAKING-CHANGE: Python 3.7 wheels are no longer published",
        "some prose\n\nBREAKING CHANGE: the install layout moved\n",
    ],
)
def test_is_breaking_reads_a_footer_in_the_body(body: str) -> None:
    """A ``BREAKING CHANGE:`` footer is a breaking marker, like the ``!``.

    The generator un-discards a commit for a footer exactly as it does for a
    ``!``, so the gate reads both. See ``add-bang-notes.js``: the ``!`` is only
    a shorthand for a footer the author did not write.
    """
    checker = _load_checker_module()

    assert checker.is_breaking("chore: drop the Python 3.7 wheels", body) is True


def test_is_breaking_ignores_a_body_without_a_footer() -> None:
    checker = _load_checker_module()

    assert checker.is_breaking("chore: bump the lockfile", "BREAKING near the start is not a footer") is False
    assert checker.is_breaking("chore: bump the lockfile", "") is False


def test_a_breaking_footer_unhides_a_consumer_facing_type() -> None:
    """``chore:`` + footer is rendered by the generator, so it is checked."""
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="ba5eba11" + "0" * 32,
        subject="chore: drop the Python 3.7 wheels",
        body="CI only.\n\nBREAKING CHANGE: no more cp37 wheels\n",
    )

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.hidden == ()
    assert report.checked == (commit,)


def test_a_breaking_footer_does_not_unhide_a_contributor_facing_type() -> None:
    """Same policy as the ``!``: a fixture break is not a consumer break."""
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="16d5c287" + "0" * 32,
        subject="test(skills): align the fixtures",
        body="BREAKING CHANGE: fixtures must use the nested metadata form\n",
    )

    report = checker.check_commits([commit], "", HIDDEN_TYPES)

    assert report.hidden == (commit,)
    assert report.failures == ()


def test_read_commits_carries_the_body_so_footers_are_visible(tmp_path: Path) -> None:
    """A multi-line body must survive the round trip as one commit.

    Bodies span lines, so records are NUL-delimited; newline splitting would
    turn one commit with a body into several commits without one.
    """
    checker = _load_checker_module()
    _write_git_repo(
        tmp_path,
        "chore: drop the Python 3.7 wheels\n\nBREAKING CHANGE: no more cp37 wheels\n",
    )

    commits = checker.read_commits(tmp_path, "HEAD~1", "HEAD")

    assert len(commits) == 1
    assert commits[0].subject == "chore: drop the Python 3.7 wheels"
    assert checker.is_breaking(commits[0].subject, commits[0].body) is True


# ── sha matching ────────────────────────────────────────────────────────────


def test_is_documented_matches_the_full_sha_inside_a_commit_url() -> None:
    checker = _load_checker_module()
    notes = "* **catalog:** add sop_version ([b3180a3](https://github.com/o/r/commit/b3180a3941415e67520b10a5ad1eb4a625deea2b))"

    assert checker.is_documented("b3180a3941415e67520b10a5ad1eb4a625deea2b", notes) is True


def test_is_documented_matches_a_short_sha_label() -> None:
    checker = _load_checker_module()
    notes = "* **fix(skills):** bound list_skills pages ([#2547](https://github.com/o/r/pull/2547)) ([dc0e6c2](https://github.com/o/r/commit/dc0e6c213d2b86b145110aba713b57c96f9f5853))"

    assert checker.is_documented("dc0e6c213d2b86b145110aba713b57c96f9f5853", notes) is True


def test_is_documented_rejects_an_absent_sha() -> None:
    checker = _load_checker_module()

    assert (
        checker.is_documented("c43691079dbbc696f9e07bcac10e1596a50970eb", "* **catalog:** add sop_version ([b3180a3])")
        is False
    )


def test_is_documented_rejects_a_prefix_shorter_than_the_minimum() -> None:
    checker = _load_checker_module()

    # Six characters is below MIN_ABBREV, so an unrelated note must not match.
    assert checker.is_documented("c43691079dbbc696f9e07bcac10e1596a50970eb", "see c43691 for details") is False


def test_is_documented_rejects_a_non_hex_sha() -> None:
    checker = _load_checker_module()

    with pytest.raises(checker.ReleaseNotesError):
        checker.is_documented("not-a-sha", "notes")


# ── notes extraction ────────────────────────────────────────────────────────


def test_changelog_section_stops_at_the_next_version() -> None:
    checker = _load_checker_module()
    text = (
        "# Changelog\n\n"
        "## [0.20.34](https://github.com/o/r/compare/v0.20.33...v0.20.34) (2026-09-22)\n\n"
        "### Features\n\n* **catalog:** add sop_version ([b3180a3])\n\n"
        "## [0.20.33](https://github.com/o/r/compare/v0.20.32...v0.20.33) (2026-09-19)\n\n"
        "### Bug Fixes\n\n* **server:** bound translate waits ([8099504])\n"
    )

    section = checker.changelog_section(text, "0.20.34")

    assert section is not None
    assert "b3180a3" in section
    assert "8099504" not in section


def test_changelog_section_returns_none_for_an_unknown_version(tmp_path: Path) -> None:
    checker = _load_checker_module()

    assert checker.changelog_section("# Changelog\n\n## [0.20.33](https://example.com)\n", "9.9.9") is None


def test_previous_version_reads_the_compare_link() -> None:
    checker = _load_checker_module()
    text = "## [0.20.34](https://github.com/o/r/compare/v0.20.33...v0.20.34) (2026-09-22)\n"

    assert checker.previous_version(text, "0.20.34") == "v0.20.33"


def test_newest_version_reads_the_first_heading() -> None:
    checker = _load_checker_module()
    text = (
        "# Changelog\n\n"
        "## [0.20.34](https://github.com/o/r/compare/v0.20.33...v0.20.34) (2026-09-22)\n\n"
        "## [0.20.33](https://github.com/o/r/compare/v0.20.32...v0.20.33) (2026-09-19)\n"
    )

    assert checker.newest_version(text) == "0.20.34"


def test_newest_version_returns_none_for_a_changelog_without_versions() -> None:
    checker = _load_checker_module()

    assert checker.newest_version("# Changelog\n\nNo releases yet.\n") is None


# ── failure classification ──────────────────────────────────────────────────


def test_untyped_commit_is_reported_as_mechanism_a() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(sha=UNTYPED_SHA, subject="Publish adapter-install-sop-v2 and freeze the v1 schema artifact")

    report = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.20.34")

    assert report.untyped == (commit,)
    assert report.undocumented == ()
    errors = checker.format_errors(report)
    assert len(errors) == 1
    assert "[A:" in errors[0]
    assert "521df1fa" in errors[0]
    assert "0.20.34" in errors[0]


def test_legacy_untyped_baseline_commits_are_accepted_only_for_0_22_0() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="521df1fa2156d308b240228fd8ff4c11199bc0c9",
        subject="Publish adapter-install-sop-v2 and freeze the v1 schema artifact",
    )

    baseline = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.22.0")
    assert baseline.legacy_untyped == (commit,)
    assert baseline.failures == ()

    later = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.22.1")
    assert later.legacy_untyped == ()
    assert later.untyped == (commit,)


def test_accepted_untyped_commit_is_version_scoped() -> None:
    """The 0.22.6 squash-title exception must not weaken the gate elsewhere."""
    checker = _load_checker_module()
    sha = "5f925f7e2a7b97b552d73ec1cca14aaab32eeef5"
    commit = checker.Commit(sha=sha, subject="Use RMCP for MCP 2026 transport (#2975)")

    accepted = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.22.6")
    assert accepted.legacy_untyped == (commit,)
    assert accepted.failures == ()

    other_version = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.22.7")
    assert other_version.legacy_untyped == ()
    assert other_version.untyped == (commit,)

    other_commit = checker.Commit(sha="f" * 40, subject="Untyped change (#9999)")
    assert checker.check_commits([other_commit], "", HIDDEN_TYPES, version="0.22.6").untyped == (other_commit,)


@pytest.mark.parametrize(
    ("version", "sha", "notes", "accepted"),
    [
        ("0.22.8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "Documented c351dc7b.", True),
        ("0.22.8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "", False),
        ("0.22.8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "PR #3150 only.", False),
        ("0.22.7", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "Documented c351dc7b.", False),
        ("0.22.9", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "Documented c351dc7b.", False),
        ("0.22.8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc9", "Documented c351dc7b.", False),
        ("0.22.8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc8", "c351dc7b6b4a259eadb440c09d6a3280e94ccfc9", False),
    ],
)
def test_documented_historical_untyped_commit_requires_exact_release(version, sha, notes, accepted) -> None:
    checker = _load_checker_module()
    commit = checker.Commit(sha=sha, subject="[WIP] DO NOT MERGE (#3150)")
    report = checker.check_commits([commit], notes, HIDDEN_TYPES, version=version)
    assert report.legacy_untyped == ((commit,) if accepted else ())
    assert report.untyped == (() if accepted else (commit,))
    assert report.failures == (() if accepted else (commit,))


def test_undeclared_type_is_reported_as_mechanism_a() -> None:
    """A type release-please never declares is dropped, not merely missed.

    Reporting it as mechanism B would tell the author to regenerate the release
    PR, which cannot add an undeclared type to the notes.
    """
    checker = _load_checker_module()
    commit = checker.Commit(sha="adabad4f" + "0" * 32, subject="bump: version 0.9.0 -> 0.10.0")

    report = checker.check_commits([commit], "", HIDDEN_TYPES, visible_types=VISIBLE_TYPES, version="0.20.34")

    assert report.undeclared == (commit,)
    assert report.checked == ()
    errors = checker.format_errors(report)
    assert len(errors) == 1
    assert "[A:undeclared-type]" in errors[0]
    assert "docs/feat/fix/perf/refactor" in errors[0]


def test_breaking_marker_exempts_an_undeclared_type() -> None:
    """release-please renders breaking commits whatever their type is."""
    checker = _load_checker_module()
    commit = checker.Commit(sha="c4c51e71" + "0" * 32, subject="bump!: drop the legacy installer")

    report = checker.check_commits([commit], "", HIDDEN_TYPES, visible_types=VISIBLE_TYPES, version="0.20.34")

    assert report.undeclared == ()
    assert report.checked == (commit,)
    assert report.undocumented == (commit,)


def test_undeclared_rule_is_inert_without_visible_types() -> None:
    """Callers that pass no declared types keep the plain hidden/visible split."""
    checker = _load_checker_module()
    commit = checker.Commit(sha="adabad4f" + "0" * 32, subject="bump: version 0.9.0 -> 0.10.0")

    report = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.20.34")

    assert report.undeclared == ()
    assert report.checked == (commit,)


def test_documented_commit_is_not_reported() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha="b3180a3941415e67520b10a5ad1eb4a625deea2b",
        subject="feat(catalog): add sop_version and sop_schema_digest to CatalogInstall (#2518)",
    )
    notes = "* **catalog:** add sop_version ([b3180a3](https://github.com/o/r/commit/b3180a3941415e67520b10a5ad1eb4a625deea2b))"

    report = checker.check_commits([commit], notes, HIDDEN_TYPES, version="0.20.34")

    assert report.checked == (commit,)
    assert report.failures == ()


def test_visible_commit_missing_from_notes_is_reported_as_mechanism_b() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha=POST_NOTES_SHAS[0],
        subject="fix(gateway): report broken list_skills pages instead of dropping rows (#2548)",
    )
    notes = "* **catalog:** add sop_version ([b3180a3])\n"

    report = checker.check_commits([commit], notes, HIDDEN_TYPES, version="0.20.34")

    assert report.undocumented == (commit,)
    errors = checker.format_errors(report)
    assert len(errors) == 1
    assert "[B:" in errors[0]
    assert "c4369107" in errors[0]
    assert "PR #2548" in errors[0]


def _write_git_repo(tmp_path: Path, subject: str) -> None:
    """Create a two-commit repository whose tip carries ``subject``."""
    subprocess.run(["git", "init", "-q"], cwd=str(tmp_path), check=True, capture_output=True)
    subprocess.run(["git", "config", "user.email", "ci@example.com"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "config", "user.name", "CI"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", "chore: seed"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\nmore\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", subject], cwd=str(tmp_path), check=True)


def test_read_commits_decodes_non_ascii_subjects_as_utf8(tmp_path: Path) -> None:
    """Subjects hold typographic characters; decoding must not follow the locale.

    A non-UTF-8 console turned the em dash in ``8a861522`` into a
    UnicodeDecodeError whose exit code was indistinguishable from a real notes
    gap, so read_commits pins UTF-8 instead of inheriting the host encoding.
    """
    checker = _load_checker_module()
    _write_git_repo(tmp_path, "feat(verification): behavior verification contract \u2014 state export")

    commits = checker.read_commits(tmp_path, "HEAD~1", "HEAD")

    assert len(commits) == 1
    assert commits[0].subject.endswith("contract \u2014 state export")


def test_commit_pr_label_falls_back_when_no_pr_is_referenced() -> None:
    checker = _load_checker_module()

    assert checker.Commit(sha=UNTYPED_SHA, subject="Publish adapter-install-sop-v2").pr_label == "no PR reference"


def test_report_failures_orders_mechanism_a_before_b() -> None:
    checker = _load_checker_module()
    untyped = checker.Commit(sha=UNTYPED_SHA, subject="Publish adapter-install-sop-v2")
    undocumented = checker.Commit(
        sha=POST_NOTES_SHAS[1],
        subject="fix(skills): bound list_skills pages so multi-DCC context stays flat (#2547)",
    )

    report = checker.check_commits([undocumented, untyped], "", HIDDEN_TYPES, version="0.20.34")

    assert report.failures == (untyped, undocumented)


def test_main_reports_errors_and_returns_failure(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    _config(
        tmp_path,
        [
            {"type": "feat", "section": "Features", "hidden": False},
            {"type": "chore", "section": "Miscellaneous Chores", "hidden": True},
        ],
    )
    (tmp_path / "CHANGELOG.md").write_text(
        "## [0.20.34](https://github.com/o/r/compare/v0.20.33...v0.20.34) (2026-09-22)\n\n### Features\n\n"
        "* **catalog:** add sop_version ([b3180a3])\n",
        encoding="utf-8",
    )
    notes = tmp_path / "notes.md"
    notes.write_text(
        "## [0.20.34](https://github.com/o/r/compare/v0.20.33...v0.20.34) (2026-09-22)\n\n"
        "### Features\n\n* **catalog:** add sop_version ([b3180a3])\n",
        encoding="utf-8",
    )
    # A private repository with a single untyped commit and no release commit.
    subprocess.run(["git", "init", "-q"], cwd=str(tmp_path), check=True, capture_output=True)
    subprocess.run(["git", "config", "user.email", "ci@example.com"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "config", "user.name", "CI"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", "feat(catalog): add sop_version"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "tag", "v0.20.33"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\nmore\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", "Publish adapter-install-sop-v2"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "tag", "v0.20.34"], cwd=str(tmp_path), check=True)

    assert checker.main(["--root", str(tmp_path), "--version", "0.20.34", "--notes-file", str(notes)]) == 1
    assert "[A:untyped-commit]" in capsys.readouterr().err


# ── post-notes policy: mechanism B warns, mechanism A blocks ────────────────


def test_mechanism_b_is_a_warning_under_the_warn_policy() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha=POST_NOTES_SHAS[0],
        subject="fix(gateway): report broken list_skills pages instead of dropping rows (#2548)",
    )
    report = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.20.40")

    errors, warnings = checker.format_diagnostics(report, "warn")

    assert errors == []
    assert len(warnings) == 1
    assert "[B:post-notes-commit]" in warnings[0]
    assert "c4369107" in warnings[0]
    # The report stays policy-free: it saw the gap, the caller decides the severity.
    assert report.failures == (commit,)


def test_mechanism_a_stays_blocking_under_the_warn_policy() -> None:
    """A title is still fixable, so the warn policy must not excuse it."""
    checker = _load_checker_module()
    untyped = checker.Commit(sha=UNTYPED_SHA, subject="Publish adapter-install-sop-v2")
    undocumented = checker.Commit(
        sha=POST_NOTES_SHAS[0],
        subject="fix(gateway): report broken list_skills pages instead of dropping rows (#2548)",
    )
    report = checker.check_commits([undocumented, untyped], "", HIDDEN_TYPES, version="0.20.40")

    errors, warnings = checker.format_diagnostics(report, "warn")

    assert len(errors) == 1
    assert "[A:untyped-commit]" in errors[0]
    assert len(warnings) == 1


def test_format_errors_blocks_every_mechanism() -> None:
    """The default policy: the pre-merge guard relies on it staying strict."""
    checker = _load_checker_module()
    commit = checker.Commit(
        sha=POST_NOTES_SHAS[0],
        subject="fix(gateway): report broken list_skills pages instead of dropping rows (#2548)",
    )
    report = checker.check_commits([commit], "", HIDDEN_TYPES, version="0.20.40")

    errors, warnings = checker.format_diagnostics(report)

    assert warnings == []
    assert len(errors) == 1
    assert errors == checker.format_errors(report)


def test_format_diagnostics_rejects_an_unknown_policy() -> None:
    checker = _load_checker_module()
    report = checker.check_commits([], "", HIDDEN_TYPES, version="0.20.40")

    with pytest.raises(checker.ReleaseNotesError):
        checker.format_diagnostics(report, "ignore")


def test_the_addendum_cites_every_post_notes_commit() -> None:
    checker = _load_checker_module()
    late = checker.Commit(sha=POST_NOTES_SHAS[0], subject="fix(gateway): report broken pages (#2548)")
    later = checker.Commit(sha=POST_NOTES_SHAS[1], subject="fix(skills): bound list_skills pages (#2547)")
    notes = "* **catalog:** add sop_version ([b3180a3])\n"

    addendum = checker.format_addendum(checker.check_commits([later, late], notes, HIDDEN_TYPES, version="0.20.40"))

    assert addendum is not None
    assert addendum.startswith(checker.ADDENDUM_MARKER)
    assert "c4369107" in addendum and "dc0e6c21" in addendum
    assert "PR #2548" in addendum and "PR #2547" in addendum
    # Citing the sha is what makes the append self-clearing: the gate reads the
    # addendum back as notes and stops reporting the same gap.
    assert checker.is_documented(POST_NOTES_SHAS[0], addendum)
    assert checker.is_documented(POST_NOTES_SHAS[1], addendum)


def test_a_complete_window_has_no_addendum() -> None:
    checker = _load_checker_module()
    commit = checker.Commit(
        sha=POST_NOTES_SHAS[0],
        subject="fix(gateway): report broken pages (#2548)",
    )

    assert checker.format_addendum(checker.check_commits([commit], "", HIDDEN_TYPES, version="0.20.40")) is not None
    assert checker.format_addendum(checker.check_commits([], "", HIDDEN_TYPES, version="0.20.40")) is None


def _write_window_repo(tmp_path: Path, second_subject: str) -> str:
    """Create a v0.20.39..v0.20.40 repository whose only new commit is ``second_subject``.

    Returns the full sha of that commit, so a caller can write notes that cite
    it: git mints fresh object ids here, so a hard-coded sha can never match.
    """
    subprocess.run(["git", "init", "-q"], cwd=str(tmp_path), check=True, capture_output=True)
    subprocess.run(["git", "config", "user.email", "ci@example.com"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "config", "user.name", "CI"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", "feat(catalog): add sop_version"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "tag", "v0.20.39"], cwd=str(tmp_path), check=True)
    (tmp_path / "file.txt").write_text("seed\nmore\n", encoding="utf-8")
    subprocess.run(["git", "add", "file.txt"], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "commit", "-q", "-m", second_subject], cwd=str(tmp_path), check=True)
    subprocess.run(["git", "tag", "v0.20.40"], cwd=str(tmp_path), check=True)
    completed = subprocess.run(
        ["git", "rev-parse", "v0.20.40"],
        cwd=str(tmp_path),
        check=True,
        capture_output=True,
        text=True,
    )
    return completed.stdout.strip()


def test_main_writes_the_addendum_and_passes_under_the_warn_policy(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    _config(
        tmp_path,
        [
            {"type": "feat", "section": "Features", "hidden": False},
            {"type": "fix", "section": "Bug Fixes", "hidden": False},
            {"type": "chore", "section": "Miscellaneous Chores", "hidden": True},
        ],
    )
    (tmp_path / "CHANGELOG.md").write_text(
        "## [0.20.40](https://github.com/o/r/compare/v0.20.39...v0.20.40) (2026-10-02)\n\n### Features\n\n"
        "* **catalog:** add sop_version ([b3180a3])\n",
        encoding="utf-8",
    )
    notes = tmp_path / "notes.md"
    notes.write_text(
        "## [0.20.40](https://github.com/o/r/compare/v0.20.39...v0.20.40) (2026-10-02)\n\n"
        "### Features\n\n* **catalog:** add sop_version ([b3180a3])\n",
        encoding="utf-8",
    )
    _write_window_repo(
        tmp_path, "fix(ci): skip publish-winget cleanly while DccMcp.DccMcpCli awaits onboarding (#2653)"
    )
    addendum = tmp_path / "release-notes-addendum.md"

    exit_code = checker.main(
        [
            "--root",
            str(tmp_path),
            "--version",
            "0.20.40",
            "--notes-file",
            str(notes),
            "--post-notes-policy",
            "warn",
            "--addendum-file",
            str(addendum),
        ]
    )
    errors = capsys.readouterr().err

    # The whole point: a late commit no longer holds the release hostage, and
    # it is still reported as a warning instead of vanishing.
    assert exit_code == 0
    assert "::error::" not in errors
    assert "[B:post-notes-commit]" in errors
    text = addendum.read_text(encoding="utf-8")
    assert text.startswith(checker.ADDENDUM_MARKER)
    assert "fix(ci): skip publish-winget cleanly" in text
    # Written as bytes: Path.write_text() would emit CRLF on Windows, and the
    # release body is a Markdown document the gate has to read back.
    assert "\r\n" not in addendum.read_bytes().decode("utf-8")


def test_main_blocks_the_same_window_without_the_warn_policy(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _default_config(tmp_path)
    (tmp_path / "CHANGELOG.md").write_text(
        "## [0.20.40](https://github.com/o/r/compare/v0.20.39...v0.20.40) (2026-10-02)\n\n### Features\n\n"
        "* **catalog:** add sop_version ([b3180a3])\n",
        encoding="utf-8",
    )
    _write_window_repo(
        tmp_path, "fix(ci): skip publish-winget cleanly while DccMcp.DccMcpCli awaits onboarding (#2653)"
    )

    assert checker.main(["--root", str(tmp_path), "--version", "0.20.40"]) == 1


def test_main_writes_no_addendum_for_a_complete_window(tmp_path: Path) -> None:
    checker = _load_checker_module()
    _default_config(tmp_path)
    # The notes cite the real sha git just minted, so this is a window whose
    # only commit is documented - the case that must produce no addendum.
    sha = _write_window_repo(tmp_path, "feat(catalog): add sop_version")
    (tmp_path / "CHANGELOG.md").write_text(
        "## [0.20.40](https://github.com/o/r/compare/v0.20.39...v0.20.40) (2026-10-02)\n\n### Features\n\n"
        f"* **catalog:** add sop_version ([{sha[:SHORT_SHA_LEN]}])\n",
        encoding="utf-8",
    )
    addendum = tmp_path / "release-notes-addendum.md"

    exit_code = checker.main(
        [
            "--root",
            str(tmp_path),
            "--version",
            "0.20.40",
            "--post-notes-policy",
            "warn",
            "--addendum-file",
            str(addendum),
        ]
    )

    assert exit_code == 0
    assert not addendum.exists()


# ── repository replays ──────────────────────────────────────────────────────


@pytest.mark.skipif(not _tag_present("v0.20.34"), reason="v0.20.34 tag is not available in this checkout")
def test_replay_0_20_34_reports_the_three_known_gaps(capsys) -> None:
    checker = _load_checker_module()

    exit_code = checker.main(
        ["--root", str(REPO_ROOT), "--prev-tag", "v0.20.33", "--release-tag", "v0.20.34", "--version", "0.20.34"]
    )
    captured = capsys.readouterr()

    assert exit_code == 1
    errors = captured.err
    # Mechanism A: the untyped squash title release-please dropped entirely.
    assert "521df1fa" in errors
    assert errors.count("[A:untyped-commit]") == 1
    # Mechanism B: both commits that landed after the notes were regenerated.
    assert "c436910" in errors
    assert "dc0e6c2" in errors
    assert errors.count("[B:post-notes-commit]") == 2


@pytest.mark.skipif(not _tag_present("v0.20.34"), reason="v0.20.34 tag is not available in this checkout")
def test_replay_0_20_34_stays_quiet_about_hidden_types(capsys) -> None:
    checker = _load_checker_module()
    commits = checker.read_commits(REPO_ROOT, "v0.20.33", "v0.20.34")
    section = checker.changelog_section((REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8"), "0.20.34")
    assert section is not None
    report = checker.check_commits(
        commits, section, checker.load_hidden_types(REPO_ROOT / "release-please-config.json")
    )

    assert len(report.hidden) == 13

    checker.main(
        ["--root", str(REPO_ROOT), "--prev-tag", "v0.20.33", "--release-tag", "v0.20.34", "--version", "0.20.34"]
    )
    errors = capsys.readouterr().err

    for commit in report.hidden:
        assert commit.short_sha not in errors


@pytest.mark.skipif(not _tag_present("v0.20.33"), reason="v0.20.33 tag is not available in this checkout")
def test_replay_0_20_33_is_a_clean_baseline() -> None:
    checker = _load_checker_module()

    assert (
        checker.main(
            ["--root", str(REPO_ROOT), "--prev-tag", "v0.20.32", "--release-tag", "v0.20.33", "--version", "0.20.33"]
        )
        == 0
    )


@pytest.mark.skipif(not _tag_present("v0.20.23"), reason="v0.20.23 tag is not available in this checkout")
def test_replay_0_20_23_is_clean_across_a_wide_window(capsys) -> None:
    """Noise guard: a wide window with 8 hidden commits must stay silent.

    The 0.20.32..0.20.33 baseline carries a single user-visible commit, so it
    cannot detect a gate that simply reports everything it sees. This window is
    the real false-positive guard.

    Two of its commits carry a visible type and touch nothing but ``.github/``
    and ``tests/``, so they count as contributor-only and leave ``checked`` at
    88 rather than 90. Raising this number means the contributor-only rule got
    narrower; lowering it silently is how the gate starts reporting everything.
    """
    checker = _load_checker_module()

    assert (
        checker.main(
            ["--root", str(REPO_ROOT), "--prev-tag", "v0.20.22", "--release-tag", "v0.20.23", "--version", "0.20.23"]
        )
        == 0
    )

    commits = checker.read_commits(REPO_ROOT, "v0.20.22", "v0.20.23")
    section = checker.changelog_section((REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8"), "0.20.23")
    assert section is not None
    report = checker.check_commits(
        commits, section, checker.load_hidden_types(REPO_ROOT / "release-please-config.json")
    )

    assert len(report.hidden) == 8
    assert len(report.contributor) == 2
    assert len(report.checked) == 88
    assert report.failures == ()


@pytest.mark.skipif(not _tag_present("v0.20.34"), reason="v0.20.34 tag is not available in this checkout")
def test_release_body_addendum_clears_the_mechanism_b_gaps(tmp_path: Path, capsys) -> None:
    checker = _load_checker_module()
    addendum = tmp_path / "release-body.md"
    addendum.write_text(
        (
            (REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8").split("## [0.20.33]")[0]
            + f"## Release notes addendum\n\n"
            f"* fix(skills) ([#2547](https://github.com/o/r/pull/2547)) ([dc0e6c2](https://github.com/o/r/commit/{POST_NOTES_SHAS[1]}))\n"
            f"* fix(gateway) ([#2548](https://github.com/o/r/pull/2548)) ([c436910](https://github.com/o/r/commit/{POST_NOTES_SHAS[0]}))\n"
        ),
        encoding="utf-8",
    )

    exit_code = checker.main(
        [
            "--root",
            str(REPO_ROOT),
            "--prev-tag",
            "v0.20.33",
            "--release-tag",
            "v0.20.34",
            "--version",
            "0.20.34",
            "--notes-file",
            str(addendum),
        ]
    )
    errors = capsys.readouterr().err

    # Only the untyped title remains: an addendum documents a post-notes commit
    # but cannot retroactively give it a conventional-commit type.
    assert exit_code == 1
    assert "[B:post-notes-commit]" not in errors
    assert "[A:untyped-commit]" in errors


# ── workflow wiring ─────────────────────────────────────────────────────────


def test_release_pr_guard_runs_the_notes_gate() -> None:
    workflow = RELEASE_PR_GUARD_WORKFLOW.read_text(encoding="utf-8")

    assert "scripts/ci/check_release_notes.py" in workflow

    # It is the only remaining hard gate for mechanism B: the release
    # workflow downgrades to `warn` once the tag exists, and a merge-time
    # gap is still fixable here by regenerating the release PR. Passing
    # --post-notes-policy would hand the last blocking check away silently.
    assert "--post-notes-policy" not in workflow


def test_the_wiring_helper_reads_commands_and_not_their_comments() -> None:
    """Guard the guard: a comment-reading join would make both tests below lie.

    The run block in ``validate-release-version`` explains the warn policy in a
    shell comment that quotes the flag. A helper that kept comment lines passed
    with the flag itself flipped to ``fail`` - i.e. with this issue's original
    defect restored - so this asserts the helper drops them.
    """
    gate_run = _release_job_commands("validate-release-version")

    assert "# " not in gate_run
    assert "--post-notes-policy warn" in gate_run
    assert "--post-notes-policy fail" not in gate_run


def test_release_workflow_runs_the_notes_gate_in_warn_mode() -> None:
    """The gate that blocks four PyPI routes must run the gate, in warn mode.

    Scoped to the job's own steps, not to the file: the addendum job runs the
    same script with the same flag for a different purpose, so a file-wide
    substring assertion stays green even if this job drops the check entirely -
    which is exactly the defect this change exists to prevent.
    """
    gate_run = _release_job_commands("validate-release-version")

    assert "check_release_notes.py" in gate_run
    # Once the tag exists nobody can regenerate the notes, so a late commit is
    # documented by an addendum instead of withholding four PyPI routes. The
    # pre-merge guard keeps the strict policy; see
    # test_release_pr_guard_runs_the_notes_gate.
    assert "--post-notes-policy warn" in gate_run


def test_release_workflow_documents_the_gap_it_stops_blocking_on() -> None:
    """Downgrading a gate is only acceptable if the gap is still recorded."""
    checker = _load_checker_module()
    addendum_run = _release_job_commands("document-release-notes-addendum")

    assert "--addendum-file" in addendum_run
    # The marker the script writes is the marker the workflow greps for; a
    # change on either side alone would silently stack addenda on re-runs.
    assert checker.ADDENDUM_MARKER in addendum_run

    # The py37 grammar guarantee lives in the `py37 syntax check` CI lane, which
    # compiles scripts/ and tests/ with a real Python 3.7 interpreter. It is not
    # re-checked here: ast.parse's feature_version only exists on Python 3.8+,
    # so asserting it from inside the suite would fail on the py37 lane itself.

    # The py37 grammar guarantee lives in the `py37 syntax check` CI lane, which
    # compiles scripts/ and tests/ with a real Python 3.7 interpreter. It is not
    # re-checked here: ast.parse's feature_version only exists on Python 3.8+,
    # so asserting it from inside the suite would fail on the py37 lane itself.
