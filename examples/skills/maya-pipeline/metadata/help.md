# Maya Pipeline — Help

## Overview

The `maya-pipeline` skill demonstrates project setup and a simulated USD
export for an Autodesk Maya pipeline. It is an authoring example, not an
end-to-end Maya export workflow.

## Available Scripts

### `setup_project.py`

Create a standardized Maya project directory:

```bash
python scripts/setup_project.py --name MyProject --root /projects
```

Creates:
```
/projects/MyProject/
├── scenes/
├── textures/
├── cache/
├── renders/
└── exports/
```

### `export_usd.py`

Write a fixed USDA sample using the supplied input filename in its metadata:

```bash
python scripts/export_usd.py --input scene.ma --output scene.usda --validate
```

The script does not read or export the input scene. When `--validate` is passed,
it sets `validated` to true and adds a validation note; it does not call
`usd-tools` or run `usdchecker`.

## Dependencies

This skill depends on:
- **maya-geometry** — for geometry operations
- **usd-tools** — example dependency for a future validation integration

These dependencies are declared in `SKILL.md` frontmatter and resolved
automatically by the skill runner.
