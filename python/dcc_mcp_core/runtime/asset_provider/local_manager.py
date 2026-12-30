"""Disposable local contract-test manager backed by ``FileAssetSyncStore``."""

from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re
import time
from typing import Any
from typing import Callable
from typing import Mapping

from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.asset_sync import AssetSyncRevision
from dcc_mcp_core.asset_sync import AssetSyncValidationError
from dcc_mcp_core.asset_sync import FileAssetSyncStore
from dcc_mcp_core.runtime.asset_provider.contracts import _MUTABLE_VERSION_ALIASES
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_PUBLISH
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_READ
from dcc_mcp_core.runtime.asset_provider.contracts import ASSET_PERMISSION_RELATIONSHIP
from dcc_mcp_core.runtime.asset_provider.contracts import AssetAccessScope
from dcc_mcp_core.runtime.asset_provider.contracts import AssetCandidatePublishRequest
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
from dcc_mcp_core.runtime.asset_provider.contracts import _sanitize_portable_metadata
from dcc_mcp_core.runtime.asset_provider.contracts import _scope_channel_id
from dcc_mcp_core.runtime.asset_provider.contracts import _sha256_file
from dcc_mcp_core.runtime.asset_provider.contracts import _snapshot_portable_value
from dcc_mcp_core.runtime.asset_provider.contracts import _validate_exact_version

_CANDIDATE_VERSION_RE = re.compile(r"^cand-r[0-9]+$")


@dataclass(frozen=True)
class _StoredAssetVersion:
    reference: str
    project_id: str
    account_id: str
    asset_id: str
    exact_version: str
    revision: AssetSyncRevision
    format: str
    mime: str
    file_ref: Mapping[str, Any]
    metadata: Mapping[str, Any]


def _canonical_metadata_json(metadata: Mapping[str, Any]) -> str:
    return json.dumps(metadata, sort_keys=True, separators=(",", ":"), allow_nan=False)


def _publish_fingerprint(request: AssetCandidatePublishRequest, digest: str) -> tuple[str, str, int, str, str, str]:
    metadata_json = _canonical_metadata_json(request.metadata)
    return (
        request.ref.reference,
        digest,
        request.expected_head_revision,
        request.format,
        request.mime,
        metadata_json,
    )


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
        self._candidate_revisions: dict[tuple[str, str, str], int] = {}
        self._relationships: dict[tuple[str, str, str, str], list[AssetRelationship]] = {}
        self._idempotency: dict[
            tuple[str, str, str],
            tuple[tuple[str, str, int, str, str, str], AssetPublishReceipt],
        ] = {}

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
        if _CANDIDATE_VERSION_RE.match(version):
            raise AssetProviderValidationError(f"exact_version {version!r} is reserved for candidate revisions")
        source = Path(source_path).resolve(strict=True)
        if not source.is_file():
            raise AssetSyncValidationError("source_path must reference a regular file")
        digest = f"sha256:{_sha256_file(source)}"
        clean_meta = _sanitize_portable_metadata(metadata or {}, "metadata")
        logical_metadata = {"exact_version": version, **_snapshot_portable_value(clean_meta)}
        key = (ref.project_id, ref.account_id, ref.reference)
        existing = self._versions.get(key, {}).get(version)
        if existing is not None:
            if (
                existing.revision.digest != digest
                or existing.format != format
                or existing.mime != mime
                or _canonical_metadata_json(existing.metadata) != _canonical_metadata_json(logical_metadata)
            ):
                raise AssetProviderValidationError(
                    f"version {version!r} is already registered with different content or metadata"
                )
            if set_as_latest:
                self._latest[key] = version
            return self._to_resolved(existing)

        asset_id = self._asset_id_for(ref.reference)
        channel_id = _scope_channel_id(ref.project_id, ref.account_id)
        head = self._store.read_head(channel_id, asset_id)
        expected = head.revision if head is not None else 0
        revision = self._store.publish(
            source,
            channel_id=channel_id,
            asset_id=asset_id,
            format=format,
            mime=mime,
            expected_head_revision=expected,
            metadata={"reference": ref.reference, **logical_metadata},
        )
        canonical_file_ref = _snapshot_portable_value(revision.file_ref)
        canonical_file_ref["mime"] = mime
        stored = _StoredAssetVersion(
            reference=ref.reference,
            project_id=ref.project_id,
            account_id=ref.account_id,
            asset_id=asset_id,
            exact_version=version,
            revision=revision,
            format=format,
            mime=mime,
            file_ref=canonical_file_ref,
            metadata=logical_metadata,
        )
        self._versions.setdefault(key, {})[version] = stored
        if set_as_latest or key not in self._latest:
            self._latest[key] = version
        return self._to_resolved(stored)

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

        normalized_version = version.strip() if version is not None else None
        if task_lock is not None:
            if (
                task_lock.reference != ref.reference
                or task_lock.project_id != ref.project_id
                or task_lock.account_id != ref.account_id
            ):
                raise AssetScopeDeniedError("task_lock does not match target asset reference and scope")
            if normalized_version is not None and normalized_version != task_lock.exact_version:
                raise AssetProviderValidationError(
                    f"task {task_lock.task_id} is locked to version {task_lock.exact_version!r}, not {version!r}"
                )
            selected_version = task_lock.exact_version
        elif normalized_version is not None and normalized_version.lower() not in _MUTABLE_VERSION_ALIASES:
            selected_version = _validate_exact_version(normalized_version)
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
        key = (request.ref.project_id, request.ref.account_id, request.ref.reference)
        store_observed = head.revision if head is not None else 0
        observed = max(store_observed, self._candidate_revisions.get(key, 0))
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
        fingerprint = _publish_fingerprint(request, digest)

        idem_key = (request.ref.project_id, request.ref.account_id, request.idempotency_key)
        existing = self._idempotency.get(idem_key)
        if existing is not None:
            prior_fingerprint, prior_receipt = existing
            if prior_fingerprint != fingerprint:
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
                file_ref=_snapshot_portable_value(prior_receipt.file_ref),
                status="candidate",
                preflight_passed=prior_receipt.preflight_passed,
                idempotency_key=prior_receipt.idempotency_key,
                reused=True,
                created_at=prior_receipt.created_at,
                metadata=_snapshot_portable_value(prior_receipt.metadata),
            )

        preflight = self.preflight_publish(request)
        if not preflight.ok:
            raise AssetSyncConflictError(preflight.reason or "candidate publish preflight failed")

        candidate_channel = f"cand__{_scope_channel_id(request.ref.project_id, request.ref.account_id)}"
        asset_id = self._asset_id_for(request.ref.reference)
        key = (request.ref.project_id, request.ref.account_id, request.ref.reference)
        head = self._store.read_head(candidate_channel, asset_id)
        store_expected = head.revision if head is not None else 0
        canonical_meta = _snapshot_portable_value(request.metadata)
        revision = self._store.publish(
            source,
            channel_id=candidate_channel,
            asset_id=asset_id,
            format=request.format,
            mime=request.mime,
            expected_head_revision=store_expected,
            metadata={
                "reference": request.ref.reference,
                "status": "candidate",
                "idempotency_key": request.idempotency_key,
                **canonical_meta,
            },
        )
        candidate_revision = max(revision.revision, self._candidate_revisions.get(key, 0) + 1)
        self._candidate_revisions[key] = candidate_revision
        base_revision = preflight.observed_head_revision or None
        canonical_file_ref = _snapshot_portable_value(revision.file_ref)
        canonical_file_ref["mime"] = request.mime
        stored_meta = {
            "status": "candidate",
            "idempotency_key": request.idempotency_key,
            **canonical_meta,
        }
        receipt = AssetPublishReceipt(
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            candidate_revision=candidate_revision,
            base_revision=base_revision,
            digest=revision.digest,
            size_bytes=revision.size_bytes,
            format=request.format,
            mime=request.mime,
            file_ref=canonical_file_ref,
            status="candidate",
            preflight_passed=True,
            idempotency_key=request.idempotency_key,
            reused=False,
            created_at=revision.created_at,
            metadata=canonical_meta,
        )
        self._idempotency[idem_key] = (fingerprint, receipt)
        # Index the candidate revision under an immutable candidate version label
        # so an independent client can read it back without promoting `latest`.
        version_label = f"cand-r{candidate_revision}"
        self._versions.setdefault(key, {})[version_label] = _StoredAssetVersion(
            reference=request.ref.reference,
            project_id=request.ref.project_id,
            account_id=request.ref.account_id,
            asset_id=asset_id,
            exact_version=version_label,
            revision=revision,
            format=request.format,
            mime=request.mime,
            file_ref=canonical_file_ref,
            metadata=stored_meta,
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
        return ResolvedAsset(
            reference=stored.reference,
            project_id=stored.project_id,
            account_id=stored.account_id,
            exact_version=stored.exact_version,
            digest=rev.digest,
            size_bytes=rev.size_bytes,
            format=stored.format,
            mime=stored.mime,
            file_ref=_snapshot_portable_value(stored.file_ref),
            metadata=_snapshot_portable_value(stored.metadata),
        )
