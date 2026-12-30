"""Optional OpenAssetIO adapter, OpenUSD spec helper, and entry-point discovery."""

from __future__ import annotations

import hashlib
import importlib.util
from typing import Any
from typing import Callable

from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PROVIDER_ENTRY_POINT_GROUP
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAccessScope
from dcc_mcp_core.runtime.asset_provider.contracts import AssetCandidatePublishRequest
from dcc_mcp_core.runtime.asset_provider.contracts import AssetManagementProvider
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPreflightResult
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderHealth
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderStatus
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderUnavailableError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPublishReceipt
from dcc_mcp_core.runtime.asset_provider.contracts import AssetReference
from dcc_mcp_core.runtime.asset_provider.contracts import AssetRelationship
from dcc_mcp_core.runtime.asset_provider.contracts import AssetTaskLock
from dcc_mcp_core.runtime.asset_provider.contracts import ResolvedAsset
from dcc_mcp_core.runtime.asset_provider.contracts import _scope_channel_id
from dcc_mcp_core.runtime.asset_provider.contracts import _snapshot_portable_value


def is_openassetio_available() -> bool:
    """Return ``True`` only when the optional ``openassetio`` SDK is importable."""
    return importlib.util.find_spec("openassetio") is not None


class OpenAssetIOAdapter:
    """Lazy wrapper boundary for an optional official OpenAssetIO SDK manager.

    Core never imports ``openassetio`` at module load time or declares it as a
    required dependency, preserving Python 3.7+ legacy DCC compatibility.
    """

    def __init__(self, *, manager_identifier: str | None = None) -> None:
        self._manager_identifier = manager_identifier

    def health(self) -> AssetProviderHealth:
        if not is_openassetio_available():
            return AssetProviderHealth(
                status=AssetProviderStatus.DISABLED,
                provider="openassetio",
                capabilities=(),
                detail="Optional 'openassetio' package is not installed; install it in an isolated extension env.",
                probe_results={"sdk": "missing"},
            )
        return AssetProviderHealth(
            status=AssetProviderStatus.DEGRADED,
            provider="openassetio",
            capabilities=(),
            detail="SDK is present; configure a manager plugin instance to enable operations.",
            probe_results={"sdk": "present", "manager": self._manager_identifier or "unconfigured"},
        )

    def _require_sdk(self) -> None:
        if not is_openassetio_available():
            raise AssetProviderUnavailableError(
                "Optional dependency 'openassetio' is not installed. "
                "Install it in an isolated provider environment without modifying Core."
            )
        raise AssetProviderUnavailableError("No OpenAssetIO manager plugin is bound to this adapter instance.")

    def resolve(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> ResolvedAsset:
        self._require_sdk()

    def query_relationships(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> tuple[AssetRelationship, ...]:
        self._require_sdk()

    def preflight_publish(self, request: AssetCandidatePublishRequest) -> AssetPreflightResult:
        self._require_sdk()

    def publish_candidate(self, request: AssetCandidatePublishRequest) -> AssetPublishReceipt:
        self._require_sdk()

    def close(self) -> None:
        return None


def build_usd_asset_resource_spec(
    resolved: ResolvedAsset,
    *,
    name: str | None = None,
    description: str | None = None,
) -> dict[str, Any]:
    """Build a path-free spec dict for ``dcc_mcp_core.usd_resources``.

    Lets OpenUSD routes reference the pinned managed asset using its
    ``artefact://sha256/<hex>`` URI, opaque reference, and exact version
    without exposing local workstation paths.
    """
    scope_key = _scope_channel_id(resolved.project_id, resolved.account_id)
    ref_hash = hashlib.sha256(resolved.reference.encode("utf-8")).hexdigest()[:16]
    version_slug = resolved.exact_version.replace("/", "_")
    return {
        "uri": f"openusd://assets/{scope_key}/{ref_hash}/{version_slug}",
        "name": name or f"{resolved.exact_version}.{resolved.format}",
        "description": description or f"Managed asset {resolved.reference} ({resolved.exact_version})",
        "mimeType": resolved.mime,
        "file_ref": _snapshot_portable_value(resolved.file_ref),
        "metadata": {
            **_snapshot_portable_value(resolved.metadata),
            "managed_reference": resolved.reference,
            "project_id": resolved.project_id,
            "account_id": resolved.account_id,
            "exact_version": resolved.exact_version,
            "digest": resolved.digest,
        },
    }


AssetProviderFactory = Callable[..., AssetManagementProvider]


def discover_asset_provider_factories(
    *, entry_points: Callable[..., Any] | None = None
) -> dict[str, AssetProviderFactory]:
    """Lazily discover opt-in asset provider factories from entry points."""
    if entry_points is None:
        try:
            from importlib import metadata as importlib_metadata
        except ImportError as exc:  # pragma: no cover - Python 3.7 compatibility
            try:
                import importlib_metadata  # type: ignore[import-not-found,no-redef]
            except ImportError as backport_exc:
                raise AssetProviderUnavailableError(
                    "Default asset provider discovery on Python < 3.8 requires the optional "
                    "'importlib-metadata' package."
                ) from (backport_exc or exc)
        entry_points = importlib_metadata.entry_points
    try:
        candidates = entry_points(group=ASSET_PROVIDER_ENTRY_POINT_GROUP)
    except TypeError:  # legacy importlib_metadata API
        all_points = entry_points()
        candidates = (
            all_points.select(group=ASSET_PROVIDER_ENTRY_POINT_GROUP)
            if hasattr(all_points, "select")
            else all_points.get(ASSET_PROVIDER_ENTRY_POINT_GROUP, ())
        )
    discovered: dict[str, AssetProviderFactory] = {}
    for entry_point in candidates:
        discovered[str(entry_point.name)] = entry_point.load()
    return discovered
