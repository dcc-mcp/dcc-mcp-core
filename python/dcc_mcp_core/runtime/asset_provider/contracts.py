"""Contracts, validation helpers, DTOs, and disabled fallback for asset providers."""

from __future__ import annotations

import copy
from dataclasses import dataclass
from dataclasses import field
from datetime import datetime
from datetime import timezone
from enum import Enum
import hashlib
import json
from pathlib import Path
import re
import time
from typing import Any
from typing import Mapping

from dcc_mcp_core._typing import Protocol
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


def _sha256_file(path: Any) -> str:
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


def _snapshot_portable_value(value: Any) -> Any:
    if isinstance(value, Mapping):
        return {str(k): _snapshot_portable_value(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_snapshot_portable_value(item) for item in value]
    if isinstance(value, tuple):
        return [_snapshot_portable_value(item) for item in value]
    return copy.deepcopy(value)


def _sanitize_portable_metadata(metadata: Mapping[str, Any], field_name: str = "metadata") -> dict[str, Any]:
    _require_json_safe(metadata, field_name)
    cleaned: dict[str, Any] = {}
    for raw_key, raw_value in metadata.items():
        key = str(raw_key)
        lowered_key = key.lower()
        if any(token in lowered_key for token in _SECRET_KEY_TOKENS):
            raise AssetProviderValidationError(f"{field_name} must not contain credential key {key!r}")
        _assert_no_local_path_value(raw_value, f"{field_name}.{key}")
        cleaned[key] = _snapshot_portable_value(raw_value)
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
    """Derive a collision-free, length-bounded ``FileAssetSyncStore`` channel id."""
    payload = f"{len(project_id)}:{project_id}\0{len(account_id)}:{account_id}".encode()
    return f"scope-{hashlib.sha256(payload).hexdigest()[:32]}"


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

    def verify_materialized(self, path: Path, scope: AssetAccessScope) -> None:
        """Check one caller-authorized local member against this exact receipt.

        Resolve each dependency separately. Never infer a version from a path,
        consult latest, or expose local paths in portable errors.
        """
        scope.require_permission(ASSET_PERMISSION_READ)
        scope.require_matches(self.project_id, self.account_id)
        try:
            if path.is_symlink() or not path.is_file():
                raise AssetProviderValidationError("missing or unsupported materialized member")
            if path.stat().st_size != self.size_bytes or f"sha256:{_sha256_file(path)}" != self.digest:
                raise AssetProviderValidationError("materialized member digest mismatch")
        except OSError:
            raise AssetProviderValidationError("unreadable materialized member") from None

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
            "file_ref": _snapshot_portable_value(self.file_ref),
            "metadata": _snapshot_portable_value(self.metadata),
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
    source_path: Any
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
            "file_ref": _snapshot_portable_value(self.file_ref),
            "status": self.status,
            "preflight_passed": self.preflight_passed,
            "idempotency_key": self.idempotency_key,
            "reused": self.reused,
            "created_at": self.created_at,
            "metadata": _snapshot_portable_value(self.metadata),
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
