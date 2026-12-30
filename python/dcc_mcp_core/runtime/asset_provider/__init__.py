"""Vendor-neutral optional provider boundary for managed asset resolution and publishing.

Core deliberately does not embed an asset database, scheduler, or proprietary
storage SDK.  External asset-management adapters (for example an optional
OpenAssetIO manager bridge) plug in through :class:`AssetManagementProvider`
and the ``dcc_mcp.asset_providers`` Python entry-point group.

Immutable byte transfers and optimistic revision conflict checks reuse
:class:`dcc_mcp_core.asset_sync.FileAssetSyncStore`.  Portable DTOs carry
opaque references, project/account scope, exact immutable versions, and
SHA-256 digests without leaking workstation paths, credentials, or mutable
aliases such as ``latest``.
"""

from __future__ import annotations

from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_PUBLISH
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_READ
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_RELATIONSHIP
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PROVIDER_ENTRY_POINT_GROUP
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAccessScope
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAuthorizationError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetCandidatePublishRequest
from dcc_mcp_core.runtime.asset_provider.contracts import AssetManagementProvider
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPermissionDeniedError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPreflightResult
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderCapability
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderHealth
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderStatus
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderUnavailableError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderValidationError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPublishReceipt
from dcc_mcp_core.runtime.asset_provider.contracts import AssetReference
from dcc_mcp_core.runtime.asset_provider.contracts import AssetRelationship
from dcc_mcp_core.runtime.asset_provider.contracts import AssetScopeDeniedError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetTaskLock
from dcc_mcp_core.runtime.asset_provider.contracts import DisabledAssetProvider
from dcc_mcp_core.runtime.asset_provider.contracts import ResolvedAsset
from dcc_mcp_core.runtime.asset_provider.contracts import _scope_channel_id
from dcc_mcp_core.runtime.asset_provider.local_manager import LocalAssetManagerProvider
from dcc_mcp_core.runtime.asset_provider.openassetio import AssetProviderFactory
from dcc_mcp_core.runtime.asset_provider.openassetio import OpenAssetIOAdapter
from dcc_mcp_core.runtime.asset_provider.openassetio import build_usd_asset_resource_spec
from dcc_mcp_core.runtime.asset_provider.openassetio import discover_asset_provider_factories
from dcc_mcp_core.runtime.asset_provider.openassetio import is_openassetio_available
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_MANAGER_IDENTIFIER
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import PersistentDisposableAssetManager
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import create_openassetio_manager
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import make_disposable_manager_plugin

__all__ = [
    "ASSET_PERMISSION_PUBLISH",
    "ASSET_PERMISSION_READ",
    "ASSET_PERMISSION_RELATIONSHIP",
    "ASSET_PROVIDER_ENTRY_POINT_GROUP",
    "OPENASSETIO_MANAGER_IDENTIFIER",
    "AssetAccessScope",
    "AssetAuthorizationError",
    "AssetCandidatePublishRequest",
    "AssetManagementProvider",
    "AssetPermissionDeniedError",
    "AssetPreflightResult",
    "AssetProviderCapability",
    "AssetProviderError",
    "AssetProviderFactory",
    "AssetProviderHealth",
    "AssetProviderStatus",
    "AssetProviderUnavailableError",
    "AssetProviderValidationError",
    "AssetPublishReceipt",
    "AssetReference",
    "AssetRelationship",
    "AssetScopeDeniedError",
    "AssetTaskLock",
    "DisabledAssetProvider",
    "LocalAssetManagerProvider",
    "OpenAssetIOAdapter",
    "PersistentDisposableAssetManager",
    "ResolvedAsset",
    "_scope_channel_id",
    "build_usd_asset_resource_spec",
    "create_openassetio_manager",
    "discover_asset_provider_factories",
    "is_openassetio_available",
    "make_disposable_manager_plugin",
]
