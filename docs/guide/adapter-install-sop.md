# Adapter Install SOP v1

This guide defines the agent-first installation contract for every public
DCC-MCP adapter. It standardizes the interface an agent can discover, execute,
verify, repair, upgrade, and uninstall without guessing adapter-specific
commands or interpreting prose.

The words **MUST**, **MUST NOT**, **SHOULD**, and **MAY** are normative. The
contract applies to adapter-owned installers now and to the shared Core
installer as its remaining execution slices adopt the same behavior. The Core
CLI now emits this schema for plan execution, including real step and rollback
outcomes. Interpreter discovery, receipt ownership, a standalone verification
command, uninstall, idempotent retry, and catalog migration remain separate
implementation slices.

See [Adapter Install Lifecycle](adapter-install-lifecycle.md) for Core's
import-light sidecar, readiness, process, and lock-classification primitives.

## Universal command surface

The universal front door is plan-first:

```bash
dccmcp install --dcc-type <dcc>
dccmcp install --dcc-type <dcc> --execute --json
```

An adapter that owns host-specific installation behavior MUST expose one
console entry point with these verbs:

```text
dcc-mcp-<dcc> install|status|verify|uninstall|upgrade
```

Every applicable verb MUST use the same flags:

| Flag | Contract |
|---|---|
| `--json` | Emit exactly one JSON result document to stdout. Diagnostics go to stderr. |
| `--yes` | Execute a mutating adapter command without an interactive prompt. |
| `--dry-run` | Resolve and validate the full plan without changing host, package, or receipt state. |
| `--dcc-path <path>` | Select the exact host executable/application and its matching versioned profile. |
| `--python <path>` | Select the exact target interpreter used for package and import checks. |

The Core front door uses `--execute`; adapter-owned commands use `--yes`.
Commands MUST NOT invent another executable name, positional-only project
shape, or adapter-specific spelling for these concepts. Existing legacy entry
points MAY remain as compatibility shims, but documentation and machine-readable
next steps MUST use the standard surface.

`status` and `verify` are read-only. `install`, `upgrade`, and `uninstall` MUST
plan by default and mutate only with their execution flag. `--json` MUST never
cause an interactive prompt.

## Plan and execution contract

The default invocation returns an auditable plan. Planning MUST perform every
safe resolution and preflight needed to predict execution:

- adapter and Core versions;
- resolved DCC executable, DCC version, and versioned user/project profile;
- resolved target interpreter and how it was selected;
- current state: `fresh`, `current`, `upgrade`, `repair`, or `partial`;
- permissions and loaded/locked install-root evidence;
- ordered acquisition, package, host-enablement, receipt, and verification
  steps;
- the stable receipt path; and
- executable recovery steps for anything the installer cannot complete.

`--dry-run` MUST take the same resolution and preflight path as execution and
MUST NOT write staging directories, packages, host configuration, or receipts.
Executing a previously displayed plan MUST repeat safety-sensitive preflight;
filesystem, host, process, or version state may have changed.

The stable process exit codes are exported from `dcc_mcp_core.deployment`:

| Code | Public constant | Meaning |
|---:|---|---|
| `0` | `INSTALL_EXIT_OK` | Plan or operation completed with the reported usable/expected state. |
| `10` | `INSTALL_EXIT_PREFLIGHT` | Host, interpreter, version, permission, policy, or partial-state preflight failed. |
| `20` | `INSTALL_EXIT_ACQUIRE` | A pinned package or artifact could not be acquired or verified. |
| `30` | `INSTALL_EXIT_INSTALL` | Staging, host enablement, receipt commit, uninstall, or rollback failed. |
| `40` | `INSTALL_EXIT_VERIFY` | Artifacts were installed, but verify-to-usable failed. |
| `50` | `INSTALL_EXIT_REQUIRES_RESTART` | A loaded/locked artifact requires deferred cleanup after the host restarts. |

Exit `50` is reserved for real lock/deferred-cleanup evidence. A closed host,
missing readiness probe, or ordinary verification failure is exit `40`, not a
fabricated restart requirement.

## JSON result contract

Every verb MUST emit Install SOP schema version 1 with these required fields:

```json
{
  "schema_version": 1,
  "status": "planned",
  "dcc_type": "example",
  "adapter_version": "1.2.3",
  "core_version": "0.20.9",
  "steps": [
    {"id": "preflight", "status": "ok"},
    {"id": "install", "status": "planned"},
    {"id": "verify", "status": "planned"}
  ],
  "next_steps": [
    {
      "id": "execute",
      "description": "Execute the validated install plan.",
      "command": ["dcc-mcp-example", "install", "--json", "--yes"],
      "why": "Planning does not mutate the host."
    }
  ],
  "receipt_path": null,
  "verify": {
    "directly_usable": false,
    "failure_stage": null,
    "failure_reason": null
  }
}
```

Load a fresh schema document without importing the native extension:

```python
from dcc_mcp_core.deployment import load_install_sop_schema

schema = load_install_sop_schema()
```

### What to put in `schema_version`

The value a report must carry is the `const` the active schema pins
`properties.schema_version` to. Read it from Core; do not hardcode it and do not
reuse the artifact revision:

```python
from dcc_mcp_core.deployment import install_sop_report_schema_version

report = {"schema_version": install_sop_report_schema_version(), ...}
```

`install_sop_report_schema_version()` is the only recommended way to fill the
field. Copying `INSTALL_SOP_SCHEMA_REVISION` into a report is always wrong: the
artifact revision is an independent counter that happens to be an integer too
(see [Two counters, not one](#two-counters-not-one)).

Adapters should validate emitted reports through Core's full Draft 2020-12
implementation instead of adding a Python `jsonschema` runtime dependency:

```python
from dcc_mcp_core.deployment import validate_install_sop_report

validate_install_sop_report(report)
```

This validator requires an official native Core wheel. The import-light
`py37-lite` wheel can still load the schema document, but it intentionally does
not pretend to provide native report validation.

### Validation and authorization boundary

Schema validation is not a complete safety gate and does not grant authority to
execute a returned next step. It verifies the byte-pinned canonical schema,
report structure, unique step and next-step IDs, and Unicode General Category
`Cc` control-character constraints (including C0 and C1). Schema and semantic
checks consume the same captured canonical JSON document, so later changes to a
caller-owned mapping cannot change what the semantic pass observes. The
downstream installer or agent remains the authorization boundary: immediately
before mutation it MUST resolve file targets against an approved root, reject
path traversal and unauthorized absolute paths, authorize the executable, and
review all command arguments against the active policy. A structurally valid
`command` or `file_edit` is data to authorize, not permission to execute.

The same document is packaged as
`dcc_mcp_core/schemas/adapter-install-sop-v2.schema.json` with canonical id
`https://dcc-mcp.github.io/schemas/adapter-install-sop-v2.schema.json`.

### Schema artifact versioning and immutability

Schema artifacts are versioned as immutable `-vN` products. Once a release ships
`-vN`, that artifact is append-only:

- **Never rewrite a published `-vN` in place.** A content change ships as
  `-v(N+1)`: a **new file name** (`adapter-install-sop-v(N+1).schema.json`) plus a
  **new canonical `$id`**. Editing a published file and moving its digest pins in the
  same commit is the failure mode that produced the `0.20.30` incident, where
  `adapter-install-sop-v1.schema.json` kept its name and `$id` while its bytes were
  replaced and every downstream integrity anchor broke at once.
- **The previous revision keeps shipping.** Consumers resolve an artifact by `$id`
  and by digest, so deleting `-vN` breaks every anchor that already pinned it. Both
  Install SOP artifacts ship in the wheel for exactly this reason.
- **Digest pins are anchored to release tags, not recomputed from the working tree.**
  See [Enforcement](#enforcement) below.

`adapter-install-sop-v1.schema.json` is **frozen** at the bytes released in core
`0.20.30`–`0.20.33` (size 4899, sha256
`2b3a8a101384a5163c7569c4a2b0de6586c672c5ee291735f94334a33b7d37a0`) and is no
longer modified. The current canonical artifact is
`adapter-install-sop-v2.schema.json`, named by
`python/dcc_mcp_core/deployment/install_sop.py` through `INSTALL_SOP_SCHEMA_REVISION`,
`_INSTALL_SOP_SCHEMA_ID`, and `_SCHEMA_PATH`. That revision counter identifies the
**artifact**; it is deliberately not the report document's own `schema_version`
field, which stays at `1`. Both frozen `-v1` and `-v2` contain the optional
`catalog` object; `-v2` republishes that content under a new artifact identity.

#### Two counters, not one

The Install SOP contract carries two independent integers that are easy to
confuse, and mixing them up produces a report that every validator rejects:

| Counter | Meaning | Current value | How to read it |
| --- | --- | --- | --- |
| Artifact revision | Which published schema *file* (`-vN`) you pinned | `2` | `INSTALL_SOP_SCHEMA_REVISION` |
| Report `schema_version` | The document format a report declares | `1` | `install_sop_report_schema_version()` |

They move on separate schedules. Publishing `-v(N+1)` ships a new **file name**
and a new canonical `$id`, and it only ever adds *optional* members. The frozen
`-v1` already contains the optional `catalog` object. A new revision therefore never
redefines what an existing document means, so the report field stays put: a
report written against `-v1` remains valid under `-v2`.

`INSTALL_SOP_SCHEMA_VERSION` was the previous name of the artifact revision. It
read like the report field, several adapters emitted `2` into a field the schema
pins to `1`, and the reports were rejected. It still resolves to the artifact
revision but now raises `DeprecationWarning`; migrate to
`INSTALL_SOP_SCHEMA_REVISION` or, if you were filling a report, to
`install_sop_report_schema_version()`.

#### Enforcement

Four **live** digest pins cover the Install SOP contract, and all four are computed
from the current file: `compatibility/python.json`,
`python/dcc_mcp_core/deployment/install_sop.py`,
`crates/dcc-mcp-models/src/schema_validation.rs`, and the cross-assert in
`tests/test_install_catalog_provenance_contract.py`. Because they are derived from
whatever the file currently contains, updating them in the same commit keeps CI
green -- they cannot detect an in-place rewrite on their own.

The release-anchored pin registry closes that gap:

- [`compatibility/schema-pins.json`](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/compatibility/schema-pins.json)
  maps each published schema `$id` to a `released` map of `{tag: sha256}` pairs -- for
  example `adapter-install-sop-v1` at `v0.20.29` and `v0.20.30`.
- `tests/test_released_schema_immutability.py` asserts two things: the bytes at every
  registered tag still hash to the registered digest, **and** the bytes `git` would
  commit at `HEAD` equal the digest of the newest registered release. Digests are read
  from git object bytes rather than from a raw working-tree read, so `core.autocrlf`
  differences on Windows checkouts cannot produce a false failure.
- Therefore a published `-vN` cannot be rewritten: the only way forward is a new
  `-v(N+1)` revision. A registered digest MUST NOT be edited or deleted -- it is the
  tamper evidence the gate compares against. Register a schema the first time a
  release ships it.

Adding a pin and the full rule set →
[`compatibility/README.md`](https://github.com/dcc-mcp/dcc-mcp-core/blob/main/compatibility/README.md#released-schema-pins)
(`released-schema-immutability` CI job). Field delta and adapter migration steps →
[Install SOP v2 migration](adapter-install-sop-v2-migration.md).

The required top-level fields are stable across artifact revisions. Additive
adapter fields are allowed. A consumer MUST reject an unsupported higher schema
version with an upgrade diagnostic; it MUST NOT silently reinterpret, delete, or
rewrite the result.

For the Core CLI, `install --dcc-type <dcc> --json` remains a non-mutating plan
with its existing plan shape. `install --dcc-type <dcc> --execute --json`
instead emits exactly one post-execution schema-v1 document and uses the stable
Install SOP process exit code reported in `exit_code`. It never echoes the
pre-execution plan as an execution result. The report includes stable step IDs,
observed step states, rollback attempts and outcomes, executable recovery
commands, nullable receipt state, and verification state. Raw paths, subprocess
output, exception text, and credentials do not enter public fields or operator
diagnostics. `--execute` is the explicit mutation opt-in, so JSON execution does
not add an interactive prompt.

The current Core executor verifies local install artifacts but does not launch
or control the DCC. Locally completed artifact steps report `ok`, while the
manual `register-dcc` step reports `deferred`; the overall result is `partial`
with exit `0`, and `verify.directly_usable` remains false with
`LIVE_DCC_VERIFICATION_REQUIRED`. `confirm-readiness` is returned as an
executable next step. This is a truthful boundary, not a substitute for the
later standalone verification slice.

`status` is one of `planned`, `running`, `ok`, `failed`, `partial`, or
`requires_restart`. Each `steps[]` entry has a stable `id` and `status`.
Additional duration, result, rollback, or diagnostic fields MAY be attached to
the step.

Each `next_steps[]` entry MUST contain `id`, `description`, and `why`, plus
exactly one executable form:

- `command`: an argv array of non-empty, non-whitespace arguments, never a
  shell-joined string; or
- `file_edit`: `{path, action, content?}` with `action` equal to `create`,
  `update`, or `remove`. `content` is required for `create` and `update`, and
  MUST be omitted for `remove`.

Prose-only next steps are non-conforming. Paths, arguments, and edits MUST be
specific enough for an agent to execute after applying its normal policy and
confirmation boundaries. Credentials and secrets MUST NOT appear in results,
receipts, commands, or logs.

## Preflight

Preflight MUST fail before mutation when it cannot prove a safe target.

### Host and profile resolution

- Detect supported host installations without launching or controlling their
  UI.
- `--dcc-path` overrides discovery and MUST select the matching host version
  and versioned profile/project layout.
- Record host path, host version, profile/project path, and selection source in
  the plan.
- Reject unsupported host versions against the adapter compatibility matrix.
- Never choose an unrelated newest profile when `--dcc-path` identifies a
  different installed version.

### Interpreter resolution

Resolve the target interpreter in this order:

1. `--python`;
2. `DCC_MCP_INSTALL_PYTHON`;
3. a host-specific embedded or sidecar interpreter discovered from the selected
   DCC;
4. an explicit preflight failure with executable remediation.

Hosted adapters MUST NOT silently fall back to an arbitrary `python` on
`PATH`. Record the executable, version, and resolution source. Verify that the
target interpreter can import the exact adapter version and a Core version that
satisfies the catalog's bounded `core_requirement` when present, or
`min_core_version` for legacy entries, before claiming success.

Implementation progress (partial): pip plans honor an explicit Python selection
(including `DCC_MCP_INSTALL_PYTHON`) and catalog `python_path` before discovery.
The planner reuses Core's read-only host detector and GUI/sibling detector to
find Maya/Houdini installations and select an existing mayapy/hython file, or
find Blender's bundled Python under a flat or versioned `python/bin` directory,
then records the selected
source in `python_source` and the pip action's `python` field. A recognized
host with no usable embedded interpreter, or a configured Python value naming a
known GUI binary, fails preflight before execution. No executable is launched to
build this plan. Blender.app bundles are resolved for the supported
`Contents/MacOS/Blender` and `Contents/Resources/<version>/python/bin` layout.
The planner does not discover all installed host versions, record interpreter
versions, or verify target imports/readiness. Other hosts keep their current
policy; #2252 remains open for the complete contract above.

The Core verify path now derives the bounded runtime requirement from
`min_core_version` when `core_requirement` is absent and checks the Core module
imported by the selected target interpreter. A target below that floor fails
verification with exit `40`.

Catalog entries may also declare `install.probe_tool` with the exact read-only
MCP tool used to verify adapter readiness after the host registers. The install
plan preserves this value in the `RegisterDcc` action and emits it in the
`wait-ready` next-step description. The CLI still leaves host registration and
probe execution to the adapter-owned live instance, so a plan never reports a
probe as completed without a real host response.

### Filesystem and current state

- Check parent-directory writability and any project-specific policy boundary.
- Inspect the target, registration files, host enablement, and prior receipt as
  one installation state.
- Detect `partial` state precisely; do not overwrite unknown or unreceipted
  user-owned files.
- Call `inspect_install_root` before removal or replacement of native payloads.
- Report exact locked paths and deferred work when a loaded artifact prevents
  a safe transaction.

## Host enablement

Installation finishes the host-side job. Copying a wheel or plugin directory
alone is not success. The transaction MUST perform and receipt the exact
enablement required by the host, for example a Maya module, Blender add-on
enablement, Houdini package JSON, UXP registration, Godot plugin enablement,
Nuke startup hook, or persistent `KATANA_RESOURCES` entry.

A GUI-only step is allowed only when the host API physically requires user
interaction. Return one structured `next_steps[]` entry with the exact host,
menu/control path, action, and reason. Do not use generic UI automation or
claim completion before that step is verified.

## Transaction and receipt contract

Every mutating install or upgrade MUST be transactional:

1. Create a unique staging directory on the destination filesystem.
2. Acquire pinned artifacts and verify integrity before touching the current
   install.
3. Build the complete extension, registration, interpreter binding, and host
   enablement in staging where the host permits it.
4. Inspect locks and stop only adapter-owned sidecars through explicit safe
   lifecycle contracts. Never terminate the user's DCC process.
5. Move the previous adapter-owned state to a transaction backup.
6. Commit the staged state and receipt atomically where the platform permits.
7. On any failure, remove the new state and restore every previous component,
   including the prior receipt.
8. Remove backups only after commit and required artifact checks succeed.

`safe_remove_tree` and `safe_replace_tree` provide structured lock handling,
but an adapter MUST NOT assume a helper name implies rollback. A delete-then-copy
implementation does not satisfy this transaction by itself. Use it only where
the destination is absent or wrap it in a staged backup/restore transaction.
Never half-delete an existing installation.

Each successful install writes a versioned receipt containing at least:

- schema and adapter version;
- DCC type/version and selected host/profile paths;
- target interpreter path/version and Core version;
- owned files plus content digests;
- registration and host configuration touched;
- server/sidecar binding information needed by verification; and
- transaction time and prior-version/upgrade provenance.

The Core CLI currently records the source, destination, and SHA-256 for Git
clones, verified ZIP extracts, local path copies, and Adobe debug links. It
recursively digests regular files and directories, includes empty directories,
rejects a symbolic link used as the root of a ZIP or local-copy destination,
rejects ZIP archives that contain symbolic-link entries before extraction,
and records exact target text for nested payload links, Git checkouts, and
Adobe debug links without traversing them. After the receipt identity matches,
each eligible acquisition action checks its own destination and digest before
it is skipped.

The result always returns `receipt_path`. `uninstall`, `upgrade`, repair, and
rollback consume the receipt rather than rediscovering ownership by filename.
Re-running the same desired version converges without duplicating hooks or
configuration.

When a Git, ZIP, local-path, or Adobe destination exists with a readable stale
receipt, the Core CLI refuses to overwrite the destination and reports the
step failure. Local copies use `INSTALL_STEP_FAILED`, while Git and ZIP
acquisition uses `ACQUIRE_STEP_FAILED`. Preserve the destination for
inspection. If a receipt cannot be read, preserve the receipt and retry with a
clean receipt location after recording the failure for inspection.

Uninstall MUST remove only receipted adapter-owned state and be idempotent when
that state is already absent. It MUST preserve user files and refuse ambiguous
unreceipted deletion. Core receipt-driven uninstall stages owned paths on the
same filesystem before removing them. A Windows lock returns exit `50`, keeps
the receipt and owned state available for retry, and emits a structured
restart-and-retry next step. If pip removal or final cleanup fails, the staged
paths are restored before the failure is reported. Upgrade MUST restore the prior working version when the
new transaction fails; rollback to "nothing installed" is non-conforming.

## Verify to usable

`install --execute` or adapter `install --yes` automatically chains the same
public verification used by the `verify` verb. Verification runs in this order:

1. receipt and expected-path consistency;
2. owned artifact existence and digest;
3. installed package/version metadata in the target interpreter;
4. adapter import in that exact interpreter;
5. host enablement/configuration and captured bootstrap-error state;
6. when the host can run, bounded readiness through
   `wait_for_sidecar_ready(..., probe_tool=<dcc>_diagnostics__ping)` or an
   equivalently typed, read-only adapter probe.

The `verify` object MUST always report:

- `directly_usable`: true only when every required stage succeeds;
- `failure_stage`: the first failed stage, otherwise null; and
- `failure_reason`: a specific safe diagnostic, otherwise null.

Transport registration, a copied plugin, a running process, or a healthy
gateway alone is not direct usability. If a real host is unavailable in CI,
contract tests MUST exercise the executable boundary and the release notes
MUST retain the live-host gap.

## Bootstrap diagnostics

Every startup hook MUST make early failures observable before the MCP service
exists. Python hosts SHOULD wrap their complete import/start block with
`capture_bootstrap_errors`. Non-Python hosts MUST provide an equivalent bounded,
structured, persistent record containing timestamp, startup stage, error class,
message, and adapter/Core version evidence.

The original host error remains visible. Capture failures are also surfaced;
they MUST NOT swallow or replace the original exception. Successful startup
clears or supersedes stale bootstrap errors so `verify` does not report an old
failure as current. Do not automatically close host dialogs, restart the host,
or retry startup without an explicit operator action.

## Documentation and catalog contract

Every adapter repository MUST have a root `install.md` based on the template
below. It owns host-specific requirements, compatibility, exact commands,
platform differences, and troubleshooting. The README links to it rather than
duplicating the runbook.

For the canonical runbook, the publisher pins the adapter repository path to
the resolved release commit:

```text
https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-<dcc>/<release-commit>/install.md
```

When the canonical file is absent, the publisher can pin an existing reviewed
catalog fallback from the same repository to that commit. See the
[release automation guide](adapter-release-index.md).

### Install SOP version declaration

Runbooks should declare the Install SOP version they follow with one lightweight
HTML comment marker in the document header (the first 4 KB):

```html
<!-- install-sop-version: 1 -->
```

The marker is the only adapter-owned signal the catalog publisher needs, so it
reads no adapter package metadata to record the version. Rules:

- The value MUST be an integer between `1` and `999999`. `1` is the current
  version. Values outside that range are rejected as out of range.
- One declaration per runbook. Repeating the same value is harmless; two
  different values are an error.
- A malformed declaration, for example `install-sop-version: v1`, fails the
  catalog refresh instead of being dropped silently.
- Omitting the marker is valid. If the catalog does not already declare
  `install.sop_version`, the publisher leaves that field unset.

The publisher resolves the runbook at the release commit, parses this marker,
and records `install.sop_version` on the published entry. A curated catalog
`sop_version` MUST match the declared value; a mismatch is a publication error.
Bump the marker only when the adapter's install contract actually adopts a new
SOP version.

## CI acceptance

At minimum, every adapter CI runs:

- schema validation of plan/status/verify/install/uninstall/upgrade JSON;
- plan and `--dry-run` with an assertion that no target or receipt changed;
- synthetic-profile install and receipt creation;
- a second identical install proving convergence;
- injected commit/receipt failure proving the prior state is restored;
- stale interpreter/server/profile diagnostics with stable exit codes;
- receipt-driven uninstall followed by an idempotent second uninstall;
- build/wheel inspection proving host bootstrap and install metadata ship;
- the repository's minimum-Python compatibility gate; and
- a real-host smoke where the runner can legally provide the DCC.

The smoke should cover plan -> execute -> verify -> status -> uninstall. CI
MUST NOT fake readiness or `requires_restart` to turn a missing host green.

## Reusable `install.md` template

Copy [templates/adapter-install.md](templates/adapter-install.md) to the adapter
repository root as `install.md`. Replace every placeholder token and
remove branches that do not apply. Keep all eight required sections even when a
section only states that no extra step is required.

The template is a public runbook, not an implementation substitute. Commands,
paths, probe tools, supported versions, and troubleshooting evidence must match
the adapter's executable tests.

## Deferred Core slices

Issue #2252 tracks later, separately reviewable work for embedded-interpreter
detection in the Rust CLI, idempotent executor rollback, lock-aware removal
integration, and catalog migration. The Core CLI now provides a receipt-driven
uninstall path that refuses ambiguous or drifted ownership. Adapter
conformance work can use this schema and documentation foundation without
waiting for those executor changes.

The shared pip executor now records the installed version and direct URL
metadata reported by the target environment before an upgrade. It restores the
same HTTPS wheel with its recorded SHA-256 during rollback, and refuses an
upgrade when that verified rollback artifact is unavailable. Receipt-backed
pip installs now write a bounded identity receipt and converge on a repeated
install of the same catalog target without invoking pip again. Receipt-backed
ownership now covers Git, ZIP, local path, and Adobe debug-link payloads.
Git, ZIP, and local path acquisition now build in a same-filesystem staging
directory and commit only after acquisition succeeds, so failed retries do not
leave a partial destination. Staged non-pip replacement and the remaining
idempotent executor contract are still separate slices.
