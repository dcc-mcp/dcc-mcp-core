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

from dataclasses import dataclass
from dataclasses import field
from datetime import datetime
from datetime import timezone
from enum import Enum
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import time
from typing import Any
from typing import Callable
from typing import Mapping

from dcc_mcp_core._typing import Protocol
from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.asset_sync import AssetSyncRevision
from dcc_mcp_core.asset_sync import AssetSyncValidationError
from dcc_mcp_core.asset_sync import FileAssetSyncStore
from dcc_mcp_core.errors import DccMcpError

ASSET_PROVIDER_ENTRY_POINT_GROUP = "dcc_mcp.asset_providers"

ASSET_PERMISSION_READ = "asset:read"
ASSET_PERMISSION_RELATIONSHIP = "asset:relationship"
ASSET_PERMISSION_PUBLISH = "asset:publish"

_MUTABLE_VERSION_ALIASES = frozenset({"latest", "head", "tip", "current", "default"})
_SECRET_KEY_TOKENS = (
    "token",
    "secret",
    "password",
    "api_key",
    "apikey",
    "authorization",
    "credential",
    "private_key",
    "access_key",
)
_WINDOWS_PATH_RE = re.compile(r"^[A-Za-z]:[\\/]")
_SHA256_RE = re.compile(r"^sha256:[0-9a-f]{64}$")
_OPAQUE_REF_RE = re.compile(r"^[a-z][a-z0-9+.-]*://[^\s]+$")


def _utc_now() -> str:
    return datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _require_json_safe(value: Any, field_name: str) -> None:
    try:
        json.dumps(value, allow_nan=False)
    except (TypeError, ValueError) as exc:
        raise TypeError(f"{field_name} must be JSON-safe") from exc


def _looks_like_local_path(value: str) -> bool:
    stripped = value.strip()
    if not stripped:
        return False
    lowered = stripped.lower()
    if lowered.startswith("file://"):
        return True
    if stripped.startswith(("/", "\\\\")):
        return True
    return bool(_WINDOWS_PATH_RE.match(stripped))


def _sanitize_portable_metadata(metadata: Mapping[str, Any], field_name: str = "metadata") -> dict[str, Any]:
    _require_json_safe(metadata, field_name)
    cleaned: dict[str, Any] = {}
    for raw_key, raw_value in metadata.items():
        key = str(raw_key)
        lowered_key = key.lower()
        if any(token in lowered_key for token in _SECRET_KEY_TOKENS):
            raise AssetProviderValidationError(f"{field_name} must not contain credential key {key!r}")
        _assert_no_local_path_value(raw_value, f"{field_name}.{key}")
        cleaned[key] = raw_value
    return cleaned


def _assert_no_local_path_value(value: Any, field_name: str) -> None:
    if isinstance(value, str):
        if _looks_like_local_path(value):
            raise AssetProviderValidationError(f"{field_name} must not expose a local filesystem path")
    elif isinstance(value, Mapping):
        for k, v in value.items():
            lowered_key = str(k).lower()
            if any(token in lowered_key for token in _SECRET_KEY_TOKENS):
                raise AssetProviderValidationError(f"{field_name} must not contain credential key {k!r}")
            _assert_no_local_path_value(v, f"{field_name}.{k}")
    elif isinstance(value, (list, tuple)):
        for idx, item in enumerate(value):
            _assert_no_local_path_value(item, f"{field_name}[{idx}]")


def _validate_identifier(value: str, field_name: str) -> str:
    text = str(value).strip()
    if not text or text in {".", ".."}:
        raise AssetProviderValidationError(f"{field_name} must not be empty")
    if len(text) > 128:
        raise AssetProviderValidationError(f"{field_name} exceeds 128 characters")
    if any(ch in text for ch in ("/", "\\", "\0", " ")):
        raise AssetProviderValidationError(f"{field_name} must be a single safe identifier")
    return text


def _validate_opaque_reference(value: str) -> str:
    text = str(value).strip()
    if not text:
        raise AssetProviderValidationError("reference must not be empty")
    if _looks_like_local_path(text):
        raise AssetProviderValidationError("reference must be an opaque managed URI, not a local path")
    if not _OPAQUE_REF_RE.match(text):
        raise AssetProviderValidationError("reference must use an opaque URI scheme (e.g. asset://...)")
    return text


def _validate_exact_version(value: str) -> str:
    text = str(value).strip()
    if not text:
        raise AssetProviderValidationError("exact_version must not be empty")
    if text.lower() in _MUTABLE_VERSION_ALIASES:
        raise AssetProviderValidationError(f"exact_version must be immutable, not mutable alias {text!r}")
    return text


def _validate_digest(value: str) -> str:
    text = str(value).strip().lower()
    if not _SHA256_RE.match(text):
        raise AssetProviderValidationError("digest must be formatted as sha256:<64-lowercase-hex>")
    return text


def _scope_channel_id(project_id: str, account_id: str) -> str:
    return f"{project_id}__{account_id}"


class AssetProviderError(DccMcpError):
    """Base error for optional asset-management provider operations."""


class AssetProviderValidationError(AssetProviderError, ValueError):
    """Raised when a provider request or portable receipt violates the contract."""


class AssetProviderUnavailableError(AssetProviderError, RuntimeError):
    """Raised when an optional asset provider or external SDK is unavailable."""


class AssetAuthorizationError(AssetProviderError, PermissionError):
    """Raised when caller authorization is revoked or expired."""


class AssetScopeDeniedError(AssetProviderError, PermissionError):
    """Raised when a caller attempts cross-project or cross-account access."""


class AssetPermissionDeniedError(AssetProviderError, PermissionError):
    """Raised when a required explicit permission (e.g. publish) is missing."""


class AssetProviderCapability(str, Enum):
    """Explicit capabilities discovered from an asset-management provider."""

    READ = "read"
    RELATIONSHIP = "relationship"
    PUBLISH = "publish"


class AssetProviderStatus(str, Enum):
    """Low-cardinality readiness status for an asset-management provider."""

    READY = "ready"
    DEGRADED = "degraded"
    DISABLED = "disabled"


@dataclass(frozen=True)
class AssetProviderHealth:
    """Provider health and declared capabilities without credentials."""

    status: AssetProviderStatus
    provider: str
    capabilities: tuple[AssetProviderCapability, ...] = ()
    detail: str | None = None
    probe_results: Mapping[str, str] = field(default_factory=dict)

    def __post_init__(self) -> None:
        object.__setattr__(self, "capabilities", tuple(self.capabilities))
        object.__setattr__(self, "probe_results", dict(self.probe_results))

    def supports(self, capability: AssetProviderCapability) -> bool:
        """Return ``True`` when the provider explicitly declares ``capability``."""
        return capability in self.capabilities

    def to_dict(self) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "status": self.status.value,
            "provider": self.provider,
            "capabilities": [cap.value for cap in self.capabilities],
            "probe_results": dict(self.probe_results),
        }
        if self.detail is not None:
            payload["detail"] = self.detail
        return payload


@dataclass(frozen=True)
class AssetAccessScope:
    """Explicit project/account scope and permission grant for one call."""

    project_id: str
    account_id: str
    permissions: frozenset[str] = frozenset({ASSET_PERMISSION_READ})
    expires_unix_secs: float | None = None
    revoked: bool = False

    def __post_init__(self) -> None:
        object.__setattr__(self, "project_id", _validate_identifier(self.project_id, "project_id"))
        object.__setattr__(self, "account_id", _validate_identifier(self.account_id, "account_id"))
        object.__setattr__(self, "permissions", frozenset(str(p).strip() for p in self.permissions if str(p).strip()))

    def require_active(self, *, now_unix_secs: float | None = None) -> None:
        """Ensure the authorization grant is neither revoked nor expired."""
        if self.revoked:
            raise AssetAuthorizationError("asset authorization has been revoked")
        now = time.time() if now_unix_secs is None else float(now_unix_secs)
        if self.expires_unix_secs is not None and now >= float(self.expires_unix_secs):
            raise AssetAuthorizationError("asset authorization has expired")

    def require_permission(self, permission: str, *, now_unix_secs: float | None = None) -> None:
        """Verify active authorization and exact explicit permission match.

        ``asset:read`` never implicitly grants ``asset:publish`` or
        ``asset:relationship``.
        """
        self.require_active(now_unix_secs=now_unix_secs)
        if permission not in self.permissions:
            raise AssetPermissionDeniedError(f"missing required permission {permission!r}")

    def require_matches(self, project_id: str, account_id: str, *, now_unix_secs: float | None = None) -> None:
        """Reject cross-project or cross-account access attempts."""
        self.require_active(now_unix_secs=now_unix_secs)
        if self.project_id != project_id or self.account_id != account_id:
            raise AssetScopeDeniedError(
                f"scope {self.project_id}/{self.account_id} cannot access {project_id}/{account_id}"
            )


@dataclass(frozen=True)
class AssetReference:
    """Opaque, scoped asset identifier without workstation paths."""

    reference: str
    project_id: str
    account_id: str

    def __post_init__(self) -> None:
        object.__setattr__(self, "reference", _validate_opaque_reference(self.reference))
        object.__setattr__(self, "project_id", _validate_identifier(self.project_id, "project_id"))
        object.__setattr__(self, "account_id", _validate_identifier(self.account_id, "account_id"))

    def to_dict(self) -> dict[str, str]:
        return {
            "reference": self.reference,
            "project_id": self.project_id,
            "account_id": self.account_id,
        }


@dataclass(frozen=True)
class AssetTaskLock:
    """Version pin retained for the duration of a single agent/DCC task."""

    task_id: str
    reference: str
    project_id: str
    account_id: str
    exact_version: str
    digest: str

    def __post_init__(self) -> None:
        object.__setattr__(self, "task_id", _validate_identifier(self.task_id, "task_id"))
        object.__setattr__(self, "reference", _validate_opaque_reference(self.reference))
        object.__setattr__(self, "project_id", _validate_identifier(self.project_id, "project_id"))
        object.__setattr__(self, "account_id", _validate_identifier(self.account_id, "account_id"))
        object.__setattr__(self, "exact_version", _validate_exact_version(self.exact_version))
        object.__setattr__(self, "digest", _validate_digest(self.digest))

    def to_dict(self) -> dict[str, str]:
        return {
            "task_id": self.task_id,
            "reference": self.reference,
            "project_id": self.project_id,
            "account_id": self.account_id,
            "exact_version": self.exact_version,
            "digest": self.digest,
        }


@dataclass(frozen=True)
class ResolvedAsset:
    """Portable, immutable resolved asset receipt safe to return to agents."""

    reference: str
    project_id: str
    account_id: str
    exact_version: str
    digest: str
    size_bytes: int
    format: str
    mime: str
    file_ref: Mapping[str, Any]
    metadata: Mapping[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        object.__setattr__(self, "reference", _validate_opaque_reference(self.reference))
        object.__setattr__(self, "project_id", _validate_identifier(self.project_id, "project_id"))
        object.__setattr__(self, "account_id", _validate_identifier(self.account_id, "account_id"))
        object.__setattr__(self, "exact_version", _validate_exact_version(self.exact_version))
        object.__setattr__(self, "digest", _validate_digest(self.digest))
        if int(self.size_bytes) < 0:
            raise AssetProviderValidationError("size_bytes must be >= 0")
        object.__setattr__(self, "size_bytes", int(self.size_bytes))
        object.__setattr__(self, "file_ref", _sanitize_portable_metadata(self.file_ref, "file_ref"))
        object.__setattr__(self, "metadata", _sanitize_portable_metadata(self.metadata, "metadata"))

    def pin_for_task(self, task_id: str) -> AssetTaskLock:
        """Create an immutable :class:`AssetTaskLock` from this resolution."""
        return AssetTaskLock(
            task_id=task_id,
            reference=self.reference,
            project_id=self.project_id,
            account_id=self.account_id,
            exact_version=self.exact_version,
            digest=self.digest,
        )

    def to_dict(self) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "reference": self.reference,
            "project_id": self.project_id,
            "account_id": self.account_id,
            "exact_version": self.exact_version,
            "digest": self.digest,
            "size_bytes": self.size_bytes,
            "format": self.format,
            "mime": self.mime,
            "file_ref": dict(self.file_ref),
            "metadata": dict(self.metadata),
        }
        _require_json_safe(payload, "resolved_asset")
        return payload


@dataclass(frozen=True)
class AssetRelationship:
    """Directed relationship between two managed asset references."""

    source_reference: str
    target_reference: str
    relation_type: str
    exact_version: str
    digest: str

    def __post_init__(self) -> None:
        object.__setattr__(self, "source_reference", _validate_opaque_reference(self.source_reference))
        object.__setattr__(self, "target_reference", _validate_opaque_reference(self.target_reference))
        object.__setattr__(self, "relation_type", _validate_identifier(self.relation_type, "relation_type"))
        object.__setattr__(self, "exact_version", _validate_exact_version(self.exact_version))
        object.__setattr__(self, "digest", _validate_digest(self.digest))

    def to_dict(self) -> dict[str, str]:
        return {
            "source_reference": self.source_reference,
            "target_reference": self.target_reference,
            "relation_type": self.relation_type,
            "exact_version": self.exact_version,
            "digest": self.digest,
        }


@dataclass(frozen=True)
class AssetPreflightResult:
    """Outcome of a candidate publish preflight check."""

    ok: bool
    reference: str
    project_id: str
    account_id: str
    expected_head_revision: int
    observed_head_revision: int
    digest: str
    reason: str | None = None

    def to_dict(self) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "ok": self.ok,
            "reference": self.reference,
            "project_id": self.project_id,
            "account_id": self.account_id,
            "expected_head_revision": self.expected_head_revision,
            "observed_head_revision": self.observed_head_revision,
            "digest": self.digest,
        }
        if self.reason is not None:
            payload["reason"] = self.reason
        return payload


@dataclass(frozen=True)
class AssetCandidatePublishRequest:
    """Request to publish one immutable candidate revision without auto-approval."""

    ref: AssetReference
    scope: AssetAccessScope
    source_path: str | Path
    expected_head_revision: int
    format: str
    mime: str
    idempotency_key: str
    metadata: Mapping[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if self.expected_head_revision < 0:
            raise AssetProviderValidationError("expected_head_revision must be >= 0")
        object.__setattr__(self, "idempotency_key", _validate_identifier(self.idempotency_key, "idempotency_key"))
        object.__setattr__(self, "metadata", _sanitize_portable_metadata(self.metadata, "metadata"))


@dataclass(frozen=True)
class AssetPublishReceipt:
    """Portable candidate-publish receipt with no paths or credentials."""

    reference: str
    project_id: str
    account_id: str
    candidate_revision: int
    base_revision: int | None
    digest: str
    size_bytes: int
    format: str
    mime: str
    file_ref: Mapping[str, Any]
    status: str
    preflight_passed: bool
    idempotency_key: str
    reused: bool = False
    created_at: str = field(default_factory=_utc_now)
    metadata: Mapping[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        object.__setattr__(self, "reference", _validate_opaque_reference(self.reference))
        object.__setattr__(self, "project_id", _validate_identifier(self.project_id, "project_id"))
        object.__setattr__(self, "account_id", _validate_identifier(self.account_id, "account_id"))
        object.__setattr__(self, "digest", _validate_digest(self.digest))
        if self.status != "candidate":
            raise AssetProviderValidationError("publish receipt must remain in 'candidate' status")
        object.__setattr__(self, "file_ref", _sanitize_portable_metadata(self.file_ref, "file_ref"))
        object.__setattr__(self, "metadata", _sanitize_portable_metadata(self.metadata, "metadata"))

    def to_dict(self) -> dict[str, Any]:
        payload: dict[str, Any] = {
            "reference": self.reference,
            "project_id": self.project_id,
            "account_id": self.account_id,
            "candidate_revision": self.candidate_revision,
            "base_revision": self.base_revision,
            "digest": self.digest,
            "size_bytes": self.size_bytes,
            "format": self.format,
            "mime": self.mime,
            "file_ref": dict(self.file_ref),
            "status": self.status,
            "preflight_passed": self.preflight_passed,
            "idempotency_key": self.idempotency_key,
            "reused": self.reused,
            "created_at": self.created_at,
            "metadata": dict(self.metadata),
        }
        _require_json_safe(payload, "publish_receipt")
        return payload


class AssetManagementProvider(Protocol):
    """Optional provider SPI for managed asset resolution and publishing."""

    def health(self) -> AssetProviderHealth: ...

    def resolve(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> ResolvedAsset: ...

    def query_relationships(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> tuple[AssetRelationship, ...]: ...

    def preflight_publish(self, request: AssetCandidatePublishRequest) -> AssetPreflightResult: ...

    def publish_candidate(self, request: AssetCandidatePublishRequest) -> AssetPublishReceipt: ...

    def close(self) -> None: ...


class DisabledAssetProvider:
    """Default provider used when the managed-asset extension is disabled."""

    def health(self) -> AssetProviderHealth:
        return AssetProviderHealth(
            status=AssetProviderStatus.DISABLED,
            provider="disabled",
            capabilities=(),
            detail="Managed asset provider extension is disabled; ordinary local workflows remain active.",
        )

    def resolve(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> ResolvedAsset:
        raise AssetProviderUnavailableError("managed asset provider is disabled")

    def query_relationships(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> tuple[AssetRelationship, ...]:
        raise AssetProviderUnavailableError("managed asset provider is disabled")

    def preflight_publish(self, request: AssetCandidatePublishRequest) -> AssetPreflightResult:
        raise AssetProviderUnavailableError("managed asset provider is disabled")

    def publish_candidate(self, request: AssetCandidatePublishRequest) -> AssetPublishReceipt:
        raise AssetProviderUnavailableError("managed asset provider is disabled")

    def close(self) -> None:
        return None


@dataclass(frozen=True)
class _StoredAssetVersion:
    reference: str
    project_id: str
    account_id: str
    asset_id: str
    exact_version: str
    revision: AssetSyncRevision


class LocalAssetManagerProvider:
    """Disposable local test manager backed by :class:`FileAssetSyncStore`.

    This class exists solely to validate scoped resolution, task-level version
    locking, and candidate-publishing semantics locally without adding a
    production asset database or scheduler to Core.
    """

    def __init__(
        self,
        store_root: str | Path,
        *,
        provider_name: str = "local-disposable-manager",
        now_fn: Callable[[], float] | None = None,
        backend_error: str | None = None,
    ) -> None:
        self._store = FileAssetSyncStore(store_root)
        self._provider_name = provider_name
        self._now_fn = now_fn or time.time
        self._backend_error = backend_error
        self._versions: dict[tuple[str, str, str], dict[str, _StoredAssetVersion]] = {}
        self._latest: dict[tuple[str, str, str], str] = {}
        self._relationships: dict[tuple[str, str, str, str], list[AssetRelationship]] = {}
        self._idempotency: dict[tuple[str, str, str], tuple[str, str, int, AssetPublishReceipt]] = {}

    @property
    def store(self) -> FileAssetSyncStore:
        """Expose the underlying immutable content-addressed store for tests."""
        return self._store

    def set_backend_error(self, message: str | None) -> None:
        """Simulate or clear an upstream backend error."""
        self._backend_error = message

    def _require_backend(self) -> None:
        if self._backend_error:
            raise AssetProviderUnavailableError(f"asset backend failed: {self._backend_error}")

    @staticmethod
    def _asset_id_for(reference: str) -> str:
        return hashlib.sha256(reference.encode("utf-8")).hexdigest()[:24]

    def register_version(
        self,
        ref: AssetReference,
        source_path: str | Path,
        *,
        exact_version: str,
        format: str,
        mime: str,
        metadata: Mapping[str, Any] | None = None,
        set_as_latest: bool = True,
    ) -> ResolvedAsset:
        """Seed one immutable managed asset version in the disposable manager."""
        self._require_backend()
        version = _validate_exact_version(exact_version)
        asset_id = self._asset_id_for(ref.reference)
        channel_id = _scope_channel_id(ref.project_id, ref.account_id)
        head = self._store.read_head(channel_id, asset_id)
        expected = head.revision if head is not None else 0
        clean_meta = _sanitize_portable_metadata(metadata or {}, "metadata")
        revision = self._store.publish(
            source_path,
            channel_id=channel_id,
            asset_id=asset_id,
            format=format,
            mime=mime,
            expected_head_revision=expected,
            metadata={"reference": ref.reference, "exact_version": version, **clean_meta},
        )
        key = (ref.project_id, ref.account_id, ref.reference)
        self._versions.setdefault(key, {})[version] = _StoredAssetVersion(
            reference=ref.reference,
            project_id=ref.project_id,
            account_id=ref.account_id,
            asset_id=asset_id,
            exact_version=version,
            revision=revision,
        )
        if set_as_latest or key not in self._latest:
            self._latest[key] = version
        return self._to_resolved(self._versions[key][version])

    def advance_latest(
        self,
        ref: AssetReference,
        source_path: str | Path,
        *,
        exact_version: str,
        format: str,
        mime: str,
        metadata: Mapping[str, Any] | None = None,
    ) -> ResolvedAsset:
        """Publish a newer immutable version and move ``latest`` forward."""
        return self.register_version(
            ref,
            source_path,
            exact_version=exact_version,
            format=format,
            mime=mime,
            metadata=metadata,
            set_as_latest=True,
        )

    def add_relationship(
        self,
        source: AssetReference,
        target: AssetReference,
        *,
        source_version: str,
        relation_type: str,
        target_version: str,
        target_digest: str,
    ) -> AssetRelationship:
        """Record a relationship edge for ``source_version``."""
        if source.project_id != target.project_id or source.account_id != target.account_id:
            raise AssetScopeDeniedError("relationships in the disposable manager must share project/account scope")
        edge = AssetRelationship(
            source_reference=source.reference,
            target_reference=target.reference,
            relation_type=relation_type,
            exact_version=target_version,
            digest=target_digest,
        )
        rel_key = (source.project_id, source.account_id, source.reference, _validate_exact_version(source_version))
        self._relationships.setdefault(rel_key, []).append(edge)
        return edge

    def health(self) -> AssetProviderHealth:
        capabilities = (
            AssetProviderCapability.READ,
            AssetProviderCapability.RELATIONSHIP,
            AssetProviderCapability.PUBLISH,
        )
        if self._backend_error:
            return AssetProviderHealth(
                status=AssetProviderStatus.DEGRADED,
                provider=self._provider_name,
                capabilities=capabilities,
                detail=self._backend_error,
                probe_results={"read": "fail", "relationship": "fail", "publish": "fail"},
            )
        return AssetProviderHealth(
            status=AssetProviderStatus.READY,
            provider=self._provider_name,
            capabilities=capabilities,
            probe_results={"read": "pass", "relationship": "pass", "publish": "pass"},
        )

    def resolve(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> ResolvedAsset:
        self._require_backend()
        now = self._now_fn()
        scope.require_permission(ASSET_PERMISSION_READ, now_unix_secs=now)
        scope.require_matches(ref.project_id, ref.account_id, now_unix_secs=now)

        if task_lock is not None:
            if (
                task_lock.reference != ref.reference
                or task_lock.project_id != ref.project_id
                or task_lock.account_id != ref.account_id
            ):
                raise AssetScopeDeniedError("task_lock does not match target asset reference and scope")
            if version is not None and version != task_lock.exact_version:
                raise AssetProviderValidationError(
                    f"task {task_lock.task_id} is locked to version {task_lock.exact_version!r}, not {version!r}"
                )
            selected_version = task_lock.exact_version
        elif version is not None and version.lower() not in _MUTABLE_VERSION_ALIASES:
            selected_version = _validate_exact_version(version)
        else:
            key = (ref.project_id, ref.account_id, ref.reference)
            if key not in self._latest:
                raise FileNotFoundError(f"asset not found in scope: {ref.reference}")
            selected_version = self._latest[key]

        stored = self._lookup_version(ref, selected_version)
        # Re-verify content-addressed object integrity before returning.
        self._store.resolve(stored.revision)
        if task_lock is not None and stored.revision.digest != task_lock.digest:
            raise AssetProviderValidationError("resolved object digest does not match task_lock")
        return self._to_resolved(stored)

    def query_relationships(
        self,
        ref: AssetReference,
        scope: AssetAccessScope,
        *,
        version: str | None = None,
        task_lock: AssetTaskLock | None = None,
    ) -> tuple[AssetRelationship, ...]:
        self._require_backend()
        now = self._now_fn()
        scope.require_permission(ASSET_PERMISSION_RELATIONSHIP, now_unix_secs=now)
        scope.require_matches(ref.project_id, ref.account_id, now_unix_secs=now)
        resolved = self.resolve(ref, scope, version=version, task_lock=task_lock)
        rel_key = (ref.project_id, ref.account_id, ref.reference, resolved.exact_version)
        return tuple(self._relationships.get(rel_key, ()))

    def preflight_publish(self, request: AssetCandidatePublishRequest) -> AssetPreflightResult:
        self._require_backend()
        now = self._now_fn()
        request.scope.require_permission(ASSET_PERMISSION_PUBLISH, now_unix_secs=now)
        request.scope.require_matches(request.ref.project_id, request.ref.account_id, now_unix_secs=now)

        source = Path(request.source_path).resolve(strict=True)
        if not source.is_file():
            raise AssetSyncValidationError("source_path must reference a regular file")
        digest = f"sha256:{_sha256_file(source)}"
        candidate_channel = f"cand__{_scope_channel_id(request.ref.project_id, request.ref.account_id)}"
        asset_id = self._asset_id_for(request.ref.reference)
        head = self._store.read_head(candidate_channel, asset_id)
        observed = head.revision if head is not None else 0
        ok = observed == request.expected_head_revision
        reason = None if ok else f"head is revision {observed}, expected {request.expected_head_revision}"
        return AssetPreflightResult(
            ok=ok,
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            expected_head_revision=request.expected_head_revision,
            observed_head_revision=observed,
            digest=digest,
            reason=reason,
        )

    def publish_candidate(self, request: AssetCandidatePublishRequest) -> AssetPublishReceipt:
        self._require_backend()
        now = self._now_fn()
        request.scope.require_permission(ASSET_PERMISSION_PUBLISH, now_unix_secs=now)
        request.scope.require_matches(request.ref.project_id, request.ref.account_id, now_unix_secs=now)

        source = Path(request.source_path).resolve(strict=True)
        if not source.is_file():
            raise AssetSyncValidationError("source_path must reference a regular file")
        digest = f"sha256:{_sha256_file(source)}"

        idem_key = (request.ref.project_id, request.ref.account_id, request.idempotency_key)
        existing = self._idempotency.get(idem_key)
        if existing is not None:
            prior_ref, prior_digest, prior_expected, prior_receipt = existing
            if (
                prior_ref != request.ref.reference
                or prior_digest != digest
                or prior_expected != request.expected_head_revision
            ):
                raise AssetProviderValidationError("idempotency_key was already used for a different publish payload")
            return AssetPublishReceipt(
                reference=prior_receipt.reference,
                project_id=prior_receipt.project_id,
                account_id=prior_receipt.account_id,
                candidate_revision=prior_receipt.candidate_revision,
                base_revision=prior_receipt.base_revision,
                digest=prior_receipt.digest,
                size_bytes=prior_receipt.size_bytes,
                format=prior_receipt.format,
                mime=prior_receipt.mime,
                file_ref=dict(prior_receipt.file_ref),
                status="candidate",
                preflight_passed=prior_receipt.preflight_passed,
                idempotency_key=prior_receipt.idempotency_key,
                reused=True,
                created_at=prior_receipt.created_at,
                metadata=dict(prior_receipt.metadata),
            )

        preflight = self.preflight_publish(request)
        if not preflight.ok:
            raise AssetSyncConflictError(preflight.reason or "candidate publish preflight failed")

        candidate_channel = f"cand__{_scope_channel_id(request.ref.project_id, request.ref.account_id)}"
        asset_id = self._asset_id_for(request.ref.reference)
        revision = self._store.publish(
            source,
            channel_id=candidate_channel,
            asset_id=asset_id,
            format=request.format,
            mime=request.mime,
            expected_head_revision=request.expected_head_revision,
            metadata={
                "reference": request.ref.reference,
                "status": "candidate",
                "idempotency_key": request.idempotency_key,
                **dict(request.metadata),
            },
        )
        receipt = AssetPublishReceipt(
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            candidate_revision=revision.revision,
            base_revision=revision.base_revision,
            digest=revision.digest,
            size_bytes=revision.size_bytes,
            format=revision.format,
            mime=revision.mime,
            file_ref=dict(revision.file_ref),
            status="candidate",
            preflight_passed=True,
            idempotency_key=request.idempotency_key,
            reused=False,
            created_at=revision.created_at,
            metadata=dict(request.metadata),
        )
        self._idempotency[idem_key] = (
            request.ref.reference,
            digest,
            request.expected_head_revision,
            receipt,
        )
        # Index the candidate revision under an immutable candidate version label
        # so an independent client can read it back without promoting `latest`.
        version_label = f"cand-r{revision.revision}"
        key = (request.ref.project_id, request.ref.account_id, request.ref.reference)
        self._versions.setdefault(key, {})[version_label] = _StoredAssetVersion(
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            asset_id=asset_id,
            exact_version=version_label,
            revision=revision,
        )
        return receipt

    def materialize(
        self,
        resolved: ResolvedAsset,
        scope: AssetAccessScope,
        target_root: str | Path,
        *,
        subfolder: str = "",
    ) -> Path:
        """Materialize a pinned resolved asset into a consumer-owned root."""
        self._require_backend()
        now = self._now_fn()
        scope.require_permission(ASSET_PERMISSION_READ, now_unix_secs=now)
        scope.require_matches(resolved.project_id, resolved.account_id, now_unix_secs=now)
        ref = AssetReference(resolved.reference, resolved.project_id, resolved.account_id)
        stored = self._lookup_version(ref, resolved.exact_version)
        if stored.revision.digest != resolved.digest:
            raise AssetProviderValidationError("resolved digest does not match stored immutable revision")
        return self._store.materialize(stored.revision, target_root, subfolder=subfolder)

    def close(self) -> None:
        return None

    def _lookup_version(self, ref: AssetReference, exact_version: str) -> _StoredAssetVersion:
        key = (ref.project_id, ref.account_id, ref.reference)
        versions = self._versions.get(key)
        if not versions or exact_version not in versions:
            raise FileNotFoundError(f"version {exact_version!r} not found for {ref.reference}")
        return versions[exact_version]

    @staticmethod
    def _to_resolved(stored: _StoredAssetVersion) -> ResolvedAsset:
        rev = stored.revision
        metadata = {k: v for k, v in rev.metadata.items() if k != "reference"}
        return ResolvedAsset(
            reference=stored.reference,
            project_id=stored.project_id,
            account_id=stored.account_id,
            exact_version=stored.exact_version,
            digest=rev.digest,
            size_bytes=rev.size_bytes,
            format=rev.format,
            mime=rev.mime,
            file_ref=dict(rev.file_ref),
            metadata=metadata,
        )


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
    return {
        "name": name or f"{resolved.exact_version}.{resolved.format}",
        "description": description or f"Managed asset {resolved.reference} ({resolved.exact_version})",
        "mimeType": resolved.mime,
        "file_ref": dict(resolved.file_ref),
        "metadata": {
            "managed_reference": resolved.reference,
            "project_id": resolved.project_id,
            "account_id": resolved.account_id,
            "exact_version": resolved.exact_version,
            "digest": resolved.digest,
            **dict(resolved.metadata),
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
        except ImportError:  # pragma: no cover - Python 3.7 compatibility
            import importlib_metadata  # type: ignore[import-not-found,no-redef]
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


__all__ = [
    "ASSET_PERMISSION_PUBLISH",
    "ASSET_PERMISSION_READ",
    "ASSET_PERMISSION_RELATIONSHIP",
    "ASSET_PROVIDER_ENTRY_POINT_GROUP",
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
    "ResolvedAsset",
    "build_usd_asset_resource_spec",
    "discover_asset_provider_factories",
    "is_openassetio_available",
]
