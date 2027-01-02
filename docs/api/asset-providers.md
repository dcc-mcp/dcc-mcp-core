# Asset-management providers

`dcc_mcp_core.runtime.asset_provider` defines the optional, vendor-neutral
boundary for managed asset resolution and candidate publishing. It follows the
same optional-provider pattern as `dcc_mcp_core.runtime.memory_provider`
(ADR-036) and reuses `dcc_mcp_core.asset_sync.FileAssetSyncStore` for immutable
content-addressed transfers and optimistic revision conflict detection.

Core does not embed an asset database, scheduler, or vendor SDK (including
`openassetio`). Python 3.7+ compatibility is preserved for constrained DCC
hosts (`core`, `maya`, `houdini`, `unreal`, `3dsmax`).

## Quick start

```python
from pathlib import Path

from dcc_mcp_core.runtime.asset_provider import (
    ASSET_PERMISSION_PUBLISH,
    ASSET_PERMISSION_READ,
    ASSET_PERMISSION_RELATIONSHIP,
    AssetAccessScope,
    AssetCandidatePublishRequest,
    AssetReference,
    LocalAssetManagerProvider,
    build_usd_asset_resource_spec,
)

provider = LocalAssetManagerProvider(".dcc-mcp/disposable-asset-store")
ref = AssetReference("asset://show/hero_chair", project_id="show", account_id="acct-a")
seed_file = Path(".dcc-mcp/hero_chair_v001.usda")
seed_file.parent.mkdir(parents=True, exist_ok=True)
seed_file.write_text('#usda 1.0\ndef Xform "HeroChair" {}\n', encoding="utf-8")
provider.register_version(
    ref,
    seed_file,
    exact_version="v001",
    format="usda",
    mime="model/vnd.usd.usda+text",
)
read_scope = AssetAccessScope(
    project_id="show",
    account_id="acct-a",
    permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP}),
)

resolved = provider.resolve(ref, read_scope)
task_lock = resolved.pin_for_task("task-01")
# Even if the manager advances `latest`, resolving with task_lock keeps the pinned version.
pinned = provider.resolve(ref, read_scope, task_lock=task_lock)
usd_spec = build_usd_asset_resource_spec(pinned)
```

## Entry-point discovery

External provider packages register factories under
`dcc_mcp.asset_providers`:

```toml
[project.entry-points."dcc_mcp.asset_providers"]
openassetio = "my_asset_extension:make_provider"
```

Discover factories lazily with `discover_asset_provider_factories()`. Discovery
never enables a provider or imports an optional SDK until requested.

## Security and revision boundaries

- **Explicit capability discovery**: providers declare `read`, `relationship`,
  and `publish` via `AssetProviderHealth.capabilities`.
- **Portable receipts**: DTOs carry opaque references, project/account scope,
  exact immutable versions, and `sha256:<hex>` digests. Local filesystem paths,
  credential-like metadata keys, and mutable aliases (`latest`, `head`, `tip`)
  are rejected.
- **Separate publish permission**: `asset:read` never grants `asset:publish`
  or automatic approval. Candidate publishes remain in `status="candidate"`.
- **Idempotency and conflicts**: retries with the same `idempotency_key` and
  payload return the original receipt with `reused=True`; stale
  `expected_head_revision` raises `AssetSyncConflictError`.

## Optional OpenAssetIO evaluation

`OpenAssetIOAdapter` provides a lazy import guard (`is_openassetio_available()`)
and an optional SDK-backed manager bridge (`create_openassetio_manager`,
`make_disposable_manager_plugin`, `OpenAssetIOAdapter.from_disposable_store`)
without adding `openassetio` to mandatory Core dependencies.

Install the optional extra only in an isolated Python 3.10+ environment:

```bash
pip install "dcc-mcp-core[openassetio]"
```

| Property | Value |
| --- | --- |
| Tested SDK version | `openassetio==1.0.2` (`>=1.0.2,<2.0`) |
| Supported Python | `>=3.10` for `openassetio`; Core remains `>=3.7` |
| Platforms (upstream wheels) | Windows, macOS, Linux |
| Manager identifier | `org.dcc_mcp.asset_provider.local_disposable` |
| Supported capabilities | `entityReferenceIdentification`, `managementPolicyQueries`, `entityTraitIntrospection`, `resolution`, `relationshipQueries`, `publishing` (disabled when `read_only=True`) |
| Unsupported capabilities | `statefulContexts`, `customTerminology`, `existenceQueries`, `defaultEntityReferences` |

When `openassetio` is absent, `OpenAssetIOAdapter.health()` returns
`status="disabled"` and operations raise `AssetProviderUnavailableError`. When
a manager is initialized with `read_only=True`, `hasCapability(kPublishing)`
returns `False`, `health().probe_results["publish"]` is `"unsupported"`, and
publish calls fail explicitly with `AssetProviderUnavailableError`.

## Current proof limits

- `PersistentDisposableAssetManager` and the disposable OpenAssetIO manager
  plugin persist state to a single atomic JSON index inside a temporary store
  root for cross-process SDK verification. They are not a production asset
  database or scheduler.
- This slice proves official OpenAssetIO 1.0.2 SDK lifecycle, capability
  discovery, cross-process immutable resolution after `latest` advances,
  relationship queries, revoked/expired/read-only scope rejection, stale head
  conflict detection, idempotent candidate registration, and readback.
- Do not create a separate provider repository until the native consumer
  boundary is verified.

### Relocating a pinned assembly

A root USD file can have the same digest in two revisions while its geometry
changes. Resolve each relationship at its parent receipt's exact version.
Check the edge digest against the resolved child and preserve the relative
layout in an authorized, isolated directory. Call
`receipt.verify_materialized(path, scope)` on each member before opening the
root. This checks scope, byte count and digest without consulting the latest
revision. The caller owns path selection and containment.

`tests/test_openassetio_manager.py` exercises two independent consumers of
an identical root with different geometry layers and a relative grid texture.
It removes the source files before resolving either assembly. Missing and
same-size substituted members are negative controls.

A separate local check used the synthetic pinned assembly in Blender 5.2.3
and Maya 2026. Each consumer edited a custom property, saved a native
candidate and reopened it. Both retained the original proportions, four
vertices, two triangles, distinct per-face material assignments, one UV set,
the texture connection and the edit. Blender read back the image bytes and
Maya resolved the file under its relocated root. The pinned inputs were
unchanged. This small fixture does not establish full shading equivalence,
production manager support or general USD round-trip fidelity.
