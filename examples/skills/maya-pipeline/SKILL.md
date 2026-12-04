---
name: maya-pipeline
description: >-
  Example skill — demonstrates Maya pipeline skill layout with project
  directory setup and a simulated USD export. Use as an authoring reference;
  the example does not export a Maya scene or validate USD output.
license: MIT
compatibility: Maya 2022+, Python 3.7+, requires usd-tools and maya-geometry skills
allowed-tools: Bash Read Write
metadata:
  dcc-mcp:
    dcc: maya
    recall-context:
      app_type: maya
      domain: pipeline
      workflow_stage: pipeline
      task_category: export
    version: "2.0.0"
    layer: domain
    search-hint: "Maya project setup, export scene USD, asset pipeline, Maya export workflow, DCC pipeline orchestration"
    tags: "maya, pipeline, export, project setup, domain"
    tools: tools.yaml
    depends: "maya-geometry, usd-tools"
---

# Maya Pipeline Skill (Advanced)

Demonstrates the **full advanced skill layout** for `dcc-mcp-core`:

```
maya-pipeline/
├── SKILL.md                  # Frontmatter + instructions
├── scripts/
│   ├── setup_project.py      # Create Maya project structure
│   └── export_usd.py         # Write a simulated USD example
└── metadata/
    ├── help.md               # Detailed usage docs
    ├── install.md            # Installation / environment setup
    └── uninstall.md          # Cleanup instructions
```

## Tools

### `maya_pipeline__setup_project`
Create a Maya project directory with the standard folder hierarchy:
`scenes/`, `textures/`, `cache/`, `renders/`, `exports/`.

### `maya_pipeline__export_usd`
This example writes a fixed USDA sample; it does not export the current Maya
scene or selection. Its `--validate` option adds a note but does not invoke
`usd-tools` or `usdchecker`. The tool declaration describes the intended
pipeline, not a production-ready implementation.

## Composability

This skill **depends on** two other skills:

| Dependency | Purpose |
|-----------|---------|
| `maya-geometry` | Reuses geometry creation tools |
| `usd-tools` | Example dependency for a future validation integration |

When loading via `load_skill("maya-pipeline")`, ensure the dependency skills
are loaded first:

```python
catalog.load_skill("maya-geometry")
catalog.load_skill("usd-tools")
catalog.load_skill("maya-pipeline")
```

## Metadata directory

The `metadata/` directory provides structured side-car documentation:

- **help.md** — User-facing reference
- **install.md** — Pre-install steps, environment variables, dependency checks
- **uninstall.md** — Cleanup steps when removing the skill
