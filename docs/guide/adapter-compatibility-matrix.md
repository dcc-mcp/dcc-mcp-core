# Adapter Compatibility Matrix

This matrix tracks every known DCC-MCP adapter, its core version pin, adapter
version, and supported DCC version range. It should match the adapter entries
in `dcc-mcp-catalog.yml`, because `dccmcp install --dcc-type <dcc>` uses
that catalog as its first-party install source. Every adapter release **must**
submit a PR updating this matrix before the release PR merges.

## How to Add a New Adapter

1. Find the next empty row in the table below.
2. Fill in every column with the adapter's latest released values at the time
   of the PR.
3. Submit the PR against `docs/guide/adapter-compatibility-matrix.md`.

## Core Pin column

Rows record what each released adapter actually declares. Existing rows use the
wide form `>=0.<minor>.0,<1.0.0`, which admits every breaking core minor line:
the [Adapter Core Version Contract](adapter-core-version-contract.md) reports
that shape as `upper_bound_too_wide`. New rows must declare one core minor line
(`>=0.<minor>.<patch>,<0.<minor+1>.0`), and the same range has to appear in the
adapter's package-environment request — a request such as `dcc_mcp_core-0`
drops both bounds.

## How to Update an Existing Adapter

1. Change the `Adapter Version` and/or `Core Pin` columns to match the new
   release.
2. Update `Last Verified` to the date the release smoke was run.
3. If the DCC minimum version changed, update `DCC Min Version`.

## Matrix

| DCC | Repository | Adapter Version | Core Pin | DCC Min Version | Dispatcher Pattern | Last Verified |
|-----|-----------|----------------|----------|-----------------|-------------------|---------------|
| Kdenlive | [dcc-mcp-kdenlive](https://github.com/dcc-mcp/dcc-mcp-kdenlive) | 0.1.2 | >=0.20.28,<1.0.0 | 26.08.1 verified | Copy-on-write MLT project tools, core async render jobs, shared DCC-CUA UI Control | 2026-09 |
| Maya | [dcc-mcp-maya](https://github.com/dcc-mcp/dcc-mcp-maya) | 0.9.53 | >=0.22.2,<0.23.0 | 2020-2027 with Python 3.7+ (declared) | Qt sidecar + HostUiDispatcherBase | — |
| Marmoset Toolbag | [dcc-mcp-marmoset](https://github.com/dcc-mcp/dcc-mcp-marmoset) | 0.1.1 | >=0.19.86,<1.0.0 | 4.03+ | External sidecar + Toolbag periodic callback | 2026-07 |
| OpenSCAD | [dcc-mcp-openscad](https://github.com/dcc-mcp/dcc-mcp-openscad) | 0.2.1 | >=0.20.36,<1.0.0 | 2021.01+ | External OpenSCAD CLI subprocess | 2026-08 |
| FreeCAD | [dcc-mcp-freecad](https://github.com/dcc-mcp/dcc-mcp-freecad) | 0.3.0 | >=0.20.36,<1.0.0 | 1.0+ | External FreeCADCmd subprocess | 2026-08 |
| Cinema 4D | [dcc-mcp-cinema4d](https://github.com/dcc-mcp/dcc-mcp-cinema4d) | 0.2.0 | >=0.20.36,<1.0.0 | R21+ | External headless c4dpy subprocess | 2026-08 |
| ComfyUI | [dcc-mcp-comfyui](https://github.com/dcc-mcp/dcc-mcp-comfyui) | 0.1.4 | >=0.20.8,<1.0.0 | 0.32.0+ | 17 typed workflow, catalog, queue, and artifact tools over the local REST bridge | 2026-08 |
| Shogun | [dcc-mcp-shogun](https://github.com/dcc-mcp/dcc-mcp-shogun) | 0.10.0 | >=0.19.86,<1.0.0 | Vicon Shogun Post 1.19+ | 67 typed Scene, channel, camera, file, Timeline, editing, production-context, pipeline-context, and Offline tools; SDK-dependent surfaces remain capability-gated | 2026-08 |
| Mari | [dcc-mcp-mari](https://github.com/dcc-mcp/dcc-mcp-mari) | 0.2.1 | >=0.19.91,<1.0.0 | 5.0+ | Authenticated loopback sidecar + Qt UI timer | 2026-08 |
| 3ds Max | [dcc-mcp-3dsmax](https://github.com/dcc-mcp/dcc-mcp-3dsmax) | 0.2.22 | >=0.22.2,<0.23.0 | 2025+ | Sidecar + HostPumpController | — |
| Blender | [dcc-mcp-blender](https://github.com/dcc-mcp/dcc-mcp-blender) | 0.2.34 | >=0.22.6,<0.23.0 | 3.6+ | In-process MCP + optional diagnostics sidecar | — |
| Houdini | [dcc-mcp-houdini](https://github.com/dcc-mcp/dcc-mcp-houdini) | 0.45.0 | >=0.20.14,<0.21.0 | 20.5+ | Event-loop callback | 2026-10 |
| FPT / ShotGrid | [dcc-mcp-fpt](https://github.com/dcc-mcp/dcc-mcp-fpt) | 0.1.9 | >=0.19.45,<1.0.0 | — | REST bridge | — |
| Nuke | [dcc-mcp-nuke](https://github.com/dcc-mcp/dcc-mcp-nuke) | 0.23.0 | >=0.22.2,<0.23.0 | — | Host main-thread dispatcher | — |
| Unreal | [dcc-mcp-unreal](https://github.com/dcc-mcp/dcc-mcp-unreal) | 0.3.19 | >=0.20.13,<0.21.0 | — | Unreal Python bridge | — |
| LiquiGen | [dcc-mcp-liquigen](https://github.com/dcc-mcp/dcc-mcp-liquigen) | 0.1.0 | >=0.20.22,<1.0.0 | 1.0.5+ | Standalone native host bridge with typed node-graph, simulation, VAT export, and Unreal handoff tools | 2026-09 |
| ZBrush | [dcc-mcp-zbrush](https://github.com/dcc-mcp/dcc-mcp-zbrush) | 0.2.38 | >=0.22.2,<0.23.0 | — | Socket bridge + sidecar | — |
| Photoshop | [dcc-mcp-photoshop](https://github.com/dcc-mcp/dcc-mcp-photoshop) | 0.1.50 | >=0.22.2,<0.23.0 | Photoshop UXP | WebSocket bridge | — |
| Premiere Pro | [dcc-mcp-premiere](https://github.com/dcc-mcp/dcc-mcp-premiere) | 0.6.3 | >=0.20.34,<1.0.0 | 25.6+ | UXP WebSocket bridge | 2026-10 (package) |
| After Effects | [dcc-mcp-aftereffects](https://github.com/dcc-mcp/dcc-mcp-aftereffects) | 0.7.3 | >=0.20.14,<1.0.0 | — | Authenticated CEP bridge + broker | 2026-10 (package) |
| Illustrator | [dcc-mcp-illustrator](https://github.com/dcc-mcp/dcc-mcp-illustrator) | 0.3.3 | >=0.20.14,<1.0.0 | — | Authenticated CEP bridge + broker | 2026-10 (package) |
| GIMP | [dcc-mcp-gimp](https://github.com/dcc-mcp/dcc-mcp-gimp) | 0.6.1 | >=0.22.2,<1.0.0 | 3.0+ | Authenticated JSON-lines bridge + GLib main-thread dispatcher | — |
| Krita | [dcc-mcp-krita](https://github.com/dcc-mcp/dcc-mcp-krita) | 0.4.0 | >=0.19.38,<1.0.0 | — | Authenticated JSON-lines bridge + UI main-thread queue | — |
| SketchUp | [dcc-mcp-sketchup](https://github.com/dcc-mcp/dcc-mcp-sketchup) | 0.2.0 | >=0.20.36,<1.0.0 | 2021+ | Authenticated Ruby main-thread bridge + sidecar | 2026-08 |
| TouchDesigner | [dcc-mcp-touchdesigner](https://github.com/dcc-mcp/dcc-mcp-touchdesigner) | 0.1.1 | >=0.19.91,<1.0.0 | 2025 official build | 19 typed operator graph, parameter, DAT, timeline, capture, and project tools through the in-process HTTP runtime + `td.run()` main-thread dispatcher | 2026-08 |
| Tiled | [dcc-mcp-tiled](https://github.com/dcc-mcp/dcc-mcp-tiled) | 0.5.1 | >=0.20.14,<1.0.0 | 1.10+ | Standalone service + fixed JavaScript driver through `tiled --evaluate` | 2026-08 |
| Material Maker | [dcc-mcp-material-maker](https://github.com/dcc-mcp/dcc-mcp-material-maker) | 0.3.1 | >=0.19.38,<1.0.0 | 1.7 | Standalone `.ptex` parser + native CLI exporter | 2026-08 |
| Wwise | [dcc-mcp-wwise](https://github.com/dcc-mcp/dcc-mcp-wwise) | 0.1.6 | >=0.20.14,<1.0.0 | 2024.1+ | External WAAPI client + host PID binding | 2026-08 |
| Katana | [dcc-mcp-katana](https://github.com/dcc-mcp/dcc-mcp-katana) | 0.6.1 | >=0.22.2,<0.23.0 | — | Host main-thread dispatcher | — |
| MotionBuilder | [dcc-mcp-mobu](https://github.com/dcc-mcp/dcc-mcp-mobu) | 0.4.0 | >=0.19.45,<1.0.0 | — | Host main-thread dispatcher | — |
| RenderDoc | [dcc-mcp-renderdoc](https://github.com/dcc-mcp/dcc-mcp-renderdoc) | 0.3.0 | >=0.19.45,<1.0.0 | — | Headless CLI adapter | 2026-07 |
| OBS Studio | [dcc-mcp-obs](https://github.com/dcc-mcp/dcc-mcp-obs) | 1.5.1 | >=0.20.14,<1.0.0 | 28+ | In-process native plugin + authenticated loopback WebSocket sidecar | 2026-10 |
| Substance 3D Designer | [dcc-mcp-substance3d-designer](https://github.com/dcc-mcp/dcc-mcp-substance3d-designer) | 0.3.0 | >=0.19.45,<1.0.0 | — | Host bridge | — |
| Substance 3D Painter | [dcc-mcp-substance3d-painter](https://github.com/dcc-mcp/dcc-mcp-substance3d-painter) | 0.4.1 | >=0.20.15,<1.0.0 | — | Host bridge | — |
| Godot | [dcc-mcp-godot](https://github.com/dcc-mcp/dcc-mcp-godot) | 0.9.6 | >=0.20.41,<1.0.0 | 4.x | EditorPlugin + runtime bridge | 2026-10 |
| Unity | [dcc-mcp-unity](https://github.com/dcc-mcp/dcc-mcp-unity) | 0.11.2 | >=0.19.45,<1.0.0 | 2018.4.36f1+ | EditorApplication.update + WebSocket bridge | — |
| OpenUSD | [dcc-mcp-openusd](https://github.com/dcc-mcp/dcc-mcp-openusd) | 0.8.2 | >=0.19.45,<1.0.0 | — | Headless USD stage adapter | — |
| Roblox Studio | [dcc-mcp-roblox-studio](https://github.com/dcc-mcp/dcc-mcp-roblox-studio) | 0.1.4 | >=0.22.2,<0.23.0 | current Studio | Luau Studio plugin + local stdio sidecar + instance-routed WebSocket bridge | — |
| PowerPoint | [dcc-mcp-PowerPoint](https://github.com/dcc-mcp/dcc-mcp-PowerPoint) | 0.2.3 | >=0.18.2,<1.0.0 | — | Deck IR → Open XML compile → COM render | — |
| Excel | [dcc-mcp-excel](https://github.com/dcc-mcp/dcc-mcp-excel) | 0.1.3 | >=0.18.2,<1.0.0 | — | Headless Workbook IR → XLSX compile (Open XML) with read-back verification | 2026-10 |
| Word | [dcc-mcp-word](https://github.com/dcc-mcp/dcc-mcp-word) | 0.1.2 | >=0.18.2,<1.0.0 | — | Headless Word IR → DOCX compile (Open XML) with read-back verification | 2026-10 |
| AutoCAD | [dcc-mcp-autocad](https://github.com/dcc-mcp/dcc-mcp-autocad) | 0.1.2 | >=0.20.36,<1.0.0 | — | Interactive COM or headless `accoreconsole` | — |
| CapCut | [dcc-mcp-capcut](https://github.com/dcc-mcp/dcc-mcp-capcut) | 0.5.0 | >=0.19.90,<1.0.0 | — | Typed local bridge for edit plans, timelines and exports | — |
| Epic Games Launcher | [dcc-mcp-epic](https://github.com/dcc-mcp/dcc-mcp-epic) | 0.2.1 | >=0.20.14,<1.0.0 | — | Engine, project and local asset library inspection; engine install is plan-only | — |
| Gaea | [dcc-mcp-gaea](https://github.com/dcc-mcp/dcc-mcp-gaea) | 0.1.1 | >=0.20.23,<1.0.0 | — | Terrain build planning and height/weight-map output verification | — |
| OpenScreen | [dcc-mcp-openscreen](https://github.com/dcc-mcp/dcc-mcp-openscreen) | 0.1.1 | >=0.20.14,<1.0.0 | — | Typed CLI capture, recording and video export operations | — |
| SpeedTree | [dcc-mcp-speedtree](https://github.com/dcc-mcp/dcc-mcp-speedtree) | 0.1.1 | >=0.20.22,<1.0.0 | — | Experimental native generator graph editing + licensed Modeler CLI | — |
| Tracy | [dcc-mcp-tracy](https://github.com/dcc-mcp/dcc-mcp-tracy) | 0.2.5 | >=0.19.38,<1.0.0 | — | Instrumented capture, trace CSV export and zone timing analysis | — |
| Custom Studio Tool | _(your repo here)_ | _your version_ | _your pin_ | _your min_ | _your pattern_ | _date_ |

Maya 0.9.47's declared Core range and Python-constrained host support come from its
[release-pinned requirements](https://github.com/dcc-mcp/dcc-mcp-maya/blob/618aa088592fbbf77423eeeea34fc6b70a174f4a/pyproject.toml)
and [install runbook](https://github.com/dcc-mcp/dcc-mcp-maya/blob/618aa088592fbbf77423eeeea34fc6b70a174f4a/install.md#supported-versions).
The [released-runtime GUI acceptance](https://github.com/dcc-mcp/dcc-mcp-maya/pull/590#issuecomment-6346643693)
covers Maya 2023.3.4 and 2027.2 on an earlier adapter release. This does not constitute a runtime test of the
declared Core 0.22.2 lower bound or every Maya release.

Material Maker remains a discoverable source project, but the bundled catalog
omits automatic install metadata until it publishes a wheel that can be pinned
by URL and SHA-256. Excel, Word, and LiquiGen are pinned to immutable PyPI
wheels published through each repository's GitHub Actions trusted publisher, so
the adapter identity stays stable across future wheel updates.

The Adobe rows marked `2026-10 (package)` were verified against the published
wheel metadata, CLI entry points, and release-pinned installation guides. These
checks do not establish native Adobe GUI readiness or identity-bootstrap acceptance.

## Experimental Discovery-Only Adapters

These existing adapter projects are discoverable but have no automatic install
metadata in the catalog. They are outside the release-qualified matrix above;
catalog presence does not establish a usable host, desktop acceptance, or a
completed Install SOP lifecycle.

| DCC | Repository | Adapter Version | Declared Core Requirement | Qualified Host Scope | Automatic Installation |
|-----|------------|-----------------|---------------------------|----------------------|------------------------|
| PhotoCraft | [dcc-mcp-photocraft](https://github.com/dcc-mcp/dcc-mcp-photocraft) | 0.2.0 | >=0.20.44,<1.0.0 (declared) | Adapter-recorded Linux x86_64 PhotoCraft v0.8.2 headless image workflow; desktop and Web unqualified | Unavailable |
| LightCraft | [dcc-mcp-lightcraft](https://github.com/dcc-mcp/dcc-mcp-lightcraft) | 0.3.0 | >=0.22.2,<1.0.0 (declared) | Bounded headless `lightcraft-cli` discovery and one-shot run workflows; desktop and Web unqualified | Unavailable |
| PdfCraft | [dcc-mcp-pdfcraft](https://github.com/dcc-mcp/dcc-mcp-pdfcraft) | 0.3.2 | >=0.22.2,<0.23.0 (declared) | Adapter-recorded Linux native CLI/Core MCP batch workflow (PdfCraft 0.13.0 fixture); Windows output publication, desktop control, and browser UI unqualified | Unavailable |

PhotoCraft's [release-pinned package metadata](https://github.com/dcc-mcp/dcc-mcp-photocraft/blob/e39955dabf025ac7a290cd1da0f3ef4c2481097e/pyproject.toml)
declares Python 3.9+ and the legacy broad Core upper bound recorded here. The
catalog records only its `0.20.44` Core floor rather than inventing a bounded
requirement. Promotion requires a bounded adapter dependency, exact artifact
validation, and the installation lifecycle gates. The adapter's
[native qualification record](https://github.com/dcc-mcp/dcc-mcp-photocraft/blob/e39955dabf025ac7a290cd1da0f3ef4c2481097e/docs/native-image-workflow.md)
is evidence for that specific Linux headless workflow, not every upstream
version or platform. Its secure image batch publication is unavailable on
Windows. PhotoCraft's official desktop/CLI capabilities remain upstream-owned.

LightCraft's [release-pinned package metadata](https://github.com/dcc-mcp/dcc-mcp-lightcraft/blob/c64ff569743b97ef7cf1035ed0f91a9b52030a63/pyproject.toml)
declares Python 3.9+ and a broad Core upper bound (`>=0.22.2,<1.0.0`). The
catalog records only its `0.22.2` Core floor rather than inventing a bounded
requirement. `v0.3.0` is published as a GitHub release without a PyPI package;
its optional desktop control port is loopback-only and unauthenticated upstream.

PdfCraft's [release-pinned package metadata](https://github.com/dcc-mcp/dcc-mcp-pdfcraft/blob/63e2cbd35c5b25a3b79b3fdedfcbd84c0c64fe5d/pyproject.toml)
declares Python 3.9+ and a bounded Core range (`>=0.22.2,<0.23.0`). Its
[native storyboard qualification record](https://github.com/dcc-mcp/dcc-mcp-pdfcraft/blob/63e2cbd35c5b25a3b79b3fdedfcbd84c0c64fe5d/docs/native-storyboard.md)
covers a specific Linux native CLI/Core MCP batch workflow; native batch output
publication requires POSIX descriptor-relative no-follow support and remains
unavailable on Windows. Desktop control and browser UI acceptance remain
unqualified. Promotion to automatic installation awaits Install SOP
qualification and cross-platform acceptance.

## Column Reference

| Column | Description |
|--------|------------|
| **DCC** | Canonical DCC name (lowercase, kebab-case). |
| **Repository** | GitHub URL for the adapter source code. |
| **Adapter Version** | Latest released semver of the adapter. |
| **Core Pin** | Dependency range for `dcc-mcp-core`. Must exclude `<1.0.0` until core reaches 1.0. |
| **DCC Min Version** | Minimum host version (e.g. `2024+`, `3.6+`, `20.5+`). |
| **Dispatcher Pattern** | A short summary of the adapter's runtime routing model, such as `Qt sidecar`, `Event-loop callback`, `InProcessCallableDispatcher`, diagnostics-only sidecar, or an external bridge. See the public [`HOST_PATTERN_MATRIX.md`](https://github.com/dcc-mcp/dcc-mcp-agent-plugins/blob/main/plugins/dcc-mcp/skills/dcc-mcp-creator/references/HOST_PATTERN_MATRIX.md) for details. |
| **Last Verified** | Month the last gateway smoke was run (format: `YYYY-MM`). |

## Core Version Policy

- Adapters **must** pin `dcc-mcp-core` with an open upper bound: `>=X.Y.0,<1.0.0`.
- The lower bound (`X.Y.0`) must be a **released** minor version of core.
  Never pin to `main` or a pre-release.
- When core bumps its minor version, adapter pins should be updated within one
  adapter release cycle.
- Major version zero (`0.x.y`) means breaking changes can happen at any minor
  bump; the `<1.0.0` guard ensures adapters don't silently consume a breaking
  core change.

## Legend

| Marker | Meaning |
|--------|---------|
| ⏳ | Release tag pending — adapter PR in review, version subject to change. Remove marker after tag. |

## CLI Catalog Contract

`dcc-mcp-catalog.yml` is the install source for first-party adapters. When an
adapter row above changes, update the matching catalog entry in the same PR:

- `name`, `url`, `version`, and `min_core_version` must match this matrix.
- Adapter rows must have the `adapter` tag and install metadata.
- Adapter install metadata should include `instructions_url` pointing at the
  adapter-maintained raw `install.md` so `dccmcp install` can hand agents
  the current host-specific setup runbook.
- Skill pack rows may share the same `dcc`, but must not be selected by
  `dccmcp install --dcc-type <dcc>` when an adapter row exists.

## Outdated Policy

An adapter row is considered **stale** when:

- `Last Verified` is more than 6 months old, **or**
- `Core Pin` lower bound is more than 2 minor versions behind the latest core
  release.

Stale rows are flagged in the core release PR notes. Adapter maintainers should
prioritise a compatibility update before the next core release.
