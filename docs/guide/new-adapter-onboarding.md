# New Adapter Onboarding Template

Use this template when creating a new DCC-MCP adapter repository. It covers
the minimal wiring required to produce a release-train-compatible adapter.

## 1. Repository Structure

```
dcc-mcp-<dcc>/
├── src/
│   ├── __init__.py          # Public re-exports
│   └── server.py            # Composition root
├── skills/
│   └── <dcc>-scripting/
│       ├── SKILL.md
│       ├── tools.yaml
│       └── scripts/
├── tests/
│   ├── test_server.py
│   └── test_skills.py
├── pyproject.toml
├── README.md
├── install.md                # Agent-first lifecycle runbook
├── release-please-config.json
└── .github/
    └── workflows/
        └── ci.yml
```

## 2. pyproject.toml Dependency Snippet

```toml
[build-system]
requires = ["setuptools>=64", "wheel"]
build-backend = "setuptools.build_meta"

[project]
name = "dcc-mcp-<dcc>"
version = "0.1.0"
description = "DCC-MCP adapter for <DCC>"
authors = [{name = "Your Name", email = "you@studio.com"}]
license = {text = "MIT"}
requires-python = ">=3.9"
dependencies = [
    # Pin to one released Core minor line, using a tested patch floor and an
    # exclusive next-minor ceiling. Verify that each selected distribution
    # contains adapter-install-sop-v2.schema.json before setting the floor.
    "dcc-mcp-core>=0.<latest_minor>.<tested_patch>,<0.<next_minor>.0",
]

[project.optional-dependencies]
test = [
    "dcc-mcp-core[test]",
    "pytest>=8.3.0",
    "ruff>=0.8.0",
]

[tool.ruff]
target-version = "py39"
line-length = 100
```

## 3. Install SOP v1

Copy [templates/adapter-install.md](templates/adapter-install.md) to the
repository root as `install.md` and follow the complete
[Adapter Install SOP v1](adapter-install-sop.md). Replace every placeholder
with tested host facts.

The adapter-owned executable surface is:

```text
dcc-mcp-<dcc> install|status|verify|uninstall|upgrade
```

All applicable verbs use `--json --yes --dry-run --dcc-path --python`, emit
the packaged `dcc_mcp_core/schemas/adapter-install-sop-v2.schema.json`
contract, and preserve the stable exit mapping `0/10/20/30/40/50`. Import the
shared constants and schema from the ownership namespace:

```python
from dcc_mcp_core.deployment import INSTALL_EXIT_CODES
from dcc_mcp_core.deployment import validate_install_sop_report
```

Before the first release, prove these behaviors:

- default and `--dry-run` produce a complete non-mutating plan;
- `--dcc-path` selects the matching host version/profile and `--python`
  selects the exact target interpreter;
- install performs host enablement, writes a versioned receipt, and chains the
  public `verify` path;
- upgrade stages before replacement and restores the prior receipt/state on
  failure;
- uninstall consumes the receipt, removes only adapter-owned files, and is
  idempotent;
- verify checks digest, package/version, target-interpreter import, bootstrap
  diagnostics, and a typed readiness probe where the host can run; and
- plan/install/status/verify/uninstall/upgrade JSON passes
  `validate_install_sop_report()` with machine-executable `next_steps` and no
  adapter-owned Python JSON Schema runtime.

The publisher pins the canonical `instructions_url` to the release commit:

```text
https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-<dcc>/<release-commit>/install.md
```

The runbook header should declare the Install SOP version it follows:

```html
<!-- install-sop-version: 1 -->
```

The value is an integer between `1` and `999999`; `1` is the current version.
The catalog publisher parses that marker at the release commit and records
`install.sop_version` for the adapter. A malformed or out-of-range declaration
fails the refresh; an omitted marker leaves the field unset unless the catalog
already supplies it.

The README links to `install.md`; it does not duplicate or weaken the runbook.

## 4. adapter_version & Readiness Boilerplate

Reference implementation (based on the Maya / 3ds Max adapter pattern):

```python
# src/<dcc>/server.py
from pathlib import Path

from dcc_mcp_core import (
    DccServerBase,
    DccServerOptions,
    HostExecutionBridge,
    AdapterReadinessBinder,
    register_all_builtin_skills,
)
from dcc_mcp_core.deployment import build_sidecar_command

ADAPTER_VERSION = "0.1.0"


class MyDccServer(DccServerBase):
    def __init__(self, port: int | None = None, dispatcher=None, **kwargs):
        bridge = HostExecutionBridge(dispatcher=dispatcher) if dispatcher else None
        options = DccServerOptions.from_env(
            "<dcc>",
            skills_dir=Path(__file__).parent.parent.parent / "skills",
            port=port,
            execution_bridge=bridge,
            adapter_version=ADAPTER_VERSION,
            **kwargs,
        )
        super().__init__(options=options)

    def _version_string(self) -> str:
        return ADAPTER_VERSION


def start_server(port: int | None = None):
    """Adapter entry point — call from the DCC startup script."""
    server = MyDccServer(port=port)
    AdapterReadinessBinder.bind_inline(server)
    register_all_builtin_skills(server, dcc_name="<dcc>", skills=server.skills)
    server.start()
    return server


def stop_server(server):
    """Adapter shutdown."""
    server.stop()
```

### Readiness Binding

| Adapter shape | Use |
|---|---|
| Interactive GUI (Maya, Houdini, 3ds Max, Nuke) | `AdapterReadinessBinder.bind_inline(server)` |
| Headless / batch (mayapy, hython, blender -b) | `AdapterReadinessBinder.bind_headless(server)` |
| Queue dispatcher with pump | `AdapterReadinessBinder.bind_queue_dispatcher(server, dispatcher, require_first_pump=True)` |

See [adapter-runtime-contracts.md](adapter-runtime-contracts.md) for the full
contract.

## 5. Multica Project Binding

When the adapter repository is managed through Multica, bind these resources:

```json
{
  "resources": [
    {
      "type": "github_repo",
      "uri": "https://github.com/<org>/dcc-mcp-<dcc>.git",
      "label": "dcc-mcp-<dcc>"
    },
    {
      "type": "local_directory",
      "label": "dcc-mcp-<dcc>",
      "path": "/home/user/projects/dcc-mcp-<dcc>"
    }
  ]
}
```

## 6. CI/CD Snippet

New adapter projects use the **VX + just** toolchain by default: fixed tool
versions in a committed `vx.toml`/`vx.lock`, every task in a `justfile`, and a
single `vx just ci` entry point that local developers and CI share. Pin the
reviewed `loonghao/vx` action commit and set its `version` input explicitly
(it defaults to `latest` and ignores the ref); use `cache: false` so a stale
cached binary cannot skip install. The copy-ready files — `vx.toml`, `vx.lock`,
`justfile`, a stdlib-only `verify.py`, and CI examples — live in
[`templates/vx-just-project/`](https://github.com/dcc-mcp/dcc-mcp-core/tree/main/templates/vx-just-project).

Minimum CI workflow (`.github/workflows/ci.yml`):

```yaml
name: CI
on:
  pull_request:
  push:
    branches: [main]

# Least-privilege token: `vx just ci` may run dependency installs, so the
# checkout token must be read-only and never persisted into .git/config.
permissions:
  contents: read

jobs:
  lock-guard:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
        with:
          persist-credentials: false
      - uses: loonghao/vx@debe4f035713d28366ec0c322e0b87de2a25d2f2 # v0.9.34
        with:
          version: "0.9.34"
          cache: false
      - name: vx.lock present + current ('vx lock --check' exits 0 when missing)
        run: |
          set -euo pipefail
          test -f vx.lock || { echo "::error::vx.lock missing"; exit 1; }
          vx lock --check

  test:
    needs: lock-guard
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    runs-on: ${{ matrix.os }}
    env:
      VX_EXPECT_VERSION: "0.9.34" # verify.py asserts the pinned vx binary
    steps:
      - uses: actions/checkout@v6
        with:
          persist-credentials: false
      - uses: loonghao/vx@debe4f035713d28366ec0c322e0b87de2a25d2f2 # v0.9.34
        with:
          version: "0.9.34"
          cache: false
      - run: vx just ci
```

Keep the full CI recipe set in the `justfile` (`install`, `ruff check`,
`ruff format --check`, `pytest`, `python -m build`, `twine check dist/*`) so
`vx just ci` is the one command everywhere. A project that must support a
floor/latest Python matrix expresses it with `vx python@3.9` / `vx python@3.12`
command-line overrides rather than a second drifting tool list. Native DCC
GUI/license jobs stay `NOT_RUN` in ordinary CI. See the template
[`README.md`](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/templates/vx-just-project/README.md)
and `verify.py` for the isolation/fail-closed verification harness.

Add an executable Install SOP round trip to the adapter tests: plan -> dry-run
no mutation -> install/receipt -> verify/status -> uninstall -> idempotent
uninstall. Inject a commit/receipt failure and prove the previous installation
is restored. Do not fake readiness or a restart-required result when the real
host is unavailable.

## 7. First Skill Package

Create a minimal `skills/<dcc>-scripting/SKILL.md` ping tool to prove the
skill pipeline works end-to-end:

```yaml
---
name: <dcc>-scripting
description: Core scripting and query tools for <DCC>
metadata:
  dcc-mcp:
    dcc: <dcc>
    layer: infrastructure
    version: "0.1.0"
    tools: tools.yaml
---
```

Plus a sibling `tools.yaml` with one tool definition and a `scripts/` directory
with the implementation. Refer to the published
[`dcc-mcp-skills-creator`](https://clawhub.ai/loonghao/skills/dcc-mcp-skills-creator)
Skill for detailed authoring guidance.

## 8. VRS Smoke Trace

Add one VRS trace under `tests/vrs/traces/<dcc>-smoke.jsonl` to verify the
gateway can discover the new adapter. Copy the pattern from
`tests/vrs/traces/` and adjust `dcc_type` / expected tool slugs.

## 9. Post-Onboarding

- [ ] Submit a PR to core adding the adapter row to the
      [Adapter Compatibility Matrix](adapter-compatibility-matrix.md).
- [ ] Verify the gateway smoke runs (see [adapter-release-checklist.md](adapter-release-checklist.md#_3-gateway-smoke-steps)).
- [ ] Verify the Install SOP release gates pass (see
      [adapter-release-checklist.md](adapter-release-checklist.md#_1-install-sop-v1)).
- [ ] File a core issue if any adapter-local code should be escalated
      (see the public
      [`CORE_ESCALATION_CHECKLIST.md`](https://github.com/dcc-mcp/dcc-mcp-agent-plugins/blob/main/plugins/dcc-mcp/skills/dcc-mcp-creator/references/CORE_ESCALATION_CHECKLIST.md)).
