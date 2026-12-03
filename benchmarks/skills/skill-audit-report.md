# DCC-MCP Skill Audit Report

Schema `dcc-mcp-skill-audit-report-v2`. 20 findings adjudicated, 0 unresolved; 12 task-chain fixture runs.

## Static before/after

| metric | before | after |
|---|---:|---:|
| broken_or_missing_contracts | 11 | 0 |
| estimated_tokens | 26360 | 26360 |
| example_count | 15 | 15 |
| fixed_flow_findings | 1 | 1 |
| fixture_count | 0 | 0 |
| high_findings | 13 | 13 |
| largest_skill_lines | 632 | 632 |
| legacy_route_mentions | 6 | 6 |
| low_findings | 0 | 0 |
| medium_findings | 7 | 7 |
| production_count | 16 | 16 |
| progressive_loading_findings | 2 | 2 |
| skill_count | 31 | 31 |
| total_lines | 3602 | 3602 |
| unknown_next_tools | 1 | 1 |
| unqualified_next_tools | 1 | 1 |

after.broken_or_missing_contracts is re-derived from finding after_state; the other counters are the baseline scan and are not re-measured here.

## Findings

### fixed — skills/dcc-mcp/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp/SKILL.md
- **Change:** Made ui_control__* the primary route; legacy app_ui__* identifiers remain only in one compatibility note.

### fixed — skills/dcc-mcp/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp/SKILL.md
- **Change:** Made ui_control__* the primary route; legacy app_ui__* identifiers remain only in one compatibility note.

### fixed — skills/dcc-mcp/SKILL.md (medium)

- **Evidence:** fixed workflow markers found: 4
- **Affected:** skills/dcc-mcp/SKILL.md
- **Change:** Replaced mandatory Step 0-5 / MUST sequences with a result-driven conditional decision table.

### fixed — skills/dcc-mcp-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/ADAPTER_WORKFLOW.md
- **Affected:** skills/dcc-mcp-creator/SKILL.md, docs/guide/new-adapter-onboarding.md
- **Change:** Repaired to the resolvable docs/guide/new-adapter-onboarding.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/HOST_PATTERN_MATRIX.md
- **Affected:** skills/dcc-mcp-creator/SKILL.md, docs/guide/adapter-compatibility-matrix.md
- **Change:** Repaired to the resolvable docs/guide/adapter-compatibility-matrix.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/CORE_ESCALATION_CHECKLIST.md
- **Affected:** skills/dcc-mcp-creator/SKILL.md, docs/guide/adapter-release-checklist.md
- **Change:** Repaired to the resolvable docs/guide/adapter-release-checklist.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/TESTING_AND_RELEASE.md
- **Affected:** skills/dcc-mcp-creator/SKILL.md, docs/guide/adapter-install-lifecycle.md
- **Change:** Repaired to the resolvable docs/guide/adapter-install-lifecycle.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-creator/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp-creator/SKILL.md
- **Change:** Made ui_control__* and DCC_MCP_UI_CONTROL_* the sole names; removed legacy environment variables.

### fixed — skills/dcc-mcp-creator/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp-creator/SKILL.md
- **Change:** Made ui_control__* and DCC_MCP_UI_CONTROL_* the sole names; removed legacy environment variables.

### fixed — skills/dcc-mcp-skills-creator/SKILL.md (high)

- **Evidence:** declared sibling resource is missing: tools.yaml
- **Affected:** skills/dcc-mcp-skills-creator/SKILL.md
- **Change:** Removed the undeclared tools.yaml resource from this package; tool declarations belong to the published @loonghao/dcc-mcp-skills-creator package.

### fixed — skills/dcc-mcp-skills-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/AUTHORING_WORKFLOW.md
- **Affected:** skills/dcc-mcp-skills-creator/SKILL.md, docs/guide/agents-reference.md
- **Change:** Repaired to the resolvable docs/guide/agents-reference.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-skills-creator/SKILL.md (high)

- **Evidence:** local reference does not exist: references/DCC_TOOL_CONTRACTS.md
- **Affected:** skills/dcc-mcp-skills-creator/SKILL.md, docs/guide/skills.md
- **Change:** Repaired to the resolvable docs/guide/skills.md target.
- **After-state:** resolved_by_rewrite

### fixed — skills/dcc-mcp-skills-creator/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp-skills-creator/SKILL.md
- **Change:** Made ui_control__* the primary route; legacy identifiers isolated in compatibility notes.

### fixed — skills/dcc-mcp-skills-creator/SKILL.md (medium)

- **Evidence:** legacy UI route or environment name appears in the primary Skill
- **Affected:** skills/dcc-mcp-skills-creator/SKILL.md
- **Change:** Made ui_control__* the primary route; legacy identifiers isolated in compatibility notes.

### fixed — skills/marketplace-create-extension/tools.yaml (high)

- **Evidence:** next-tools entry does not resolve to a declared action: dcc_mcp_skills_creator__validate_skill_dir
- **Affected:** skills/marketplace-create-extension/tools.yaml, skills/marketplace-create-extension/SKILL.md
- **Change:** Removed the follow-up to the non-existent MCP action; SKILL.md points to dcc_mcp_core.validate_skill() / dccmcp lint.

### fixed — python/dcc_mcp_core/skills/verification/tools.yaml (high)

- **Evidence:** next-tools entry is not fully qualified: image_stats
- **Affected:** python/dcc_mcp_core/skills/verification/tools.yaml
- **Change:** Qualified the follow-up to verification__image_stats and verified it resolves to a declared action.

### fixed — examples/skills/ffmpeg-media/tools.yaml (high)

- **Evidence:** source_file does not exist: scripts/extract_frames.py
- **Affected:** examples/skills/ffmpeg-media/tools.yaml, examples/skills/ffmpeg-media/scripts/extract_frames.py
- **Change:** Added the missing executable entry point; the production media skill has the same helper but example packages must be self-contained.
- **After-state:** resolved

### fixed — examples/skills/git-automation/tools.yaml (high)

- **Evidence:** source_file does not exist: scripts/log.py
- **Affected:** examples/skills/git-automation/tools.yaml, examples/skills/git-automation/scripts/log.py
- **Change:** Added the missing git log entry point matching the declared tool schema.
- **After-state:** resolved

### fixed — examples/skills/git-automation/tools.yaml (high)

- **Evidence:** source_file does not exist: scripts/diff.py
- **Affected:** examples/skills/git-automation/tools.yaml, examples/skills/git-automation/scripts/diff.py
- **Change:** Added the missing git diff entry point matching the declared tool schema.
- **After-state:** resolved

### fixed — examples/skills/maya-geometry/tools.yaml (high)

- **Evidence:** source_file does not exist: scripts/bevel_edges.py
- **Affected:** examples/skills/maya-geometry/tools.yaml, examples/skills/maya-geometry/scripts/bevel_edges.py
- **Change:** Added the missing Maya bevel entry point; the create_sphere/create_joint scripts in this package establish the pattern.
- **After-state:** resolved

## Discovery metrics

From `skills-bench report`, corpus schema `skills-corpus-v2`.

| scale | group | top-1 | top-5 | MRR@10 |
|---:|---|---:|---:|---:|
| 300 | dcc_filtered/all | 0.899 | 0.959 | 0.927 |
| 300 | dcc_filtered/hard_negative | 0.909 | 0.957 | 0.932 |
| 300 | dcc_filtered/clean | 0.892 | 0.960 | 0.922 |
| 300 | dcc_filtered/literal | 0.884 | 0.963 | 0.920 |
| 300 | dcc_filtered/paraphrase | 0.944 | 0.956 | 0.950 |
| 300 | dcc_filtered/intent | 0.920 | 0.943 | 0.929 |
| 300 | unfiltered/all | 0.842 | 0.942 | 0.890 |
| 300 | unfiltered/hard_negative | 0.802 | 0.940 | 0.871 |
| 300 | unfiltered/clean | 0.870 | 0.944 | 0.905 |
| 300 | unfiltered/literal | 0.854 | 0.955 | 0.904 |
| 300 | unfiltered/paraphrase | 0.844 | 0.922 | 0.887 |
| 300 | unfiltered/intent | 0.784 | 0.909 | 0.836 |
| 1000 | dcc_filtered/all | 0.840 | 0.895 | 0.865 |
| 1000 | dcc_filtered/hard_negative | 0.893 | 0.937 | 0.915 |
| 1000 | dcc_filtered/clean | 0.806 | 0.868 | 0.833 |
| 1000 | dcc_filtered/literal | 0.815 | 0.889 | 0.849 |
| 1000 | dcc_filtered/paraphrase | 0.903 | 0.910 | 0.908 |
| 1000 | dcc_filtered/intent | 0.889 | 0.905 | 0.895 |
| 1000 | unfiltered/all | 0.797 | 0.883 | 0.838 |
| 1000 | unfiltered/hard_negative | 0.807 | 0.920 | 0.864 |
| 1000 | unfiltered/clean | 0.790 | 0.860 | 0.821 |
| 1000 | unfiltered/literal | 0.799 | 0.883 | 0.839 |
| 1000 | unfiltered/paraphrase | 0.820 | 0.903 | 0.861 |
| 1000 | unfiltered/intent | 0.760 | 0.865 | 0.812 |

## Task-chain metrics (before/after)

Baseline `skill-audit-task-chain-v1`, 12 fixture runs.

| group | success | wrong route | false reject | calls/task | valid output |
|---|---:|---:|---:|---:|---:|
| dcc_filtered/borrowed_builtin | 1.0 | 0.0 | 0.0 | 8.0 | 1.0 |
| dcc_filtered/clean | 1.0 | 0.0 | 0.0 | 6.0 | 1.0 |
| dcc_filtered/hard_negative | 1.0 | 0.0 | 0.0 | 6.666666666666667 | 1.0 |
| unfiltered/borrowed_builtin | 1.0 | 0.0 | 0.0 | 8.0 | 1.0 |
| unfiltered/clean | 1.0 | 0.0 | 0.0 | 6.0 | 1.0 |
| unfiltered/hard_negative | 1.0 | 0.0 | 0.0 | 6.666666666666667 | 1.0 |

Before/after deltas and `not_measured` reasons are preserved verbatim in the JSON artifact.
