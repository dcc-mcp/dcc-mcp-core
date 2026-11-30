"""Contract tests for resuming exact DCC targets without inventing identity."""

from __future__ import annotations

from pathlib import Path

from conftest import REPO_ROOT
import dcc_mcp_core

SKILL_DIR = REPO_ROOT / "skills" / "dcc-mcp"
SKILL = SKILL_DIR / "SKILL.md"
GUIDE = SKILL_DIR / "references" / "CONTINUATION.md"
CLI = SKILL_DIR / "references" / "CLI_CHEATSHEET.md"
ZERO = SKILL_DIR / "references" / "ZERO_INSTANCES_CLI.md"


def _normalized(path: Path) -> str:
    return " ".join(path.read_text(encoding="utf-8").lower().split())


def test_continuation_guidance_is_present_in_the_source_skill() -> None:
    skill = _normalized(SKILL)
    for phrase in (
        "request to continue or resume existing work carries the previously authorized instance and application document or scene",
        "stats task id or dcc ui control `session_id` identifies logical work or attribution",
        "it is not an os process id",
        "zero local registration (`live_instances: 0`, `total: 0`) proves only that no matching adapter row was found",
        "eight running `maya.exe` processes with zero registry rows require adapter diagnosis",
        "never synthesize, infer, or silently replace a process, window, instance, stats-session, or document/scene identifier",
        "an explicit independent new-task request may use a new instance or document",
    ):
        assert phrase in skill, phrase


def test_cli_and_mcp_paths_keep_exact_target_identity() -> None:
    guide = _normalized(GUIDE)
    for phrase in (
        "reattach",
        "`dccmcp list` on the cli path",
        "for mcp, read the exact instance-qualified inventory or resource",
        "same authorized process/document binding",
        "verify the document/scene before mutating it",
        "none of these values is interchangeable",
        "starting or selecting a new instance or document breaks continuation",
    ):
        assert phrase in guide, phrase


def test_zero_registry_and_session_counts_are_not_process_identity() -> None:
    cli = _normalized(CLI)
    zero = _normalized(ZERO)
    for document in (cli, zero):
        assert "does not prove" in document
        assert "closed" in document or "process-liveness" in document
    assert "`live_instances: 0` means no matching row was found" in cli
    assert "neither is an os process identity" in cli
    assert "reattach that exact authorized process/document" in zero
    assert "if the user explicitly requests an independent new task" in zero
    assert "do not reattach the prior target" in zero
    assert "including asking whether the user wants setup guidance" in zero
    assert (
        "for a continuation, do not ask setup-oriented questions or launch or replace an "
        "instance solely because `total` is zero"
    ) in zero
    assert "for a continuation, diagnose and reattach the authorized target" in cli


def test_continuation_skill_package_remains_valid() -> None:
    report = dcc_mcp_core.validate_skill(str(SKILL_DIR))
    assert report.is_clean, [(issue.severity, issue.message) for issue in report.issues]
