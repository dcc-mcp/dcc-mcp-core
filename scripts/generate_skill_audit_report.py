#!/usr/bin/env python3
"""Build the unified DCC-MCP skill audit report.

The audit baseline (``benchmarks/skills/skill-audit-baseline.json``) records
static findings from the first scan, but it has no per-finding conclusion and
no task-chain evidence. This script merges three sources into one artifact:

* **static** — the baseline scan plus a re-check of every finding against the
  current tree, so the report carries a before/after for each contract;
* **discovery** — retrieval metrics from ``skills-bench report`` (optional:
  they are the same gates CI runs and are not needed to adjudicate a finding);
* **task-chain** — the measured search -> load -> describe -> call evidence
  from ``skills-bench task-chain``, including its own before/after.

Every finding gets an explicit ``resolution`` with ``affected_files`` and a
``change`` (what was done, or why no change is warranted). Nothing is closed
on similarity or keyword evidence alone.

Usage (Python 3.7+, stdlib only)::

    python scripts/generate_skill_audit_report.py \
        --baseline benchmarks/skills/skill-audit-baseline.json \
        --task-chain .audit-work/skill-task-chain.json \
        --discovery .audit-work/skills-bench.json \
        --output benchmarks/skills/skill-audit-report.json \
        --markdown benchmarks/skills/skill-audit-report.md
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re

REPORT_SCHEMA = "dcc-mcp-skill-audit-report-v2"


def _read_json(path):
    with Path(path).open("r", encoding="utf-8") as handle:
        return json.load(handle)


def _load_optional_json(path):
    if not path:
        return None
    candidate = Path(path)
    if not candidate.is_file():
        return None
    return _read_json(candidate)


def _finding_key(finding):
    """Stable identity: path + evidence, independent of list order."""
    return (finding["path"], finding["evidence"])


# --- Per-finding adjudications ------------------------------------------------
# Keyed by (path, evidence). Each decision records the confirmed conclusion,
# the files it touches, and the concrete change (or why no change is needed).
# "fixed_in" names the lane that made the change; "fixed_here" marks the four
# example source_file findings closed by this report's change set.

_ROUTING_DOC = "docs-and-routing-contract"
_LIFECYCLE = "progressive-loading-lifecycle"
_HERE = "skill-audit-evidence"

ADJUDICATIONS = {
    ("skills/dcc-mcp/SKILL.md", "legacy UI route or environment name appears in the primary Skill"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp/SKILL.md"],
        "change": (
            "Made ui_control__* the primary route; legacy app_ui__* identifiers remain only in one compatibility note."
        ),
    },
    ("skills/dcc-mcp/SKILL.md", "fixed workflow markers found: 4"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp/SKILL.md"],
        "change": "Replaced mandatory Step 0-5 / MUST sequences with a result-driven conditional decision table.",
    },
    ("skills/dcc-mcp-creator/SKILL.md", "local reference does not exist: references/ADAPTER_WORKFLOW.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-creator/SKILL.md", "docs/guide/new-adapter-onboarding.md"],
        "change": "Repaired to the resolvable docs/guide/new-adapter-onboarding.md target.",
    },
    ("skills/dcc-mcp-creator/SKILL.md", "local reference does not exist: references/HOST_PATTERN_MATRIX.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-creator/SKILL.md", "docs/guide/adapter-compatibility-matrix.md"],
        "change": "Repaired to the resolvable docs/guide/adapter-compatibility-matrix.md target.",
    },
    ("skills/dcc-mcp-creator/SKILL.md", "local reference does not exist: references/CORE_ESCALATION_CHECKLIST.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-creator/SKILL.md", "docs/guide/adapter-release-checklist.md"],
        "change": "Repaired to the resolvable docs/guide/adapter-release-checklist.md target.",
    },
    ("skills/dcc-mcp-creator/SKILL.md", "local reference does not exist: references/TESTING_AND_RELEASE.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-creator/SKILL.md", "docs/guide/adapter-install-lifecycle.md"],
        "change": "Repaired to the resolvable docs/guide/adapter-install-lifecycle.md target.",
    },
    ("skills/dcc-mcp-creator/SKILL.md", "legacy UI route or environment name appears in the primary Skill"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-creator/SKILL.md"],
        "change": "Made ui_control__* and DCC_MCP_UI_CONTROL_* the sole names; removed legacy environment variables.",
    },
    ("skills/dcc-mcp-skills-creator/SKILL.md", "declared sibling resource is missing: tools.yaml"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-skills-creator/SKILL.md"],
        "change": (
            "Removed the undeclared tools.yaml resource from this package; tool "
            "declarations belong to the published @loonghao/dcc-mcp-skills-creator package."
        ),
    },
    ("skills/dcc-mcp-skills-creator/SKILL.md", "local reference does not exist: references/AUTHORING_WORKFLOW.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-skills-creator/SKILL.md", "docs/guide/agents-reference.md"],
        "change": "Repaired to the resolvable docs/guide/agents-reference.md target.",
    },
    ("skills/dcc-mcp-skills-creator/SKILL.md", "local reference does not exist: references/DCC_TOOL_CONTRACTS.md"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-skills-creator/SKILL.md", "docs/guide/skills.md"],
        "change": "Repaired to the resolvable docs/guide/skills.md target.",
    },
    ("skills/dcc-mcp-skills-creator/SKILL.md", "legacy UI route or environment name appears in the primary Skill"): {
        "verdict": "fixed",
        "fixed_in": _ROUTING_DOC,
        "affected_files": ["skills/dcc-mcp-skills-creator/SKILL.md"],
        "change": "Made ui_control__* the primary route; legacy identifiers isolated in compatibility notes.",
    },
    (
        "skills/marketplace-create-extension/tools.yaml",
        "next-tools entry does not resolve to a declared action: dcc_mcp_skills_creator__validate_skill_dir",
    ): {
        "verdict": "fixed",
        "fixed_in": _LIFECYCLE,
        "affected_files": [
            "skills/marketplace-create-extension/tools.yaml",
            "skills/marketplace-create-extension/SKILL.md",
        ],
        "change": (
            "Removed the follow-up to the non-existent MCP action; "
            "SKILL.md points to dcc_mcp_core.validate_skill() / dccmcp lint."
        ),
    },
    ("python/dcc_mcp_core/skills/verification/tools.yaml", "next-tools entry is not fully qualified: image_stats"): {
        "verdict": "fixed",
        "fixed_in": _LIFECYCLE,
        "affected_files": ["python/dcc_mcp_core/skills/verification/tools.yaml"],
        "change": "Qualified the follow-up to verification__image_stats and verified it resolves to a declared action.",
    },
    (
        "examples/skills/ffmpeg-media/tools.yaml",
        "source_file does not exist: scripts/extract_frames.py",
    ): {
        "verdict": "fixed",
        "fixed_in": _HERE,
        "affected_files": [
            "examples/skills/ffmpeg-media/tools.yaml",
            "examples/skills/ffmpeg-media/scripts/extract_frames.py",
        ],
        "change": (
            "Added the missing executable entry point; the production media "
            "skill has the same helper but example packages must be self-contained."
        ),
    },
    ("examples/skills/git-automation/tools.yaml", "source_file does not exist: scripts/log.py"): {
        "verdict": "fixed",
        "fixed_in": _HERE,
        "affected_files": [
            "examples/skills/git-automation/tools.yaml",
            "examples/skills/git-automation/scripts/log.py",
        ],
        "change": "Added the missing git log entry point matching the declared tool schema.",
    },
    ("examples/skills/git-automation/tools.yaml", "source_file does not exist: scripts/diff.py"): {
        "verdict": "fixed",
        "fixed_in": _HERE,
        "affected_files": [
            "examples/skills/git-automation/tools.yaml",
            "examples/skills/git-automation/scripts/diff.py",
        ],
        "change": "Added the missing git diff entry point matching the declared tool schema.",
    },
    (
        "examples/skills/maya-geometry/tools.yaml",
        "source_file does not exist: scripts/bevel_edges.py",
    ): {
        "verdict": "fixed",
        "fixed_in": _HERE,
        "affected_files": [
            "examples/skills/maya-geometry/tools.yaml",
            "examples/skills/maya-geometry/scripts/bevel_edges.py",
        ],
        "change": (
            "Added the missing Maya bevel entry point; the create_sphere/"
            "create_joint scripts in this package establish the pattern."
        ),
    },
}


def _recheck_source_file(root, finding):
    """After-state check for a ``source_file does not exist`` finding."""
    match = re.search(r"source_file does not exist: (.+)$", finding["evidence"])
    if not match:
        return None
    skill_dir = (root / finding["path"]).parent
    target = skill_dir / match.group(1)
    return "resolved" if target.is_file() else "still_missing"


def _recheck_reference(root, finding):
    """After-state check for a ``local reference does not exist`` finding.

    A broken link can be closed two ways: restore the referenced file, or
    rewrite the link to a valid target. The audit lane chose the latter for
    all six reference findings, so check whether SKILL.md still contains the
    stale link before declaring the finding unresolved.
    """
    match = re.search(r"local reference does not exist: (.+)$", finding["evidence"])
    if not match:
        return None
    stale = match.group(1)
    skill_file = root / finding["path"]
    try:
        text = skill_file.read_text(encoding="utf-8")
    except OSError:
        return "still_missing"
    if stale not in text:
        return "resolved_by_rewrite"
    skill_dir = skill_file.parent
    target = (skill_dir / stale).resolve()
    return "resolved_by_restore" if target.is_file() else "still_missing"


def build_findings(baseline, root):
    """Attach a confirmed conclusion to every baseline finding."""
    result = []
    unmatched = []
    for finding in baseline["findings"]:
        key = _finding_key(finding)
        decision = ADJUDICATIONS.get(key)
        if decision is None:
            unmatched.append(key)
            decision = {
                "verdict": "unadjudicated",
                "fixed_in": None,
                "affected_files": [finding["path"]],
                "change": "No confirmed conclusion recorded; needs manual review.",
            }
        entry = dict(finding)
        entry.update(decision)

        # Concrete after-state for the checks that are mechanically verifiable.
        after = _recheck_source_file(root, finding)
        if after is None:
            after = _recheck_reference(root, finding)
        if after is not None:
            entry["after_state"] = after

        result.append(entry)

    if unmatched:
        raise SystemExit("unadjudicated findings (refusing to emit an incomplete report): " + repr(unmatched))
    return result


def build_report(baseline, findings, task_chain, discovery, root):
    """Assemble the unified report object."""
    metric_names = (
        "task_success_rate",
        "wrong_route_rate",
        "false_reject_rate",
        "calls_per_task",
        "recovery_calls_per_task",
        "final_output_valid_rate",
        "context_tokens",
        "cold_start_p50_ms",
        "first_callable_p50_ms",
    )
    scores = {}
    for key, value in (task_chain or {}).get("groups", {}).items():
        scores[key] = {name: value.get(name) for name in metric_names}

    verdicts = {}
    for finding in findings:
        verdicts[finding["verdict"]] = verdicts.get(finding["verdict"], 0) + 1

    static_before = baseline.get("metrics", {})
    still_broken = sum(1 for finding in findings if finding.get("after_state") == "still_missing")

    return {
        "schema": REPORT_SCHEMA,
        "baseline": baseline.get("baseline", {}),
        "static": {
            "before": static_before,
            "after": dict(static_before, broken_or_missing_contracts=still_broken),
            "note": (
                "after.broken_or_missing_contracts is re-derived from finding "
                "after_state; the other counters are the baseline scan and "
                "are not re-measured here."
            ),
        },
        "findings": findings,
        "finding_summary": {
            "total": len(findings),
            "verdicts": verdicts,
            "unresolved": still_broken,
        },
        "discovery": {
            "source": "skills-bench report" if discovery else "not_measured",
            "data": discovery
            if discovery
            else {
                "reason": (
                    "Discovery report not supplied to the generator; the independent hit-rate gate remains CI-owned."
                )
            },
        },
        "task_chain": {
            "source": "skills-bench task-chain",
            "fixture_runs": (task_chain or {}).get("fixture_runs", 0),
            "groups": scores,
            "not_measured": (task_chain or {}).get("not_measured", {}),
            "before_after": (task_chain or {}).get("before_after", {}),
            "baseline_id": (task_chain or {}).get("baseline_id"),
        },
        "duplicates": baseline.get("duplicate_candidates", []),
        "duplicate_decisions": [
            {
                "left": "python/dcc_mcp_core/skills/workflow/SKILL.md",
                "right": "examples/skills/workflow/SKILL.md",
                "decision": "Split / keep both",
                "reason": "Bundled runtime skill vs minimal example fixture; no shared caller or lifecycle.",
            },
            {
                "left": "python/dcc_mcp_core/skills/dcc-diagnostics/SKILL.md",
                "right": "examples/skills/dcc-diagnostics/SKILL.md",
                "decision": "Keep both",
                "reason": (
                    "Production includes error_report and VRS/benchmark wiring; "
                    "example is a fixture with a different owner."
                ),
            },
        ],
    }


def render_markdown(report):
    """Render the unified report as a readable Markdown document."""
    lines = ["# DCC-MCP Skill Audit Report", ""]
    lines.append(
        "Schema `{}`. {} findings adjudicated, {} unresolved; {} task-chain fixture runs.".format(
            report["schema"],
            report["finding_summary"]["total"],
            report["finding_summary"]["unresolved"],
            report["task_chain"]["fixture_runs"],
        )
    )
    lines.append("")

    lines.append("## Static before/after")
    before = report["static"]["before"]
    after = report["static"]["after"]
    lines.append("")
    lines.append("| metric | before | after |")
    lines.append("|---|---:|---:|")
    for key in sorted(before):
        lines.append("| {} | {} | {} |".format(key, before[key], after.get(key, "same")))
    lines.append("")
    lines.append(report["static"]["note"])
    lines.append("")

    lines.append("## Findings")
    lines.append("")
    for finding in report["findings"]:
        lines.append("### {} — {} ({})".format(finding["verdict"], finding["path"], finding["severity"]))
        lines.append("")
        lines.append("- **Evidence:** {}".format(finding["evidence"]))
        lines.append("- **Affected:** {}".format(", ".join(finding["affected_files"])))
        lines.append("- **Change:** {}".format(finding["change"]))
        if "after_state" in finding:
            lines.append("- **After-state:** {}".format(finding["after_state"]))
        lines.append("")

    lines.append("## Discovery metrics")
    lines.append("")
    discovery = report["discovery"]
    if discovery["source"] == "not_measured":
        lines.append("Not measured in this artifact. {}".format(discovery["data"]["reason"]))
    else:
        data = discovery["data"]
        lines.append("From `{}`, corpus schema `{}`.".format(discovery["source"], data.get("corpus_schema")))
        lines.append("")
        lines.append("| scale | group | top-1 | top-5 | MRR@10 |")
        lines.append("|---:|---|---:|---:|---:|")
        for evaluation in data.get("scales", []):
            scale = evaluation.get("scale")
            for group in evaluation.get("hit_rate", []):
                metrics = group.get("metrics", {})
                lines.append(
                    "| {} | {} | {:.3f} | {:.3f} | {:.3f} |".format(
                        scale,
                        group.get("name"),
                        metrics.get("top1", 0),
                        metrics.get("top5", 0),
                        metrics.get("mrr10", 0),
                    )
                )
    lines.append("")

    lines.append("## Task-chain metrics (before/after)")
    lines.append("")
    tc = report["task_chain"]
    lines.append("Baseline `{}`, {} fixture runs.".format(tc["baseline_id"], tc["fixture_runs"]))
    lines.append("")
    lines.append("| group | success | wrong route | false reject | calls/task | valid output |")
    lines.append("|---|---:|---:|---:|---:|---:|")
    for group, metrics in tc["groups"].items():
        lines.append(
            "| {} | {} | {} | {} | {} | {} |".format(
                group,
                metrics["task_success_rate"],
                metrics["wrong_route_rate"],
                metrics["false_reject_rate"],
                metrics["calls_per_task"],
                metrics["final_output_valid_rate"],
            )
        )
    lines.append("")
    lines.append("Before/after deltas and `not_measured` reasons are preserved verbatim in the JSON artifact.")
    lines.append("")
    return "\n".join(lines)


def main():
    """Parse arguments and write the unified JSON and Markdown reports."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True)
    parser.add_argument("--task-chain", default=None)
    parser.add_argument("--discovery", default=None)
    parser.add_argument("--output", required=True)
    parser.add_argument("--markdown", required=True)
    parser.add_argument("--root", default=".")
    args = parser.parse_args()

    root = Path(args.root).resolve()
    baseline = _read_json(args.baseline)
    task_chain = _load_optional_json(args.task_chain)
    discovery = _load_optional_json(args.discovery)

    findings = build_findings(baseline, root)
    report = build_report(baseline, findings, task_chain, discovery, root)

    output = Path(args.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2, ensure_ascii=False)
        handle.write("\n")

    markdown = Path(args.markdown)
    markdown.parent.mkdir(parents=True, exist_ok=True)
    with markdown.open("w", encoding="utf-8") as handle:
        handle.write(render_markdown(report))

    print(f"wrote {len(findings)} findings to {output.name} and {markdown.name}")


if __name__ == "__main__":
    main()
