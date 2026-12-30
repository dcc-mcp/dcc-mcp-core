"""Optional OpenAssetIO 1.x manager plugin backed by a disposable local store.

Core never imports ``openassetio`` at module load time or declares it as a
mandatory dependency.  All OpenAssetIO SDK imports happen lazily inside factory
functions so Python 3.7+ legacy DCC hosts continue to import this module
without installing ``openassetio``.
"""

from __future__ import annotations

from contextlib import contextmanager
from contextlib import suppress
import json
import os
from pathlib import Path
import threading
from typing import Any
from typing import Callable
from typing import Iterator
from typing import Mapping
from urllib.parse import parse_qsl
from urllib.parse import urlencode
from urllib.parse import urlsplit
from urllib.parse import urlunsplit

from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.asset_sync import AssetSyncRevision
from dcc_mcp_core.asset_sync import AssetSyncValidationError
from dcc_mcp_core.asset_sync import _exclusive_file_lock
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_READ
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAccessScope
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAuthorizationError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetCandidatePublishRequest
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPermissionDeniedError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderUnavailableError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetProviderValidationError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetPublishReceipt
from dcc_mcp_core.runtime.asset_provider.contracts import AssetReference
from dcc_mcp_core.runtime.asset_provider.contracts import AssetRelationship
from dcc_mcp_core.runtime.asset_provider.contracts import AssetScopeDeniedError
from dcc_mcp_core.runtime.asset_provider.contracts import AssetTaskLock
from dcc_mcp_core.runtime.asset_provider.contracts import _sanitize_portable_metadata
from dcc_mcp_core.runtime.asset_provider.contracts import _snapshot_portable_value
from dcc_mcp_core.runtime.asset_provider.local_manager import LocalAssetManagerProvider
from dcc_mcp_core.runtime.asset_provider.local_manager import _StoredAssetVersion

OPENASSETIO_MANAGER_IDENTIFIER = "org.dcc_mcp.asset_provider.local_disposable"
OPENASSETIO_HOST_IDENTIFIER = "org.dcc_mcp.asset_provider.host"
OPENASSETIO_ENTITY_SCHEMES = ("openassetio://", "asset://")
OPENASSETIO_TRAIT_ASSET = "dcc_mcp_asset"
OPENASSETIO_TRAIT_RELATIONSHIP = "dcc_mcp_relationship"
OPENASSETIO_TRAIT_PUBLISH = "dcc_mcp_publish"
OPENASSETIO_TRAIT_RECEIPT = "dcc_mcp_publish_receipt"
OPENASSETIO_TRAIT_SCOPE = "dcc_mcp_scope"
OPENASSETIO_TRAIT_VERSION = "dcc_mcp_version"
OPENASSETIO_STATE_FILENAME = "_oaio_disposable_state.json"
OPENASSETIO_LOCK_FILENAME = "_oaio_disposable_state.lock"

_OPENASSETIO_SUPPORTED_PYTHON = ">=3.10"
_OPENASSETIO_TESTED_VERSION = "1.0.2"
_STATE_SCHEMA_VERSION = 1


def _split_entity_ref(entity_ref_str: str) -> tuple[str, str | None]:
    """Split an entity URI into ``(base_uri, version_query)``."""
    parts = urlsplit(entity_ref_str)
    query_items = parse_qsl(parts.query, keep_blank_values=False)
    version: str | None = None
    kept: list[tuple[str, str]] = []
    for key, value in query_items:
        if key == "version" and version is None:
            version = value
        else:
            kept.append((key, value))
    base_uri = urlunsplit((parts.scheme, parts.netloc, parts.path, urlencode(kept), parts.fragment))
    return base_uri, version


def _with_version_query(base_uri: str, exact_version: str) -> str:
    """Attach an immutable ``version=<exact_version>`` query parameter."""
    parts = urlsplit(base_uri)
    kept = [(k, v) for k, v in parse_qsl(parts.query, keep_blank_values=False) if k != "version"]
    kept.append(("version", exact_version))
    return urlunsplit((parts.scheme, parts.netloc, parts.path, urlencode(kept), parts.fragment))


def _is_valid_entity_ref_string(value: str) -> bool:
    if not isinstance(value, str):
        return False
    stripped = value.strip()
    if not stripped or " " in stripped or "\0" in stripped:
        return False
    lowered = stripped.lower()
    if lowered.startswith("file://") or stripped.startswith(("/", "\\\\")):
        return False
    return any(lowered.startswith(scheme) for scheme in OPENASSETIO_ENTITY_SCHEMES)


@contextmanager
def _file_lock(lock_path: Path, timeout_secs: float = 10.0) -> Iterator[None]:
    """Hold an OS-backed cross-process advisory lock that releases on process exit."""
    with _exclusive_file_lock(lock_path, timeout_seconds=timeout_secs):
        yield


def _serialize_revision(revision: AssetSyncRevision) -> dict[str, Any]:
    return {
        "channel_id": revision.channel_id,
        "asset_id": revision.asset_id,
        "revision": revision.revision,
        "digest": revision.digest,
        "size_bytes": revision.size_bytes,
        "format": revision.format,
        "mime": revision.mime,
        "file_ref": _snapshot_portable_value(revision.file_ref),
        "created_at": revision.created_at,
        "metadata": _snapshot_portable_value(revision.metadata),
    }


def _deserialize_revision(payload: Mapping[str, Any]) -> AssetSyncRevision:
    return AssetSyncRevision(
        channel_id=str(payload["channel_id"]),
        asset_id=str(payload["asset_id"]),
        revision=int(payload["revision"]),
        digest=str(payload["digest"]),
        size_bytes=int(payload["size_bytes"]),
        format=str(payload["format"]),
        mime=str(payload["mime"]),
        file_ref=_snapshot_portable_value(payload["file_ref"]),
        created_at=str(payload["created_at"]),
        metadata=_snapshot_portable_value(payload.get("metadata") or {}),
    )


class PersistentDisposableAssetManager(LocalAssetManagerProvider):
    """Cross-process disposable manager backed by ``FileAssetSyncStore`` and a JSON index.

    No external database or scheduler is introduced.  State is persisted in a
    single atomic JSON file inside ``store_root`` so independent SDK processes
    observe consistent immutable versions, relationships, candidate revisions,
    and idempotency receipts.
    """

    def __init__(
        self,
        store_root: str | Path,
        *,
        provider_name: str = "local-disposable-oaio-manager",
        now_fn: Callable[[], float] | None = None,
        backend_error: str | None = None,
    ) -> None:
        self._store_root = Path(store_root)
        self._state_path = self._store_root / OPENASSETIO_STATE_FILENAME
        self._lock_path = self._store_root / OPENASSETIO_LOCK_FILENAME
        self._thread_lock = threading.RLock()
        self._lock_depth = 0
        super().__init__(
            self._store_root,
            provider_name=provider_name,
            now_fn=now_fn,
            backend_error=backend_error,
        )
        with self._state_lock():
            self._reload_state()

    @contextmanager
    def _state_lock(self) -> Iterator[None]:
        """Thread-safe, re-entrant wrapper over the OS-backed cross-process lock."""
        with self._thread_lock:
            if self._lock_depth > 0:
                self._lock_depth += 1
                try:
                    yield
                finally:
                    self._lock_depth -= 1
                return
            with _file_lock(self._lock_path):
                self._lock_depth = 1
                try:
                    yield
                finally:
                    self._lock_depth = 0

    @staticmethod
    def _key_to_str(key: tuple[str, ...]) -> str:
        return json.dumps(list(key), separators=(",", ":"))

    @staticmethod
    def _str_to_key(raw: str) -> tuple[str, ...]:
        return tuple(str(part) for part in json.loads(raw))

    def _reload_state(self) -> None:
        if not self._state_path.is_file():
            return
        data = json.loads(self._state_path.read_text(encoding="utf-8"))
        if int(data.get("schema_version", 0)) != _STATE_SCHEMA_VERSION:
            raise AssetProviderValidationError("unsupported disposable manager state schema version")

        versions: dict[tuple[str, str, str], dict[str, _StoredAssetVersion]] = {}
        for raw_key, version_map in (data.get("versions") or {}).items():
            key = self._str_to_key(raw_key)
            if len(key) != 3:
                continue
            key3 = (key[0], key[1], key[2])
            bucket: dict[str, _StoredAssetVersion] = {}
            for ver_name, entry in version_map.items():
                bucket[str(ver_name)] = _StoredAssetVersion(
                    reference=str(entry["reference"]),
                    project_id=str(entry["project_id"]),
                    account_id=str(entry["account_id"]),
                    asset_id=str(entry["asset_id"]),
                    exact_version=str(entry["exact_version"]),
                    revision=_deserialize_revision(entry["revision"]),
                    format=str(entry["format"]),
                    mime=str(entry["mime"]),
                    file_ref=_snapshot_portable_value(entry["file_ref"]),
                    metadata=_snapshot_portable_value(entry.get("metadata") or {}),
                )
            versions[key3] = bucket

        latest: dict[tuple[str, str, str], str] = {}
        for raw_key, ver_name in (data.get("latest") or {}).items():
            key = self._str_to_key(raw_key)
            if len(key) == 3:
                latest[(key[0], key[1], key[2])] = str(ver_name)

        candidate_revisions: dict[tuple[str, str, str], int] = {}
        for raw_key, rev_num in (data.get("candidate_revisions") or {}).items():
            key = self._str_to_key(raw_key)
            if len(key) == 3:
                candidate_revisions[(key[0], key[1], key[2])] = int(rev_num)

        relationships: dict[tuple[str, str, str, str], list[AssetRelationship]] = {}
        for raw_key, edges in (data.get("relationships") or {}).items():
            key = self._str_to_key(raw_key)
            if len(key) == 4:
                relationships[(key[0], key[1], key[2], key[3])] = [
                    AssetRelationship(
                        source_reference=str(edge["source_reference"]),
                        target_reference=str(edge["target_reference"]),
                        relation_type=str(edge["relation_type"]),
                        exact_version=str(edge["exact_version"]),
                        digest=str(edge["digest"]),
                    )
                    for edge in edges
                ]

        idempotency: dict[
            tuple[str, str, str],
            tuple[tuple[str, str, int, str, str, str], AssetPublishReceipt],
        ] = {}
        for raw_key, entry in (data.get("idempotency") or {}).items():
            key = self._str_to_key(raw_key)
            if len(key) != 3:
                continue
            fp = entry["fingerprint"]
            fingerprint = (str(fp[0]), str(fp[1]), int(fp[2]), str(fp[3]), str(fp[4]), str(fp[5]))
            receipt_data = entry["receipt"]
            receipt = AssetPublishReceipt(
                reference=str(receipt_data["reference"]),
                project_id=str(receipt_data["project_id"]),
                account_id=str(receipt_data["account_id"]),
                candidate_revision=int(receipt_data["candidate_revision"]),
                base_revision=receipt_data["base_revision"],
                digest=str(receipt_data["digest"]),
                size_bytes=int(receipt_data["size_bytes"]),
                format=str(receipt_data["format"]),
                mime=str(receipt_data["mime"]),
                file_ref=_snapshot_portable_value(receipt_data["file_ref"]),
                status=str(receipt_data["status"]),
                preflight_passed=bool(receipt_data["preflight_passed"]),
                idempotency_key=str(receipt_data["idempotency_key"]),
                reused=bool(receipt_data.get("reused", False)),
                created_at=str(receipt_data["created_at"]),
                metadata=_snapshot_portable_value(receipt_data.get("metadata") or {}),
            )
            idempotency[(key[0], key[1], key[2])] = (fingerprint, receipt)

        self._versions = versions
        self._latest = latest
        self._candidate_revisions = candidate_revisions
        self._relationships = relationships
        self._idempotency = idempotency

    def _save_state(self) -> None:
        self._state_path.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "schema_version": _STATE_SCHEMA_VERSION,
            "versions": {
                self._key_to_str(key): {
                    ver_name: {
                        "reference": stored.reference,
                        "project_id": stored.project_id,
                        "account_id": stored.account_id,
                        "asset_id": stored.asset_id,
                        "exact_version": stored.exact_version,
                        "revision": _serialize_revision(stored.revision),
                        "format": stored.format,
                        "mime": stored.mime,
                        "file_ref": _snapshot_portable_value(stored.file_ref),
                        "metadata": _snapshot_portable_value(stored.metadata),
                    }
                    for ver_name, stored in version_map.items()
                }
                for key, version_map in self._versions.items()
            },
            "latest": {self._key_to_str(key): ver_name for key, ver_name in self._latest.items()},
            "candidate_revisions": {
                self._key_to_str(key): rev_num for key, rev_num in self._candidate_revisions.items()
            },
            "relationships": {
                self._key_to_str(key): [edge.to_dict() for edge in edges] for key, edges in self._relationships.items()
            },
            "idempotency": {
                self._key_to_str(key): {
                    "fingerprint": list(fingerprint),
                    "receipt": receipt.to_dict(),
                }
                for key, (fingerprint, receipt) in self._idempotency.items()
            },
        }
        tmp_path = self._state_path.with_suffix(f".tmp-{os.getpid()}-{threading.get_ident()}")
        try:
            tmp_path.write_text(json.dumps(payload, indent=2, sort_keys=True), encoding="utf-8")
            tmp_path.replace(self._state_path)
        except BaseException:
            with suppress(OSError):
                tmp_path.unlink()
            raise

    def register_version(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            result = super().register_version(*args, **kwargs)
            self._save_state()
            return result

    def add_relationship(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            result = super().add_relationship(*args, **kwargs)
            self._save_state()
            return result

    def resolve(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            return super().resolve(*args, **kwargs)

    def query_relationships(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            return super().query_relationships(*args, **kwargs)

    def preflight_publish(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            return super().preflight_publish(*args, **kwargs)

    def publish_candidate(self, *args: Any, **kwargs: Any) -> Any:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            result = super().publish_candidate(*args, **kwargs)
            self._save_state()
            return result

    def materialize(self, *args: Any, **kwargs: Any) -> Path:
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            return super().materialize(*args, **kwargs)

    def lookup_receipt_by_idempotency_key(
        self,
        project_id: str,
        account_id: str,
        idempotency_key: str,
    ) -> AssetPublishReceipt | None:
        """Read back a stored candidate receipt by scope and idempotency key."""
        with self._state_lock():
            if self._lock_depth == 1:
                self._reload_state()
            entry = self._idempotency.get((project_id, account_id, idempotency_key))
            if entry is None:
                return None
            return entry[1]


def _extract_scope_and_options(
    locale: Any,
) -> tuple[AssetAccessScope, str | None, AssetTaskLock | None]:
    """Extract validated ``AssetAccessScope`` and resolution hints from OpenAssetIO ``context.locale``."""
    if locale is None or not locale.hasTrait(OPENASSETIO_TRAIT_SCOPE):
        raise AssetScopeDeniedError("OpenAssetIO context.locale is missing required scope trait")

    raw_keys = list(locale.traitPropertyKeys(OPENASSETIO_TRAIT_SCOPE))
    raw_map: dict[str, Any] = {str(k): locale.getTraitProperty(OPENASSETIO_TRAIT_SCOPE, k) for k in raw_keys}
    # Reject raw credentials or local paths placed in context.locale.
    _sanitize_portable_metadata(raw_map, "context.locale")

    project_id = str(raw_map.get("project_id", ""))
    account_id = str(raw_map.get("account_id", ""))
    perms_raw = str(raw_map.get("permissions", ASSET_PERMISSION_READ))
    permissions = frozenset(p.strip() for p in perms_raw.split(",") if p.strip())
    expires_raw = raw_map.get("expires_unix_secs")
    expires_unix_secs = float(expires_raw) if expires_raw not in (None, "") else None
    revoked = bool(raw_map.get("revoked", False))

    scope = AssetAccessScope(
        project_id=project_id,
        account_id=account_id,
        permissions=permissions,
        expires_unix_secs=expires_unix_secs,
        revoked=revoked,
    )

    version_hint: str | None = None
    task_lock: AssetTaskLock | None = None
    if locale.hasTrait(OPENASSETIO_TRAIT_VERSION):
        raw_ver = locale.getTraitProperty(OPENASSETIO_TRAIT_VERSION, "exact_version")
        if raw_ver is not None and str(raw_ver).strip():
            version_hint = str(raw_ver).strip()
        raw_lock = locale.getTraitProperty(OPENASSETIO_TRAIT_VERSION, "task_lock_json")
        if raw_lock is not None and str(raw_lock).strip():
            lock_data = json.loads(str(raw_lock))
            task_lock = AssetTaskLock(
                task_id=str(lock_data["task_id"]),
                reference=str(lock_data["reference"]),
                project_id=str(lock_data["project_id"]),
                account_id=str(lock_data["account_id"]),
                exact_version=str(lock_data["exact_version"]),
                digest=str(lock_data["digest"]),
            )
    return scope, version_hint, task_lock


def _require_openassetio() -> Any:
    try:
        import openassetio
    except ImportError as exc:
        raise AssetProviderUnavailableError(
            "Optional dependency 'openassetio' is not installed. "
            f"Install 'dcc-mcp-core[openassetio]' (Python {_OPENASSETIO_SUPPORTED_PYTHON}) "
            "in an isolated environment without modifying Core."
        ) from exc
    return openassetio


def make_disposable_manager_plugin(
    store_root: str | Path | None = None,
    *,
    read_only: bool = False,
    now_fn: Callable[[], float] | None = None,
) -> Any:
    """Create an official OpenAssetIO ``ManagerInterface`` backed by the disposable store."""
    _require_openassetio()
    from openassetio.errors import BatchElementError
    from openassetio.managerApi import EntityReferencePagerInterface
    from openassetio.managerApi import ManagerInterface
    from openassetio.trait import TraitsData

    ErrorCode = BatchElementError.ErrorCode
    Capability = ManagerInterface.Capability

    def _map_error(exc: Exception) -> Any:
        if isinstance(exc, AssetAuthorizationError):
            return BatchElementError(ErrorCode.kAuthError, str(exc))
        if isinstance(exc, (AssetScopeDeniedError, AssetPermissionDeniedError)):
            return BatchElementError(ErrorCode.kEntityAccessError, str(exc))
        if isinstance(exc, AssetSyncConflictError):
            return BatchElementError(ErrorCode.kInvalidPreflightHint, str(exc))
        if isinstance(exc, (AssetProviderValidationError, AssetSyncValidationError)):
            return BatchElementError(ErrorCode.kInvalidEntityReference, str(exc))
        if isinstance(exc, FileNotFoundError):
            return BatchElementError(ErrorCode.kEntityResolutionError, str(exc))
        return BatchElementError(ErrorCode.kUnknown, str(exc))

    class _StaticPager(EntityReferencePagerInterface):
        def __init__(self, refs: list[Any], page_size: int) -> None:
            EntityReferencePagerInterface.__init__(self)
            self._refs = list(refs)
            self._page_size = max(1, int(page_size))
            self._offset = 0

        def hasNext(self, hostSession: Any = None) -> bool:
            return self._offset + self._page_size < len(self._refs)

        def get(self, hostSession: Any = None) -> list[Any]:
            return self._refs[self._offset : self._offset + self._page_size]

        def next(self, hostSession: Any = None) -> None:
            self._offset += self._page_size

        def close(self, hostSession: Any = None) -> None:
            self._refs = []

    class _DisposableManagerPlugin(ManagerInterface):
        def __init__(self) -> None:
            ManagerInterface.__init__(self)
            self._store_root: str | None = str(store_root) if store_root is not None else None
            self._read_only = bool(read_only)
            self._provider: PersistentDisposableAssetManager | None = None
            if self._store_root is not None:
                self._provider = PersistentDisposableAssetManager(self._store_root, now_fn=now_fn)

        def identifier(self) -> str:
            return OPENASSETIO_MANAGER_IDENTIFIER

        def displayName(self) -> str:
            return "DCC-MCP Disposable OpenAssetIO Manager"

        def info(self) -> dict[str, Any]:
            return {
                "sdk_tested_version": _OPENASSETIO_TESTED_VERSION,
                "supported_python": _OPENASSETIO_SUPPORTED_PYTHON,
                "read_only": self._read_only,
                "disposable": True,
            }

        def settings(self) -> dict[str, Any]:
            return {"read_only": self._read_only}

        def initialize(self, managerSettings: dict[str, Any], hostSession: Any) -> None:
            if "read_only" in managerSettings:
                self._read_only = bool(managerSettings["read_only"])
            if managerSettings.get("store_root"):
                self._store_root = str(managerSettings["store_root"])
            if self._store_root is None:
                raise ValueError("store_root manager setting is required for disposable OpenAssetIO manager")
            if self._provider is None or Path(self._store_root) != self._provider._store_root:
                self._provider = PersistentDisposableAssetManager(self._store_root, now_fn=now_fn)

        def hasCapability(self, capability: Any) -> bool:
            supported = {
                Capability.kEntityReferenceIdentification,
                Capability.kManagementPolicyQueries,
                Capability.kEntityTraitIntrospection,
                Capability.kResolution,
                Capability.kRelationshipQueries,
            }
            if not self._read_only:
                supported.add(Capability.kPublishing)
            return capability in supported

        def isEntityReferenceString(self, someString: str, hostSession: Any) -> bool:
            return _is_valid_entity_ref_string(someString)

        def entityTraits(
            self,
            entityReferences: list[Any],
            entityTraitsAccess: Any,
            context: Any,
            hostSession: Any,
            successCallback: Callable[[int, set[str]], None],
            errorCallback: Callable[[int, Any], None],
        ) -> None:
            for idx, entity_ref in enumerate(entityReferences):
                if not _is_valid_entity_ref_string(entity_ref.toString()):
                    errorCallback(idx, BatchElementError(ErrorCode.kMalformedEntityReference, "invalid entity URI"))
                else:
                    successCallback(idx, {OPENASSETIO_TRAIT_ASSET})

        def managementPolicy(
            self,
            traitSets: list[set[str]],
            policyAccess: Any,
            context: Any,
            hostSession: Any,
        ) -> list[Any]:
            from openassetio.access import PolicyAccess

            results: list[Any] = []
            for _trait_set in traitSets:
                policy = TraitsData()
                if policyAccess == PolicyAccess.kWrite and self._read_only:
                    results.append(policy)
                    continue
                policy.addTrait("openassetio-mediacreation:managementPolicy.Managed")
                if policyAccess == PolicyAccess.kRead:
                    policy.addTrait(OPENASSETIO_TRAIT_ASSET)
                elif policyAccess == PolicyAccess.kWrite:
                    policy.addTrait(OPENASSETIO_TRAIT_PUBLISH)
                results.append(policy)
            return results

        def _require_provider(self) -> PersistentDisposableAssetManager:
            if self._provider is None:
                raise AssetProviderUnavailableError("disposable OpenAssetIO manager is not initialized")
            return self._provider

        def resolve(
            self,
            entityReferences: list[Any],
            traitSet: set[str],
            resolveAccess: Any,
            context: Any,
            hostSession: Any,
            successCallback: Callable[[int, Any], None],
            errorCallback: Callable[[int, Any], None],
        ) -> None:
            provider = self._require_provider()
            try:
                scope, version_hint, task_lock = _extract_scope_and_options(context.locale)
            except Exception as exc:
                mapped = _map_error(exc)
                for idx in range(len(entityReferences)):
                    errorCallback(idx, mapped)
                return

            for idx, entity_ref in enumerate(entityReferences):
                try:
                    raw_ref = entity_ref.toString()
                    base_uri, uri_version = _split_entity_ref(raw_ref)
                    ref = AssetReference(base_uri, project_id=scope.project_id, account_id=scope.account_id)
                    selected_version = uri_version or version_hint
                    resolved = provider.resolve(ref, scope, version=selected_version, task_lock=task_lock)
                    data = TraitsData()
                    data.addTrait(OPENASSETIO_TRAIT_ASSET)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "reference", resolved.reference)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "project_id", resolved.project_id)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "account_id", resolved.account_id)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "exact_version", resolved.exact_version)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "digest", resolved.digest)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "size_bytes", int(resolved.size_bytes))
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "format", resolved.format)
                    data.setTraitProperty(OPENASSETIO_TRAIT_ASSET, "mime", resolved.mime)
                    data.setTraitProperty(
                        OPENASSETIO_TRAIT_ASSET,
                        "file_ref_json",
                        json.dumps(dict(resolved.file_ref), sort_keys=True),
                    )
                    data.setTraitProperty(
                        OPENASSETIO_TRAIT_ASSET,
                        "metadata_json",
                        json.dumps(dict(resolved.metadata), sort_keys=True),
                    )
                    successCallback(idx, data)
                except Exception as exc:
                    errorCallback(idx, _map_error(exc))

        def getWithRelationship(
            self,
            entityReferences: list[Any],
            relationshipTraitsData: Any,
            resultTraitSet: set[str],
            pageSize: int,
            relationsAccess: Any,
            context: Any,
            hostSession: Any,
            successCallback: Callable[[int, Any], None],
            errorCallback: Callable[[int, Any], None],
        ) -> None:
            provider = self._require_provider()
            try:
                scope, version_hint, task_lock = _extract_scope_and_options(context.locale)
            except Exception as exc:
                mapped = _map_error(exc)
                for idx in range(len(entityReferences)):
                    errorCallback(idx, mapped)
                return

            relation_filter: str | None = None
            if relationshipTraitsData is not None and relationshipTraitsData.hasTrait(OPENASSETIO_TRAIT_RELATIONSHIP):
                raw_type = relationshipTraitsData.getTraitProperty(OPENASSETIO_TRAIT_RELATIONSHIP, "relation_type")
                if raw_type is not None and str(raw_type).strip():
                    relation_filter = str(raw_type).strip()

            for idx, entity_ref in enumerate(entityReferences):
                try:
                    raw_ref = entity_ref.toString()
                    base_uri, uri_version = _split_entity_ref(raw_ref)
                    ref = AssetReference(base_uri, project_id=scope.project_id, account_id=scope.account_id)
                    selected_version = uri_version or version_hint
                    edges = provider.query_relationships(ref, scope, version=selected_version, task_lock=task_lock)
                    target_refs: list[Any] = []
                    for edge in edges:
                        if relation_filter and edge.relation_type != relation_filter:
                            continue
                        parts = urlsplit(edge.target_reference)
                        kept_query = [
                            (k, v)
                            for k, v in parse_qsl(parts.query, keep_blank_values=True)
                            if k not in ("version", "relation_type", "digest")
                        ]
                        kept_query.extend(
                            [
                                ("version", edge.exact_version),
                                ("relation_type", edge.relation_type),
                                ("digest", edge.digest),
                            ]
                        )
                        target_uri = urlunsplit(
                            (parts.scheme, parts.netloc, parts.path, urlencode(kept_query), parts.fragment)
                        )
                        target_refs.append(self._createEntityReference(target_uri))
                    successCallback(idx, _StaticPager(target_refs, pageSize))
                except Exception as exc:
                    errorCallback(idx, _map_error(exc))

        def _build_publish_request(
            self,
            entity_ref: Any,
            traits_data: Any,
            scope: AssetAccessScope,
        ) -> AssetCandidatePublishRequest:
            base_uri, _ = _split_entity_ref(entity_ref.toString())
            ref = AssetReference(base_uri, project_id=scope.project_id, account_id=scope.account_id)
            if traits_data is None or not traits_data.hasTrait(OPENASSETIO_TRAIT_PUBLISH):
                raise AssetProviderValidationError("missing dcc_mcp_publish trait on OpenAssetIO publish call")
            source_path = str(traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "source_path"))
            expected_head = int(traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "expected_head_revision"))
            fmt = str(traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "format"))
            mime = str(traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "mime"))
            idempotency_key = str(traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "idempotency_key"))
            meta_json = traits_data.getTraitProperty(OPENASSETIO_TRAIT_PUBLISH, "metadata_json")
            metadata = json.loads(str(meta_json)) if meta_json else {}
            return AssetCandidatePublishRequest(
                ref=ref,
                scope=scope,
                source_path=source_path,
                expected_head_revision=expected_head,
                format=fmt,
                mime=mime,
                idempotency_key=idempotency_key,
                metadata=metadata,
            )

        def preflight(
            self,
            targetEntityRefs: list[Any],
            traitsDatas: list[Any],
            publishingAccess: Any,
            context: Any,
            hostSession: Any,
            successCallback: Callable[[int, Any], None],
            errorCallback: Callable[[int, Any], None],
        ) -> None:
            if self._read_only:
                err = BatchElementError(ErrorCode.kEntityAccessError, "manager is read-only; publish is unsupported")
                for idx in range(len(targetEntityRefs)):
                    errorCallback(idx, err)
                return
            provider = self._require_provider()
            try:
                scope, _, _ = _extract_scope_and_options(context.locale)
            except Exception as exc:
                mapped = _map_error(exc)
                for idx in range(len(targetEntityRefs)):
                    errorCallback(idx, mapped)
                return

            for idx, entity_ref in enumerate(targetEntityRefs):
                try:
                    request = self._build_publish_request(entity_ref, traitsDatas[idx], scope)
                    result = provider.preflight_publish(request)
                    if not result.ok:
                        errorCallback(
                            idx,
                            BatchElementError(
                                ErrorCode.kInvalidPreflightHint,
                                result.reason or "candidate publish preflight failed",
                            ),
                        )
                    else:
                        successCallback(idx, entity_ref)
                except Exception as exc:
                    errorCallback(idx, _map_error(exc))

        def register(
            self,
            targetEntityRefs: list[Any],
            entityTraitsDatas: list[Any],
            publishingAccess: Any,
            context: Any,
            hostSession: Any,
            successCallback: Callable[[int, Any], None],
            errorCallback: Callable[[int, Any], None],
        ) -> None:
            if self._read_only:
                err = BatchElementError(ErrorCode.kEntityAccessError, "manager is read-only; publish is unsupported")
                for idx in range(len(targetEntityRefs)):
                    errorCallback(idx, err)
                return
            provider = self._require_provider()
            try:
                scope, _, _ = _extract_scope_and_options(context.locale)
            except Exception as exc:
                mapped = _map_error(exc)
                for idx in range(len(targetEntityRefs)):
                    errorCallback(idx, mapped)
                return

            for idx, entity_ref in enumerate(targetEntityRefs):
                try:
                    request = self._build_publish_request(entity_ref, entityTraitsDatas[idx], scope)
                    receipt = provider.publish_candidate(request)
                    candidate_uri = _with_version_query(
                        receipt.reference,
                        f"cand-r{receipt.candidate_revision}",
                    )
                    successCallback(idx, self._createEntityReference(candidate_uri))
                except Exception as exc:
                    errorCallback(idx, _map_error(exc))

    return _DisposableManagerPlugin()


def create_openassetio_manager(
    store_root: str | Path,
    *,
    read_only: bool = False,
    host_identifier: str = OPENASSETIO_HOST_IDENTIFIER,
    now_fn: Callable[[], float] | None = None,
) -> Any:
    """Instantiate and initialize an official OpenAssetIO ``hostApi.Manager``."""
    _require_openassetio()
    from openassetio.hostApi import HostInterface
    from openassetio.hostApi import ManagerFactory
    from openassetio.hostApi import ManagerImplementationFactoryInterface
    from openassetio.log import ConsoleLogger
    from openassetio.log import SeverityFilter

    class _Host(HostInterface):
        def identifier(self) -> str:
            return host_identifier

        def displayName(self) -> str:
            return "DCC-MCP Asset Provider Host"

    class _SingleManagerFactory(ManagerImplementationFactoryInterface):
        def __init__(self) -> None:
            ManagerImplementationFactoryInterface.__init__(self, SeverityFilter(ConsoleLogger()))

        def identifiers(self) -> list[str]:
            return [OPENASSETIO_MANAGER_IDENTIFIER]

        def instantiate(self, identifier: str) -> Any:
            if identifier != OPENASSETIO_MANAGER_IDENTIFIER:
                raise ValueError(f"unknown manager identifier: {identifier}")
            return make_disposable_manager_plugin(store_root=store_root, read_only=read_only, now_fn=now_fn)

    logger = SeverityFilter(ConsoleLogger())
    logger.setSeverity(SeverityFilter.Severity.kCritical)
    factory = ManagerFactory(_Host(), _SingleManagerFactory(), logger)
    manager = factory.createManager(OPENASSETIO_MANAGER_IDENTIFIER)
    manager.initialize({"store_root": str(store_root), "read_only": bool(read_only)})
    return manager


__all__ = [
    "OPENASSETIO_ENTITY_SCHEMES",
    "OPENASSETIO_HOST_IDENTIFIER",
    "OPENASSETIO_LOCK_FILENAME",
    "OPENASSETIO_MANAGER_IDENTIFIER",
    "OPENASSETIO_STATE_FILENAME",
    "OPENASSETIO_TRAIT_ASSET",
    "OPENASSETIO_TRAIT_PUBLISH",
    "OPENASSETIO_TRAIT_RECEIPT",
    "OPENASSETIO_TRAIT_RELATIONSHIP",
    "OPENASSETIO_TRAIT_SCOPE",
    "OPENASSETIO_TRAIT_VERSION",
    "PersistentDisposableAssetManager",
    "create_openassetio_manager",
    "make_disposable_manager_plugin",
]
