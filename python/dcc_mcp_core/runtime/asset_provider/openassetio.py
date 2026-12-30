"""Optional OpenAssetIO adapter, OpenUSD spec helper, and entry-point discovery."""

from __future__ import annotations

import hashlib
import importlib.util
import json
from pathlib import Path
import re
import time
from typing import Any
from typing import Callable
from urllib.parse import parse_qsl
from urllib.parse import urlencode
from urllib.parse import urlsplit
from urllib.parse import urlunsplit

from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.asset_sync import AssetSyncValidationError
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
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderHealth
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderStatus
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderUnavailableError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderValidationError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPublishReceipt
from dcc_mcp_core.runtime.asset_provider.contracts import AssetReference
from dcc_mcp_core.runtime.asset_provider.contracts import AssetRelationship
from dcc_mcp_core.runtime.asset_provider.contracts import AssetScopeDeniedError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetTaskLock
from dcc_mcp_core.runtime.asset_provider.contracts import ResolvedAsset
from dcc_mcp_core.runtime.asset_provider.contracts import _scope_channel_id
from dcc_mcp_core.runtime.asset_provider.contracts import _sha256_file
from dcc_mcp_core.runtime.asset_provider.contracts import _snapshot_portable_value
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_MANAGER_IDENTIFIER
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_ASSET
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_PUBLISH
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_RELATIONSHIP
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_SCOPE
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_VERSION
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import PersistentDisposableAssetManager
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import create_openassetio_manager


def is_openassetio_available() -> bool:
    """Return ``True`` only when the optional ``openassetio`` SDK is importable."""
    return importlib.util.find_spec("openassetio") is not None


def _parse_candidate_revision(exact_version: str) -> int:
    if exact_version.startswith("cand-r"):
        suffix = exact_version[len("cand-r") :]
        if suffix.isdigit():
            return int(suffix)
    raise AssetProviderValidationError(f"unexpected candidate version format: {exact_version!r}")


def _parse_observed_head_revision(message: str) -> int | None:
    """Extract observed head revision from a preflight conflict message when present."""
    match = re.search(r"\bhead is revision (\d+)\b", message)
    if match is None:
        return None
    return int(match.group(1))


class OpenAssetIOAdapter:
    """Lazy wrapper boundary for an optional official OpenAssetIO SDK manager.

    Core never imports ``openassetio`` at module load time or declares it as a
    required dependency, preserving Python 3.7+ legacy DCC compatibility.
    """

    def __init__(
        self,
        *,
        manager_identifier: str | None = None,
        manager: Any | None = None,
        receipt_store: PersistentDisposableAssetManager | None = None,
        now_fn: Callable[[], float] | None = None,
    ) -> None:
        self._manager_identifier = manager_identifier or (manager.identifier() if manager is not None else None)
        self._manager = manager
        self._receipt_store = receipt_store
        self._now_fn = now_fn or time.time
        self._seen_idempotency_keys: set[tuple[str, str, str]] = set()

    @classmethod
    def from_disposable_store(
        cls,
        store_root: str | Path,
        *,
        read_only: bool = False,
        now_fn: Callable[[], float] | None = None,
    ) -> OpenAssetIOAdapter:
        """Create an adapter bound to an isolated disposable OpenAssetIO manager."""
        manager = create_openassetio_manager(store_root, read_only=read_only, now_fn=now_fn)
        receipt_store = PersistentDisposableAssetManager(store_root, now_fn=now_fn)
        return cls(
            manager_identifier=OPENASSETIO_MANAGER_IDENTIFIER,
            manager=manager,
            receipt_store=receipt_store,
            now_fn=now_fn,
        )

    def _require_manager(self) -> Any:
        if not is_openassetio_available():
            raise AssetProviderUnavailableError(
                "Optional dependency 'openassetio' is not installed. "
                "Install 'dcc-mcp-core[openassetio]' (Python >=3.10) in an isolated "
                "provider environment without modifying Core."
            )
        if self._manager is None:
            raise AssetProviderUnavailableError("No OpenAssetIO manager plugin is bound to this adapter instance.")
        return self._manager

    def _build_context(
        self,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> Any:
        from openassetio.trait import TraitsData

        manager = self._require_manager()
        context = manager.createContext()
        locale = TraitsData()
        locale.addTrait(OPENASSETIO_TRAIT_SCOPE)
        locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "project_id", scope.project_id)
        locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "account_id", scope.account_id)
        locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "permissions", ",".join(sorted(scope.permissions)))
        locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "revoked", bool(scope.revoked))
        if scope.expires_unix_secs is not None:
            locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "expires_unix_secs", float(scope.expires_unix_secs))

        if version is not None or task_lock is not None:
            locale.addTrait(OPENASSETIO_TRAIT_VERSION)
            if version is not None:
                locale.setTraitProperty(OPENASSETIO_TRAIT_VERSION, "exact_version", version)
            if task_lock is not None:
                locale.setTraitProperty(
                    OPENASSETIO_TRAIT_VERSION,
                    "task_lock_json",
                    json.dumps(task_lock.to_dict(), sort_keys=True),
                )
        context.locale = locale
        return context

    @staticmethod
    def _raise_batch_error(error: Any) -> None:
        from openassetio.errors import BatchElementError

        ErrorCode = BatchElementError.ErrorCode
        code = error.code
        message = str(error.message)
        if code == ErrorCode.kAuthError:
            raise AssetAuthorizationError(message)
        if code == ErrorCode.kEntityAccessError:
            if "permission" in message.lower():
                raise AssetPermissionDeniedError(message)
            raise AssetScopeDeniedError(message)
        if code == ErrorCode.kInvalidPreflightHint:
            raise AssetSyncConflictError(message)
        if code == ErrorCode.kEntityResolutionError:
            raise FileNotFoundError(message)
        if code in (ErrorCode.kInvalidEntityReference, ErrorCode.kMalformedEntityReference):
            raise AssetProviderValidationError(message)
        raise AssetProviderUnavailableError(message)

    def _require_capability(self, oaio_capability: Any, name: str) -> Any:
        manager = self._require_manager()
        if not manager.hasCapability(oaio_capability):
            raise AssetProviderUnavailableError(
                f"OpenAssetIO manager {manager.identifier()!r} does not support capability {name!r}"
            )
        return manager

    def health(self) -> AssetProviderHealth:
        if not is_openassetio_available():
            return AssetProviderHealth(
                status=AssetProviderStatus.DISABLED,
                provider="openassetio",
                capabilities=(),
                detail="Optional 'openassetio' package is not installed; install it in an isolated extension env.",
                probe_results={"sdk": "missing"},
            )
        if self._manager is None:
            return AssetProviderHealth(
                status=AssetProviderStatus.DEGRADED,
                provider="openassetio",
                capabilities=(),
                detail="SDK is present; configure a manager plugin instance to enable operations.",
                probe_results={"sdk": "present", "manager": self._manager_identifier or "unconfigured"},
            )

        from openassetio.hostApi import Manager

        cap_enum = Manager.Capability
        caps: list[AssetProviderCapability] = []
        probes: dict[str, str] = {"sdk": "present", "manager": str(self._manager.identifier())}
        has_resolution = bool(self._manager.hasCapability(cap_enum.kResolution))
        has_publishing = bool(self._manager.hasCapability(cap_enum.kPublishing))
        if has_resolution:
            caps.append(AssetProviderCapability.READ)
            probes["read"] = "pass"
        else:
            probes["read"] = "unsupported"
        if self._manager.hasCapability(cap_enum.kRelationshipQueries):
            caps.append(AssetProviderCapability.RELATIONSHIP)
            probes["relationship"] = "pass"
        else:
            probes["relationship"] = "unsupported"
        if has_publishing and has_resolution:
            caps.append(AssetProviderCapability.PUBLISH)
            probes["publish"] = "pass"
        elif has_publishing:
            probes["publish"] = "requires_resolution"
        else:
            probes["publish"] = "unsupported"

        status = AssetProviderStatus.READY if caps else AssetProviderStatus.DEGRADED
        return AssetProviderHealth(
            status=status,
            provider="openassetio",
            capabilities=tuple(caps),
            detail=None if caps else "Bound OpenAssetIO manager declares no supported capabilities.",
            probe_results=probes,
        )

    def resolve(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> ResolvedAsset:
        self._require_manager()
        from openassetio.access import ResolveAccess
        from openassetio.hostApi import Manager

        manager = self._require_capability(Manager.Capability.kResolution, ASSET_PERMISSION_READ)
        scope.require_matches(ref.project_id, ref.account_id, now_unix_secs=self._now_fn())
        entity_ref = manager.createEntityReference(ref.reference)
        context = self._build_context(scope, version=version, task_lock=task_lock)

        resolved_data: list[Any] = []
        errors: list[Any] = []
        manager.resolve(
            [entity_ref],
            {OPENASSETIO_TRAIT_ASSET},
            ResolveAccess.kRead,
            context,
            lambda _idx, data: resolved_data.append(data),
            lambda _idx, err: errors.append(err),
        )
        if errors:
            self._raise_batch_error(errors[0])
        if not resolved_data:
            raise AssetProviderUnavailableError("OpenAssetIO manager returned no resolved data")

        data = resolved_data[0]
        return ResolvedAsset(
            reference=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "reference")),
            project_id=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "project_id")),
            account_id=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "account_id")),
            exact_version=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "exact_version")),
            digest=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "digest")),
            size_bytes=int(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "size_bytes")),
            format=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "format")),
            mime=str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "mime")),
            file_ref=json.loads(str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "file_ref_json"))),
            metadata=json.loads(str(data.getTraitProperty(OPENASSETIO_TRAIT_ASSET, "metadata_json"))),
        )

    def query_relationships(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> tuple[AssetRelationship, ...]:
        self._require_manager()
        from openassetio.access import RelationsAccess
        from openassetio.hostApi import Manager
        from openassetio.trait import TraitsData

        manager = self._require_capability(
            Manager.Capability.kRelationshipQueries,
            ASSET_PERMISSION_RELATIONSHIP,
        )
        scope.require_matches(ref.project_id, ref.account_id, now_unix_secs=self._now_fn())
        entity_ref = manager.createEntityReference(ref.reference)
        context = self._build_context(scope, version=version, task_lock=task_lock)
        rel_query = TraitsData()
        rel_query.addTrait(OPENASSETIO_TRAIT_RELATIONSHIP)

        pagers: list[Any] = []
        errors: list[Any] = []
        manager.getWithRelationship(
            [entity_ref],
            rel_query,
            100,
            RelationsAccess.kRead,
            context,
            lambda _idx, pager: pagers.append(pager),
            lambda _idx, err: errors.append(err),
            {OPENASSETIO_TRAIT_ASSET},
        )
        if errors:
            self._raise_batch_error(errors[0])

        edges: list[AssetRelationship] = []
        for pager in pagers:
            while True:
                for target_ref in pager.get():
                    parts = urlsplit(target_ref.toString())
                    query_items = parse_qsl(parts.query, keep_blank_values=True)
                    params = dict(query_items)
                    kept_query = [(k, v) for k, v in query_items if k not in ("version", "relation_type", "digest")]
                    base_target = urlunsplit(
                        (parts.scheme, parts.netloc, parts.path, urlencode(kept_query), parts.fragment)
                    )
                    edges.append(
                        AssetRelationship(
                            source_reference=ref.reference,
                            target_reference=base_target,
                            relation_type=params.get("relation_type", "related"),
                            exact_version=params["version"],
                            digest=params["digest"],
                        )
                    )
                if not pager.hasNext():
                    break
                pager.next()
        return tuple(edges)

    @staticmethod
    def _build_publish_traits(request: AssetCandidatePublishRequest) -> Any:
        from openassetio.trait import TraitsData

        traits = TraitsData()
        traits.addTrait(OPENASSETIO_TRAIT_PUBLISH)
        traits.setTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "source_path", str(request.source_path))
        traits.setTraitProperty(
            OPENASSETIO_TRAIT_PUBLISH,
            "expected_head_revision",
            int(request.expected_head_revision),
        )
        traits.setTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "format", request.format)
        traits.setTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "mime", request.mime)
        traits.setTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "idempotency_key", request.idempotency_key)
        traits.setTraitProperty(
            OPENASSETIO_TRAIT_PUBLISH,
            "metadata_json",
            json.dumps(dict(request.metadata), sort_keys=True),
        )
        return traits

    def preflight_publish(self, request: AssetCandidatePublishRequest) -> AssetPreflightResult:
        self._require_manager()
        from openassetio.access import PublishingAccess
        from openassetio.hostApi import Manager

        manager = self._require_capability(Manager.Capability.kPublishing, ASSET_PERMISSION_PUBLISH)
        request.scope.require_matches(request.ref.project_id, request.ref.account_id, now_unix_secs=self._now_fn())
        entity_ref = manager.createEntityReference(request.ref.reference)
        context = self._build_context(request.scope)
        traits = self._build_publish_traits(request)
        source_path = Path(request.source_path).resolve(strict=True)
        if not source_path.is_file():
            raise AssetSyncValidationError(f"source_path must reference a regular file: {source_path}")
        digest = f"sha256:{_sha256_file(source_path)}"

        successes: list[Any] = []
        errors: list[Any] = []
        manager.preflight(
            [entity_ref],
            [traits],
            PublishingAccess.kWrite,
            context,
            lambda _idx, ref: successes.append(ref),
            lambda _idx, err: errors.append(err),
        )
        if errors:
            from openassetio.errors import BatchElementError

            err = errors[0]
            if err.code == BatchElementError.ErrorCode.kInvalidPreflightHint:
                reason = str(err.message)
                observed = _parse_observed_head_revision(reason)
                if observed is None and self._receipt_store is not None:
                    observed = self._receipt_store.preflight_publish(request).observed_head_revision
                if observed is None:
                    observed = request.expected_head_revision
                return AssetPreflightResult(
                    ok=False,
                    reference=request.ref.reference,
                    project_id=request.ref.project_id,
                    account_id=request.ref.account_id,
                    expected_head_revision=request.expected_head_revision,
                    observed_head_revision=observed,
                    digest=digest,
                    reason=reason,
                )
            self._raise_batch_error(err)

        return AssetPreflightResult(
            ok=True,
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            expected_head_revision=request.expected_head_revision,
            observed_head_revision=request.expected_head_revision,
            digest=digest,
            reason=None,
        )

    def publish_candidate(self, request: AssetCandidatePublishRequest) -> AssetPublishReceipt:
        self._require_manager()
        from openassetio.access import PublishingAccess
        from openassetio.hostApi import Manager

        manager = self._require_capability(Manager.Capability.kPublishing, ASSET_PERMISSION_PUBLISH)
        # publish_candidate verifies the registered candidate via resolve(), so require both up front.
        self._require_capability(Manager.Capability.kResolution, ASSET_PERMISSION_READ)
        request.scope.require_matches(request.ref.project_id, request.ref.account_id, now_unix_secs=self._now_fn())
        entity_ref = manager.createEntityReference(request.ref.reference)
        context = self._build_context(request.scope)
        traits = self._build_publish_traits(request)

        # Check persisted receipt existence before register to detect cross-process idempotent reuse.
        idem_key = (request.ref.project_id, request.ref.account_id, request.idempotency_key)
        existed_before = idem_key in self._seen_idempotency_keys
        if self._receipt_store is not None and not existed_before:
            prior = self._receipt_store.lookup_receipt_by_idempotency_key(*idem_key)
            if prior is not None:
                existed_before = True

        registered: list[Any] = []
        errors: list[Any] = []
        manager.register(
            [entity_ref],
            [traits],
            PublishingAccess.kWrite,
            context,
            lambda _idx, ref: registered.append(ref),
            lambda _idx, err: errors.append(err),
        )
        if errors:
            self._raise_batch_error(errors[0])
        if not registered:
            raise AssetProviderUnavailableError("OpenAssetIO manager returned no registered entity reference")

        self._seen_idempotency_keys.add(idem_key)
        candidate_uri = registered[0].toString()
        params = dict(parse_qsl(urlsplit(candidate_uri).query, keep_blank_values=False))
        exact_version = params.get("version")
        if not exact_version:
            raise AssetProviderUnavailableError("OpenAssetIO manager did not return an immutable candidate version")

        # Read back the exact registered candidate reference through the official SDK.
        read_scope = AssetAccessScope(
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            permissions=frozenset({ASSET_PERMISSION_READ}),
            expires_unix_secs=request.scope.expires_unix_secs,
            revoked=request.scope.revoked,
        )
        readback_ref = AssetReference(
            candidate_uri,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
        )
        resolved = self.resolve(readback_ref, read_scope, version=exact_version)
        if resolved.exact_version != exact_version:
            raise AssetProviderUnavailableError(
                f"OpenAssetIO readback version mismatch: expected {exact_version!r}, got {resolved.exact_version!r}"
            )
        if resolved.project_id != request.ref.project_id or resolved.account_id != request.ref.account_id:
            raise AssetProviderUnavailableError("OpenAssetIO readback scope mismatch for registered candidate")

        if self._receipt_store is not None:
            stored_receipt = self._receipt_store.lookup_receipt_by_idempotency_key(*idem_key)
            if stored_receipt is not None:
                return AssetPublishReceipt(
                    reference=stored_receipt.reference,
                    project_id=stored_receipt.project_id,
                    account_id=stored_receipt.account_id,
                    candidate_revision=stored_receipt.candidate_revision,
                    base_revision=stored_receipt.base_revision,
                    digest=resolved.digest,
                    size_bytes=resolved.size_bytes,
                    format=resolved.format,
                    mime=resolved.mime,
                    file_ref=_snapshot_portable_value(resolved.file_ref),
                    status="candidate",
                    preflight_passed=stored_receipt.preflight_passed,
                    idempotency_key=stored_receipt.idempotency_key,
                    reused=existed_before,
                    created_at=stored_receipt.created_at,
                    metadata=_snapshot_portable_value(stored_receipt.metadata),
                )

        candidate_rev = _parse_candidate_revision(resolved.exact_version)
        return AssetPublishReceipt(
            reference=resolved.reference,
            project_id=resolved.project_id,
            account_id=resolved.account_id,
            candidate_revision=candidate_rev,
            base_revision=request.expected_head_revision or None,
            digest=resolved.digest,
            size_bytes=resolved.size_bytes,
            format=resolved.format,
            mime=resolved.mime,
            file_ref=_snapshot_portable_value(resolved.file_ref),
            status="candidate",
            preflight_passed=True,
            idempotency_key=request.idempotency_key,
            reused=existed_before,
            metadata=_snapshot_portable_value(request.metadata),
        )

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
