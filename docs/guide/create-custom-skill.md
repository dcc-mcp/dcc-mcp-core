# Create a custom DCC-MCP Skill

Turn a studio workflow into instructions an agent can reuse. Start with
`SKILL.md` for the workflow and add tool declarations when the workflow
needs to call a DCC operation.

## Start with DCC-MCP Skills Creator

The quickest way to get started is to install DCC-MCP Skills Creator in
your coding agent and give it a workflow to implement. Choose the command
for your agent.

**Codex and other supported coding agents.** Run the official installer
with Node.js and Python 3.10 or later. Replace `codex` with the ID for the
agent you use. [Supported agents and installation options](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install)

```sh
npx --yes --package https://github.com/dcc-mcp/dcc-mcp-agent-plugins/releases/latest/download/dcc-mcp-skills.tgz dcc-mcp-skills install --skill dcc-mcp-skills-creator --agent codex
```

**OpenClaw.** Install the standalone Skill. [DCC-MCP Skills Creator on ClawHub](https://clawhub.ai/loonghao/skills/dcc-mcp-skills-creator)

```sh
openclaw skills install @loonghao/dcc-mcp-skills-creator
```

Install the [DCC-MCP CLI](https://github.com/dcc-mcp/dcc-mcp-cli#install) to
run the validation step. Restart your agent if it discovers Skills only
at startup. Start a new session in your project and give the agent a
prompt with the target DCC, where to write the files, and how to tell
whether the workflow succeeds.

> Use `dcc-mcp-skills-creator` to create a Blender Skill named
> `blender-asset-handoff` under `skills/`. It should turn a proposed asset
> name, output format, and delivery destination into a handoff checklist.
> Ask for missing details. Use a single `SKILL.md` for the instructions.
> Run `dccmcp lint` on the created directory and show me the files and
> validation result.

Expect the agent to create or revise the files in your project and report
what it validated. For a tool-backed Skill, describe the operation, its
input and expected output, and whether it reads or changes the scene.

## Write the smallest Skill

Create `skills/blender-asset-handoff/SKILL.md`. Use a lowercase,
hyphen-separated name that matches the directory. Write a description
that tells the agent when to select the Skill. Set
`metadata.dcc-mcp.dcc` to the intended adapter's identifier.

```markdown
---
name: blender-asset-handoff
description: Prepare a delivery checklist when handing off a Blender asset.
metadata:
  dcc-mcp:
    dcc: blender
---

# Prepare a Blender asset handoff

1. Collect the asset name, delivery format, and destination.
2. Ask for any missing details.
3. Summarize the handoff as a checklist and list any open questions.
```

This directory is a complete instructions-only Skill. Keep studio-specific
rules and short examples in the body. Put longer reference material in
`references/` and link to it from the instructions where it is needed.

## Add a callable tool

When the workflow needs an MCP tool, add `tools.yaml` and the implementation
under `scripts/`. Add `tools: tools.yaml` beside `dcc` under
`metadata.dcc-mcp` in `SKILL.md`.

```text
skills/blender-asset-handoff/
├── SKILL.md
├── tools.yaml
└── scripts/
    └── check_asset_name.py
```

Give each tool a `snake_case` name, input and output schemas, execution mode,
thread affinity, and safety annotations. Ask Skills Creator to build these
files when you describe the tool. [Tool declarations and examples](skills.md#tooldeclaration)

## Validate and load your Skill

Run the following command from the project root. Expect zero errors. You
can run lint before starting a DCC.

```sh
dccmcp lint ./skills/blender-asset-handoff
```

To make the Skill discoverable through your Blender adapter, add the
parent `skills/` directory to its skill search paths. Set
`DCC_MCP_BLENDER_SKILL_PATHS` in the environment that starts the adapter.
For example, in a fresh development shell at the project root, use the
command for your shell.

```sh
export DCC_MCP_BLENDER_SKILL_PATHS="$PWD/skills"
```

```powershell
$env:DCC_MCP_BLENDER_SKILL_PATHS = (Join-Path $PWD 'skills')
```

If the variable already contains directories, append the new path using
`;` on Windows or `:` on Unix. Start or restart the adapter with this
environment. [Skill search paths](skills.md#environment-variables)

In a client that supports Skills over MCP, confirm that
`blender-asset-handoff` appears in `skills/list` and read the `SKILL.md` URI
from its file manifest. Ask the agent to prepare a handoff for
`oak_tree_01` as a GLB and omit the destination. It should ask where the
file goes. [Discover and read a Skill](mcp-skills-integration.md#discover-and-read-a-skill)

For a Skill with a callable tool, use `dccmcp search` with the tool's
purpose and target DCC. Follow the matching result's `next_step` and test
the call in a development session. [CLI tool discovery](mcp-skills-integration.md#use-the-cli-with-existing-integrations)
