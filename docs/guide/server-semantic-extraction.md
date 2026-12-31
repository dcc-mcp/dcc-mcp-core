# Server and Semantic Extraction Compatibility Contract

> **Status** — The independent repositories build preview distributions.
> Core retains publishing authority until each project passes the checks
> below and its PyPI Trusted Publisher is transferred. Keep the legacy
> crates, package directories and release jobs available for rollback.

## PyPI handoff

The release decision reads [the publisher map](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/config/pypi-publishers.json)
from the workflow commit, including for backfills. Each project accepts only
its own standalone repository or `dcc-mcp/dcc-mcp-core`. An unknown owner
stops the release. The summary accepts a skipped PyPI job only for a
transferred project or a Core-only backfill. Automatic MCP Registry submission
depends on the Core Server upload and stops with it. GitHub archive builds
remain in Core during the transition.

Before switching a project, verify a successful full preview on protected
`main`. Review the source, lockfile, license texts, receipts, mixed-version
tests and clean host evidence. Keep existing tags and distribution files
immutable. Reserve all versions through 0.22.8 because some artifacts were
already attached to Core releases despite incomplete PyPI uploads. Choose
a new version above subsequent releases and verify project storage headroom.

1. Freeze releases and backfills for the project. Drain in-flight runs,
   including reruns of older workflow revisions. Check both release systems.
2. Merge a reviewed change to the one publisher map entry. Verify Core
   skips that project's PyPI upload. Keep the standalone upload disabled.
3. In the project's PyPI Publishing settings, remove the Core publisher
   (`dcc-mcp/dcc-mcp-core`, `release.yml`, `pypi`) before adding the
   matching standalone repository (`publish.yml`, environment `pypi`).
   Verify that only one publisher is active.
4. Approve the protected environment and enable the standalone publication
   only after the new source and tag have passed review. The standalone
   workflow must use a pinned revision of
   [the staging checker](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/scripts/ci/stage_extracted_wheels.py)
   and the current publisher map. It stages only the three Server or five
   Semantic wheels from one successful preview. Check file digests on PyPI
   and repeat the clean installation, runtime and rollback checks.
5. Verify the separate MCP Registry submission and update pointers before
   retiring any legacy release path. For rollback, freeze both workflows,
   remove standalone access, revert the map entry, restore only the Core
   publisher and use a fresh patch version. Never overwrite a release.

## Extraction baseline

This document maps the verified Cargo and Python dependency graph at Core
baseline `a84ea09a6ed7f01ba38499345ad9a7cf1ba829f0` (`0.22.7`, 53 workspace
packages) and defines the compatibility contract for extracting:

- **`dcc-mcp-server`** — standalone Rust binary, bridge, sidecar, gateway
  daemon, and admin UI packaging (`https://github.com/dcc-mcp/dcc-mcp-server`).
- **`dcc-mcp-core-semantic`** — optional native embedding extension
  (`https://github.com/dcc-mcp/dcc-mcp-core-semantic`).

## 1. Transitive Cargo Dependency and Feature Graph

Counts below were measured directly from `cargo metadata` (normal edges,
default features) and `Cargo.lock` (all edges including optional/dev) at
baseline `a84ea09a6ed7f01ba38499345ad9a7cf1ba829f0`.

| Crate | `cargo metadata` total (default) | `dcc-mcp-*` normal (default) | `Cargo.lock` total (incl. opt/dev) | `Cargo.lock` `dcc-mcp-*` | Reverse normal deps in workspace |
| --- | ---: | ---: | ---: | ---: | --- |
| `dcc-mcp-core` | 578 | 39 | 613 | 41 | *(root)* |
| `dcc-mcp-sdk` | 572 | 35 | 600 | 38 | *(pure-Rust SDK entry)* |
| `dcc-mcp-http` | 561 | 30 | 594 | 34 | `dcc-mcp-core`, `dcc-mcp-http-py`, `dcc-mcp-sdk` (opt), `dcc-mcp-server` |
| `dcc-mcp-server` | 596 | 34 | 634 | 38 | *(none)* |
| `dcc-mcp-sidecar` | 556 | 25 | 589 | 29 | `dcc-mcp-server` (opt) |
| `dcc-mcp-gateway` | 554 | 23 | 587 | 27 | `dcc-mcp-core` (opt), `dcc-mcp-http` (opt), `dcc-mcp-sdk` (opt), `dcc-mcp-server` (opt), `dcc-mcp-sidecar` (opt) |
| `dcc-mcp-semantic` | 400 | 1 | 390 | 1 | *(none)* |
| `workspace-hack` | 399 | 0 | — | 0 | *(hakari unifier across workspace)* |

With `--no-default-features`, `dcc-mcp-server` drops from 34 to **25**
`dcc-mcp-*` crates (plus `sidecarkit`), omitting `dcc-mcp-gateway`,
`dcc-mcp-gateway-admin`, `dcc-mcp-gateway-ensure`, `dcc-mcp-sidecar`,
`dcc-mcp-db`, `dcc-mcp-client`, `dcc-mcp-marketplace`, `dcc-mcp-attestation`,
and `dcc-mcp-host-rpc`.

```mermaid
flowchart TD
    Core["dcc-mcp-core (root PyO3 wheel)"]
    SDK["dcc-mcp-sdk (pure-Rust, pyo3/clap-free)"]
    Http["dcc-mcp-http"]
    HttpTypes["dcc-mcp-http-types / dcc-mcp-http-server"]
    Gw["dcc-mcp-gateway"]
    GwCore["dcc-mcp-gateway-core / dcc-mcp-gateway-search"]
    GwAdmin["dcc-mcp-gateway-admin (Vite bundle behind embed)"]
    GwEnsure["dcc-mcp-gateway-ensure"]
    Sidecar["dcc-mcp-sidecar"]
    Server["dcc-mcp-server (standalone binary)"]
    Semantic["dcc-mcp-semantic (zero Core crate deps)"]
    Hack["workspace-hack (399 crates)"]

    Core -->|"default features: auto-gateway, mcp-2026-07-28"| Http
    Core -.->|"optional admin / admin-persist-sqlite"| Gw
    SDK -.->|"optional runtime (default-features=false)"| Http
    SDK -.->|"optional gateway-inproc / gateway-admin"| Gw
    SDK --> GwEnsure
    Http --> HttpTypes
    Http -->|"default auto-gateway"| Gw
    HttpTypes --> GwCore
    Gw --> GwCore
    Gw --> GwAdmin
    Gw --> GwEnsure
    Server -->|"default-features=false"| Http
    Server -.->|"optional gateway-auto / gateway-daemon"| Sidecar
    Server -.->|"optional gateway-auto / gateway-daemon"| Gw
    Sidecar --> GwEnsure
    Sidecar -.->|"optional gateway-auto / gateway-daemon"| Gw
    Semantic -.->|"remove on extraction"| Hack
```

### Key Coupling Findings

1. **Root `dcc-mcp-core` unconditionally pulls in `dcc-mcp-gateway` via `dcc-mcp-http` defaults.**
   In root `Cargo.toml`, `dcc-mcp-http.workspace = true` inherits
   `dcc-mcp-http`'s default features `["auto-gateway", "mcp-2026-07-28"]`, so
   `dcc-mcp-gateway` is compiled into every root Core build even when the
   top-level `admin` feature is disabled. The top-level `admin` feature forwards
   both `dcc-mcp-gateway/admin` and `dcc-mcp-http/admin`;
   `admin-persist-sqlite` forwards both `dcc-mcp-http/admin-persist-sqlite` and
   `dcc-mcp-gateway/admin-persist-sqlite`.
2. **Bundled `rusqlite` remains unconditional in gateway and server.**
   Normal `rusqlite` dependencies across the workspace are:
   `dcc-mcp-gateway` (unconditional, traffic-capture sink),
   `dcc-mcp-server` (unconditional), `dcc-mcp-db` (optional),
   `dcc-mcp-job` (optional), and `dcc-mcp-workflow` (optional).
3. **Gateway sub-crate ownership boundary.**
   - `dcc-mcp-gateway-core` is depended on by `dcc-mcp-http-types` and
     `dcc-mcp-http-server` — it stays in **Core**.
   - `dcc-mcp-gateway-search` is depended on by `dcc-mcp-gateway-core`,
     `dcc-mcp-skills`, `dcc-mcp-catalog`, `dcc-mcp-skill-rest`, and
     `dcc-mcp-skills-bench` — it stays in **Core**.
   - `dcc-mcp-gateway-ensure` is depended on by `dcc-mcp-gateway`,
     `dcc-mcp-sidecar`, and `dcc-mcp-sdk` — it stays in **Core**.
   - `dcc-mcp-gateway-admin` is depended on only by `dcc-mcp-gateway` (its
     embedded Vite frontend is gated by `embed` / `admin`).
4. **Embedded host SDK APIs remain stable.**
   - Root `src/lib.rs` re-exports `actions`, `artefact`, `capture`, `host`,
     `http`, `models`, `naming`, `paths`, `process`, `protocols`, `sandbox`,
     `shm`, `skills`, `telemetry`, `transport`, `usd`, `wire`, plus gated
     `workflow` and `scheduler`.
   - `crates/dcc-mcp-sdk` is the `pyo3`-free, `clap`-free pure-Rust SDK for
     desktop shells and in-process DCC hosts. It already sets
     `default-features = false` on `dcc-mcp-http` and keeps `auto-gateway`,
     `gateway-inproc`, and `gateway-admin` optional.
5. **`dcc-mcp-server` direct Core workspace dependencies (13 crates).**
   Required: `dcc-mcp-http` (`default-features = false`), `dcc-mcp-actions`,
   `dcc-mcp-skills`, `dcc-mcp-protocols`, `dcc-mcp-logging`,
   `dcc-mcp-transport`, `dcc-mcp-catalog`, `dcc-mcp-capture`,
   `dcc-mcp-jsonrpc`, `dcc-mcp-updater`.
   Optional: `dcc-mcp-telemetry`, `dcc-mcp-sidecar` (`default-features = false`),
   `dcc-mcp-gateway`.
   Non-Core dependencies to retain: `sidecarkit` (workspace), `sentry`
   (optional, `rustls`/`ureq`), `rusqlite`, `axum`, `tower-http`, `clap`,
   `reqwest`, `tokio`, `tokio-tungstenite`, `tokio-stream`, `sysinfo`,
   `winresource` (build). Remove `workspace-hack` in the standalone repo.
   Feature profiles to preserve: `server`, `gateway-auto`, `gateway-daemon`,
   `admin`, `mdns`, `prometheus`, `otlp-exporter`, `telemetry`, `tracy`,
   `sentry` (default: `["server", "gateway-auto", "gateway-daemon", "admin", "sentry"]`).
6. **`dcc-mcp-sidecar` direct Core workspace dependencies (5 crates).**
   `dcc-mcp-gateway` (optional), `dcc-mcp-gateway-ensure`, `dcc-mcp-host-rpc`,
   `dcc-mcp-jsonrpc`, `dcc-mcp-transport` (plus `workspace-hack`).
   Only reverse consumer in the workspace is `dcc-mcp-server` (optional).
7. **`dcc-mcp-semantic` has zero substantive Core crate dependencies.**
   Its manifest declares only `tracing` (required), `anyhow` (optional),
   `thiserror` (optional), `pyo3` (optional), `fastembed` v5 (optional,
   `default-features = false`, features `["hf-hub-rustls-tls",
   "ort-download-binaries-rustls-tls", "image-models"]` — pure rustls, zero
   `openssl-sys`), and `workspace-hack`.
   Removing `workspace-hack` eliminates **399 unrelated workspace crates**
   from the default resolution graph (default `dcc-mcp-semantic` drops from
   400 resolved crates down to `dcc-mcp-semantic` + `tracing` when features
   are off; `fastembed-backend` + `python-bindings` resolve 298 crates in
   `Cargo.lock` without `workspace-hack`).

## 2. Python Dependency and Packaging Graph

| Distribution | Manifest | `requires-python` | Runtime `dependencies` | Export / Module Surface |
| --- | --- | --- | --- | --- |
| `dcc-mcp-core` | `pyproject.toml` | `>=3.7` | `dcc-mcp-server>=0.18.17,<1.0.0` | `dcc_mcp_core._core` (PyO3); scripts `dcc-mcp-core`, `dcc-mcp-install-lifecycle`, `dcc-mcp-ui-control-server` |
| `dcc-mcp-core[semantic]` | `pyproject.toml` | `>=3.7` | `dcc-mcp-core-semantic>=0.17.37`, `fastembed>=0.3; python_version>='3.8'` | `dcc_mcp_core.OnnxEmbedder` (3-tier loader) |
| `dcc-mcp-server` | `pkg/dcc-mcp-server-bin/pyproject.toml` | `>=3.7` | `[]` | `py3-none-<platform>` binary wheel (`bindings = "bin"`); `dcc_mcp_server.binary_path()`, `__version__` |
| `dcc-mcp-core-semantic` | `pkg/dcc-mcp-core-semantic/pyproject.toml` | `>=3.7` | `[]` | `dcc_mcp_core_semantic._native` (`cp37` non-abi3 and `cp38-abi3` wheels); `NativeEmbedder`, `OnnxEmbedder` alias, `native`, `__version__` |

### Python 3.7 Floor

`config/vfx-platform-baseline.json` records `python37_floor.floor = ">=3.7"`
(baseline review date `2028-12-31`), and `compatibility/python.json` governs
Python 3.7 under long-term support. Neither extraction may raise
`requires-python` or alter `cp37` semantic wheels or `py3-none-manylinux2014`
server wheel tags.

## 3. Version and Pinning Contract

1. **Independent SemVer streams after cutover:**
   - Core declares `dcc-mcp-server>=0.18.17,<1.0.0` (compatible range across
     `0.x` Server releases; patch/minor updates resolve independently).
   - Core extra `[semantic]` declares `dcc-mcp-core-semantic>=0.17.37` and
     `fastembed>=0.3; python_version>='3.8'`.
   - Core, Server, and Semantic each maintain their own `release-please`
     config, tag stream, `Cargo.lock`, and release notes. No lockstep version
     numbers are required.
   - Server consumes Core crates by an **exact pinned Core Git revision or
     published crate version** — never by copying Core source files.
   - Semantic consumes **zero** Core crates and must not add a reverse
     dependency on Core.
2. **Existing lockstep assumptions that must be relaxed at cutover** (kept
   untouched in this Stage 1 draft PR):
   - `python/dcc_mcp_core/_server/_gateway_server_bin.py` —
     `_warn_on_version_mismatch` currently logs a warning whenever
     `server_semver[:2] != core_semver[:2]`, stating both ship from one
     release. Replace with a compatibility-floor / protocol-capability check
     once independent Server versions ship.
   - `scripts/ci/check_lock_versions.py` —
     `check_uv_lock_published_versions` compares `pkg/*/pyproject.toml`
     against Core's root `CHANGELOG.md`. Scope this to Core-published packages
     after extraction, or decouple it once `pkg/` moves out.
   - `scripts/ci/core_version_contract.py` — `TOML_FIELDS` and
     `GENERIC_FILES` currently require `pkg/dcc-mcp-server-bin/pyproject.toml`,
     `pkg/dcc-mcp-server-bin/python/dcc_mcp_server/__init__.py`, and
     `pkg/dcc-mcp-core-semantic/pyproject.toml` to mirror Core's version, and
     `JSON_FIELDS["server.json"]` locks both `$.version` and
     `$.packages[0].version` (`identifier: "dcc-mcp-server"`) to Core.
   - `server.json` — MCP Registry metadata currently declares a single PyPI
     package (`identifier: "dcc-mcp-server"`) whose version is synced in
     lockstep with Core by `scripts/ci/core_version_contract.py` and
     `release-please-config.json`. Decouple `packages[0].version` from Core's
     release bump at cutover (pin an independently released `dcc-mcp-server`
     version or move the server package descriptor to the standalone
     `dcc-mcp-server` repo) so registry metadata does not point to a
     nonexistent Core-matched version.
   - `release-please-config.json` — `extra-files` currently bumps those three
     `pkg/` files and `server.json` in lockstep with Core. Remove the `pkg/`
     entries (and decouple `server.json` package versioning) only during
     cutover after the standalone repositories are the sole publishers.
   - `scripts/ci/uv_lock_refresh.py` — continues refreshing
     `("dcc-mcp-core-semantic", "dcc-mcp-server")` from PyPI while preserving
     all `cp37` wheels and `requires-python = ">=3.7"`.

## 4. Compatibility Guarantees (CLI, Wrapper, Paths, Updates, Registration)

### Installer URLs and Update Manifests

- `scripts/install-cli.sh` and `scripts/install-cli.ps1` continue fetching
  `dcc-mcp-update-manifest-<platform>.json` from
  `https://github.com/dcc-mcp/dcc-mcp-cli/releases`, enforcing HTTPS + TLS 1.2,
  official asset URL prefix checks, and lowercase 64-hex SHA-256 verification.
  They install both `dccmcp` and the `dcc-mcp-cli` compatibility alias.
- `scripts/release/generate_update_manifest.py` emits
  `dcc-mcp-update-manifest-<platform>.json` with `dcc-mcp-server` entries
  containing `{version, url, sha256, release_notes}` (UTF-8 LF bytes) consumed
  via `DCC_MCP_UPDATE_MANIFEST_URL`. Default `--repo` remains
  `dcc-mcp/dcc-mcp-core` until cutover redirects update pointers explicitly.
- Legacy Core GitHub Release asset URLs and existing PyPI versions are never
  overwritten, deleted, or reused.

### Server Binary Resolution and Subcommands

- `dcc_mcp_server.binary_path()` preserves its 5-step lookup order:
  1. `DCC_MCP_SERVER_BIN` environment override
  2. `<package>/../scripts/dcc-mcp-server[.exe]`
  3. `sys.prefix/{Scripts,bin}/dcc-mcp-server[.exe]`
  4. `sysconfig` scripts directories (current and user schemes)
  5. `shutil.which("dcc-mcp-server")`
- `dcc_mcp_core._server._gateway_server_bin._resolve_server_bin()` preserves:
  1. `DCC_MCP_SERVER_BIN`
  2. `shutil.which("dcc-mcp-server")`
  3. `dcc_mcp_server.binary_path()` fallback (logged once per process)
- Public CLI modes stay unchanged: implicit root / `auto` / `serve`
  (`--no-auto-gateway`, `--legacy-gateway-election`), `sidecar` (probe
  `--metadata-file` via `dcc-mcp-server sidecar --help`), `gateway`, and
  `translate`.
- Server wheels keep `py3-none-` tags, `Requires-Python: >=3.7`, and
  `manylinux2014` / `manylinux_2_17` glibc floors (enforced by
  `scripts/release/server_wheel_tags.py`). Linux release binaries remain free
  of `native-tls` and `openssl-sys` (enforced by
  `scripts/ci/check_server_binary_tls_graph.sh`).
- Instance metadata field `dcc_mcp_server_version` continues reporting the
  resolved Core runtime version from `dcc_mcp_core._server.config` and
  `install_lifecycle.py` for existing registry consumers.
- Staged atomic updates remain handled by `dcc-mcp-updater` (`Sha256Digest`,
  `apply_staged_binary_update`, `apply_staged_update_set`, backed by
  `sidecarkit`).

### Semantic Backend Contract

- `dcc_mcp_core.vector_embedder.OnnxEmbedder._load_backend()` preserves its
  3-tier resolution chain:
  1. `dcc_mcp_core_semantic.native.NativeEmbedder` (`backend_name = "native"`)
  2. `fastembed.TextEmbedding` (`backend_name = "python-fastembed"`) on
     `"unknown embedding model"` or missing companion wheel
  3. `EmbedderError` with `pip install 'dcc-mcp-core[semantic]'` install hint
- Environment variables `DCC_MCP_EMBED_MODEL` and `DCC_MCP_EMBED_MODEL_DIR`
  and default model `BAAI/bge-small-en-v1.5` (384-dim) stay unchanged.
- Dual wheel builds remain required:
  - `cp37-cp37m`: features `["python-bindings", "ext-module"]` (non-abi3)
  - `cp38-abi3`: features `["python-bindings", "ext-module", "abi3-py38"]`

## 5. CI Trigger Decoupling Design

In the monorepo today, `scripts/ci/plan_checks.py` routes changes inside
`crates/dcc-mcp-server/**` and `crates/dcc-mcp-semantic/**` through the Core
CI graph, and changes to `pkg/**` or shared lockfiles fall back to `FULL`
(which triggers Core's Python ABI wheel matrices, integrations, and docs).

After extraction, the change-trigger matrix decouples into three independent
pipelines:

| Change scope | Core repo triggers | Server repo triggers | Semantic repo triggers |
| --- | --- | --- | --- |
| Core-only (`src/`, Core crates, `python/dcc_mcp_core/`) | Core Rust + Python/ABI + py37 + affected integrations | None (unless Server updates its pinned Core rev) | None |
| Server-only (`dcc-mcp-server` repo) | **None** — no Core Python ABI matrix | Rust check/test + Linux/Windows server binary + `py3-none` wheel; macOS on-demand for PRs, full native matrix on release | None |
| Semantic-only (`dcc-mcp-core-semantic` repo) | **None** — no Core Python ABI matrix | None | Rust check/test (rustls, zero Core deps) + cp37/abi3 preview wheels; macOS on-demand for PRs, full native matrix on release |
| Shared Core contract/protocol bump | Core CI + targeted consumer compatibility dispatch | Pin-bump PR tested against new Core rev | None (unless `_native` contract changes) |

Required benchmark evidence before cutover (Stage 2):
- Measure cold and warm build durations per repo (with and without
  `workspace-hack`).
- Compare total CI runner minutes per Server-only, Semantic-only, and Core-only
  PR before vs after extraction.
- Verify no workflow publishes production artifacts until cutover.

## 6. Cutover Prerequisites and Rollback Plan

### Prerequisites (all must pass before any production switch)

1. Standalone preview candidates built with full native release matrices,
   locked `Cargo.lock`, MIT + third-party license notices, SHA-256 checksums,
   and provenance receipts in both new repositories (non-publishing).
2. Stage 2 mixed-version compatibility matrix passes:
   - Current and previous `dcc-mcp-core` with independent `dcc-mcp-server`
     versions.
   - `dcc-mcp-core` default install and `dcc-mcp-core[semantic]` opt-in.
   - Native Python 3.7 Core wheel + `cp37` non-abi3 / `cp38-abi3` semantic
     wheels.
   - Offline / missing-model fallback in `OnnxEmbedder._load_backend`.
   - Gateway election/discovery, bridge/stdio/HTTP, sidecar lifecycle, and
     update manifest pointers.
3. Live clean Windows host and downstream DCC smoke tests (Maya, Substance
   Painter, Blender, and desktop control-plane boundaries).
4. Relax the lockstep checks listed in Section 3 (version-mismatch warning,
   `check_lock_versions.py`, `core_version_contract.py`, `server.json`
   `packages[0].version`, and `release-please-config.json`) in a dedicated
   Core PR after review.
5. Explicit maintainer approval for single-publisher PyPI Trusted Publisher
   cutover for `dcc-mcp-server` and `dcc-mcp-core-semantic` (never dual active
   publishers).

### Rollback Plan

1. **Before PyPI Trusted Publisher cutover:** abort by keeping the Core
   monorepo release jobs active and leaving the new repos in preview-only mode;
   no user-facing artifacts or update pointers change.
2. **After cutover, if a Server or Semantic release regresses:**
   - Do **not** delete, overwrite, or reuse published versions/tags.
   - Publish a forward patch release from the affected standalone repo, or
     temporarily narrow Core's dependency pin/exclusion constraint (e.g.
     yanking the broken wheel on PyPI only if needed, keeping prior versions
     installable).
   - If the standalone release pipeline itself is blocked, revert the PyPI
     Trusted Publisher binding back to `dcc-mcp/dcc-mcp-core` with maintainer
     approval and release a new patch version from the still-intact legacy
     directories (never removed until post-cutover soak completes).
   - Restore update manifest pointers to the last known-good immutable release
     tag and SHA-256 digests.

## 7. Active Non-Collision Boundaries & Unverified Items

### Preserved Active Core Items (untouched by this Stage 1 draft)

- Existing Core `v0.22.7` server wheel backfill remains isolated.
- Open PR `#3148` (`uv.lock` refresh) — `uv.lock` is not modified here.
- Open PR `#3137` (Linux py37 builder image adoption) — `.github/actions/build-wheel/action.yml`,
  `.github/workflows/build-wheels.yml`, `.github/workflows/ci.yml`,
  `compatibility/python.json`, `scripts/ci/check_python_support.py`,
  `scripts/ci/python_support_contract.py`,
  `scripts/release/build_manylinux_semantic_wheel.sh`,
  `tests/test_build_wheels_workflow.py`, and
  `tests/test_python_support_contract.py` are not modified here.
- Python 3.7 compatibility floor (preserved under `#3134` and
  `compatibility/python.json`) is maintained.

### Unverified in Stage 1 (deferred to Stage 2 / independent repo PRs)

- Cold/warm build durations and CI runner-minute savings for extracted repos.
- Standalone wheel artifacts, SHA-256 digests, and provenance receipts from
  `dcc-mcp/dcc-mcp-server` and `dcc-mcp/dcc-mcp-core-semantic`.
- Live mixed-version matrix execution across published and candidate wheels.
- Clean Windows host and live DCC (Maya, Substance Painter, Blender, Desktop)
  smoke tests.
- Actual PyPI Trusted Publisher cutover and legacy directory removal (strictly
  blocked until Stage 2 acceptance and maintainer confirmation).
