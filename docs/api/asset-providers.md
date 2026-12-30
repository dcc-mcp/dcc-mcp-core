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
without adding `openassetio` to Core dependencies. A separate provider
repository should be created only after an optional Python or C++ OpenAssetIO
manager plugin is validated against live hosts in addition to this local proof.

## Current proof limits

- `LocalAssetManagerProvider` is a disposable local test manager for contract
  validation, not a production asset database.
- `OpenAssetIOAdapter` probes availability and fails with an actionable error
  when `openassetio` is absent; binding a live external OpenAssetIO manager
  plugin and USD resolver binary remains outside this first slice.
