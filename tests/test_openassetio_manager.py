"""Tests for the optional OpenAssetIO manager plugin and SDK lifecycle proof."""

from __future__ import annotations

import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import textwrap
import threading
import time

import pytest

from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.asset_sync import AssetSyncValidationError
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_PUBLISH
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_READ
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_RELATIONSHIP
from dcc_mcp_core.runtime.asset_provider import OPENASSETIO_MANAGER_IDENTIFIER
from dcc_mcp_core.runtime.asset_provider import AssetAccessScope
from dcc_mcp_core.runtime.asset_provider import AssetAuthorizationError
from dcc_mcp_core.runtime.asset_provider import AssetCandidatePublishRequest
from dcc_mcp_core.runtime.asset_provider import AssetPermissionDeniedError
from dcc_mcp_core.runtime.asset_provider import AssetProviderCapability
from dcc_mcp_core.runtime.asset_provider import AssetProviderStatus
from dcc_mcp_core.runtime.asset_provider import AssetProviderUnavailableError
from dcc_mcp_core.runtime.asset_provider import AssetProviderValidationError
from dcc_mcp_core.runtime.asset_provider import AssetReference
from dcc_mcp_core.runtime.asset_provider import AssetScopeDeniedError
from dcc_mcp_core.runtime.asset_provider import OpenAssetIOAdapter
from dcc_mcp_core.runtime.asset_provider import PersistentDisposableAssetManager
from dcc_mcp_core.runtime.asset_provider import create_openassetio_manager
from dcc_mcp_core.runtime.asset_provider import discover_asset_provider_factories
from dcc_mcp_core.runtime.asset_provider import is_openassetio_available
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_ASSET
from dcc_mcp_core.runtime.asset_provider.openassetio_manager import OPENASSETIO_TRAIT_SCOPE


def _sha256_bytes(data: bytes) -> str:
    return f"sha256:{hashlib.sha256(data).hexdigest()}"


def _run_sdk_subprocess(script: str, repo_python_path: Path) -> dict[str, object]:
    env = dict(os.environ)
    existing = env.get("PYTHONPATH", "")
    env["PYTHONPATH"] = f"{repo_python_path}{os.pathsep}{existing}" if existing else str(repo_python_path)
    proc = subprocess.run(
        [sys.executable, "-c", textwrap.dedent(script)],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, f"subprocess failed:\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}"
    lines = [line for line in proc.stdout.strip().splitlines() if line.strip()]
    return json.loads(lines[-1])


def test_adapter_reports_disabled_when_sdk_unavailable(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        "dcc_mcp_core.runtime.asset_provider.openassetio.is_openassetio_available",
        lambda: False,
    )
    adapter = OpenAssetIOAdapter()
    health = adapter.health()
    assert health.status is AssetProviderStatus.DISABLED
    assert health.capabilities == ()
    assert health.probe_results == {"sdk": "missing"}

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    scope = AssetAccessScope(project_id="show", account_id="acct_a")
    with pytest.raises(AssetProviderUnavailableError, match="openassetio"):
        adapter.resolve(ref, scope)


def test_persistent_disposable_manager_round_trips_state_without_sdk(tmp_path: Path) -> None:
    store_root = tmp_path / "store"
    v1_file = tmp_path / "chair_v1.usda"
    v1_bytes = b'#usda 1.0\ndef Xform "ChairV1" {}\n'
    v1_file.write_bytes(v1_bytes)

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    tex_ref = AssetReference("openassetio://show/textures/chair_albedo", project_id="show", account_id="acct_a")
    writer = PersistentDisposableAssetManager(store_root)
    seeded = writer.register_version(
        ref,
        v1_file,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata={"dcc_name": "maya"},
    )
    writer.add_relationship(
        ref,
        tex_ref,
        source_version="v001",
        relation_type="uses_texture",
        target_version="v003",
        target_digest=_sha256_bytes(b"albedo"),
    )

    reader = PersistentDisposableAssetManager(store_root)
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP}),
    )
    resolved = reader.resolve(ref, scope, version="v001")
    assert resolved.digest == seeded.digest
    edges = reader.query_relationships(ref, scope, version="v001")
    assert len(edges) == 1
    assert edges[0].target_reference == tex_ref.reference


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_capabilities_and_read_only_unsupported(tmp_path: Path) -> None:
    from openassetio.hostApi import Manager

    store_root = tmp_path / "store"
    rw_adapter = OpenAssetIOAdapter.from_disposable_store(store_root, read_only=False)
    rw_health = rw_adapter.health()
    assert rw_health.status is AssetProviderStatus.READY
    assert rw_health.supports(AssetProviderCapability.READ)
    assert rw_health.supports(AssetProviderCapability.RELATIONSHIP)
    assert rw_health.supports(AssetProviderCapability.PUBLISH)
    assert rw_health.probe_results["manager"] == OPENASSETIO_MANAGER_IDENTIFIER

    ro_manager = create_openassetio_manager(store_root, read_only=True)
    assert ro_manager.hasCapability(Manager.Capability.kResolution)
    assert ro_manager.hasCapability(Manager.Capability.kRelationshipQueries)
    assert not ro_manager.hasCapability(Manager.Capability.kPublishing)
    assert not ro_manager.hasCapability(Manager.Capability.kExistenceQueries)

    ro_adapter = OpenAssetIOAdapter.from_disposable_store(store_root, read_only=True)
    ro_health = ro_adapter.health()
    assert ro_health.status is AssetProviderStatus.READY
    assert ro_health.supports(AssetProviderCapability.READ)
    assert ro_health.supports(AssetProviderCapability.RELATIONSHIP)
    assert not ro_health.supports(AssetProviderCapability.PUBLISH)
    assert ro_health.probe_results["publish"] == "unsupported"

    dummy_file = tmp_path / "cand.usda"
    dummy_file.write_text("#usda 1.0\n", encoding="utf-8")
    req = AssetCandidatePublishRequest(
        ref=AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a"),
        scope=AssetAccessScope(
            project_id="show",
            account_id="acct_a",
            permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
        ),
        source_path=dummy_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="ro-reject-1",
    )
    with pytest.raises(AssetProviderUnavailableError, match="publish"):
        ro_adapter.preflight_publish(req)
    with pytest.raises(AssetProviderUnavailableError, match="publish"):
        ro_adapter.publish_candidate(req)


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_sdk_scope_revocation_expiration_and_secret_rejection(tmp_path: Path) -> None:
    store_root = tmp_path / "store"
    v1_file = tmp_path / "chair_v1.usda"
    v1_bytes = b'#usda 1.0\ndef Xform "ChairV1" {}\n'
    v1_file.write_bytes(v1_bytes)

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    seed = PersistentDisposableAssetManager(store_root)
    seed.register_version(
        ref,
        v1_file,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
    )

    now = 1_700_000_000.0
    adapter = OpenAssetIOAdapter.from_disposable_store(store_root, now_fn=lambda: now)

    # Revoked scope fails with AssetAuthorizationError.
    with pytest.raises(AssetAuthorizationError, match="revoked"):
        adapter.resolve(ref, AssetAccessScope(project_id="show", account_id="acct_a", revoked=True))

    # Expired scope fails with AssetAuthorizationError.
    with pytest.raises(AssetAuthorizationError, match="expired"):
        adapter.resolve(
            ref,
            AssetAccessScope(project_id="show", account_id="acct_a", expires_unix_secs=now - 10.0),
        )

    # Cross-project/cross-account scope fails with AssetScopeDeniedError.
    with pytest.raises(AssetScopeDeniedError):
        adapter.resolve(ref, AssetAccessScope(project_id="other", account_id="acct_a"))

    # Read-only scope (no asset:publish) fails explicitly on publish.
    cand_file = tmp_path / "cand.usda"
    cand_file.write_bytes(b'#usda 1.0\ndef Xform "ChairCand" {}\n')
    read_only_req = AssetCandidatePublishRequest(
        ref=ref,
        scope=AssetAccessScope(project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ})),
        source_path=cand_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="ro-scope-1",
    )
    with pytest.raises(AssetPermissionDeniedError, match="asset:publish"):
        adapter.publish_candidate(read_only_req)

    # Raw credentials placed in OpenAssetIO context.locale are rejected.
    from openassetio.access import ResolveAccess
    from openassetio.trait import TraitsData

    manager = create_openassetio_manager(store_root)
    context = manager.createContext()
    locale = TraitsData()
    locale.addTrait(OPENASSETIO_TRAIT_SCOPE)
    locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "project_id", "show")
    locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "account_id", "acct_a")
    locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "permissions", ASSET_PERMISSION_READ)
    locale.setTraitProperty(OPENASSETIO_TRAIT_SCOPE, "api_token", "must-not-be-accepted")
    context.locale = locale
    errors: list[object] = []
    manager.resolve(
        [manager.createEntityReference(ref.reference)],
        {OPENASSETIO_TRAIT_ASSET},
        ResolveAccess.kRead,
        context,
        lambda _idx, _data: None,
        lambda _idx, err: errors.append(err),
    )
    assert len(errors) == 1
    assert "credential key" in str(errors[0].message).lower()


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_idempotent_publish_stale_head_and_readback(tmp_path: Path) -> None:
    store_root = tmp_path / "store"
    v1_file = tmp_path / "chair_v1.usda"
    cand1_file = tmp_path / "chair_cand1.usda"
    cand2_file = tmp_path / "chair_cand2.usda"
    v1_file.write_bytes(b'#usda 1.0\ndef Xform "ChairV1" {}\n')
    cand1_bytes = b'#usda 1.0\ndef Xform "ChairCand1" {}\n'
    cand2_bytes = b'#usda 1.0\ndef Xform "ChairCand2" {}\n'
    cand1_file.write_bytes(cand1_bytes)
    cand2_file.write_bytes(cand2_bytes)

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    seed = PersistentDisposableAssetManager(store_root)
    seed.register_version(
        ref,
        v1_file,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
    )

    adapter = OpenAssetIOAdapter.from_disposable_store(store_root)
    pub_scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
        expires_unix_secs=time.time() + 3600.0,
    )
    req = AssetCandidatePublishRequest(
        ref=ref,
        scope=pub_scope,
        source_path=cand1_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="cand-key-001",
        metadata={"dcc_name": "blender"},
    )
    preflight = adapter.preflight_publish(req)
    assert preflight.ok is True

    first = adapter.publish_candidate(req)
    assert first.status == "candidate"
    assert first.candidate_revision == 1
    assert first.reused is False
    assert first.digest == _sha256_bytes(cand1_bytes)

    # Idempotent retry returns the same receipt with reused=True.
    retry = adapter.publish_candidate(req)
    assert retry.candidate_revision == first.candidate_revision
    assert retry.digest == first.digest
    assert retry.reused is True

    # Conflicting payload with the same idempotency_key is rejected.
    conflict_key_req = AssetCandidatePublishRequest(
        ref=ref,
        scope=pub_scope,
        source_path=cand2_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="cand-key-001",
    )
    with pytest.raises(AssetProviderValidationError, match="idempotency_key"):
        adapter.publish_candidate(conflict_key_req)

    # Stale head revision fails preflight and register.
    stale_req = AssetCandidatePublishRequest(
        ref=ref,
        scope=pub_scope,
        source_path=cand2_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="cand-key-002",
    )
    stale_pre = adapter.preflight_publish(stale_req)
    assert stale_pre.ok is False
    assert stale_pre.observed_head_revision == 1
    with pytest.raises(AssetSyncConflictError):
        adapter.publish_candidate(stale_req)

    # Directory source_path fails with AssetSyncValidationError instead of IsADirectoryError.
    dir_req = AssetCandidatePublishRequest(
        ref=ref,
        scope=pub_scope,
        source_path=tmp_path,
        expected_head_revision=1,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="dir-reject-1",
    )
    with pytest.raises(AssetSyncValidationError, match="regular file"):
        adapter.preflight_publish(dir_req)

    # Latest remains v001 while cand-r1 is readable independently.
    read_scope = AssetAccessScope(project_id="show", account_id="acct_a")
    assert adapter.resolve(ref, read_scope).exact_version == "v001"
    cand_readback = adapter.resolve(ref, read_scope, version="cand-r1")
    assert cand_readback.digest == _sha256_bytes(cand1_bytes)


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_two_independent_processes_pin_digest_and_readback_candidate(tmp_path: Path) -> None:
    repo_python = Path(__file__).resolve().parent.parent / "python"
    store_root = tmp_path / "store"
    v1_file = tmp_path / "chair_v1.usda"
    v2_file = tmp_path / "chair_v2.usda"
    cand_file = tmp_path / "chair_cand1.usda"
    v1_bytes = b'#usda 1.0\ndef Xform "ChairV1" {}\n'
    v2_bytes = b'#usda 1.0\ndef Xform "ChairV2" {}\n'
    cand_bytes = b'#usda 1.0\ndef Xform "ChairCand1" {}\n'
    v1_file.write_bytes(v1_bytes)
    v2_file.write_bytes(v2_bytes)
    cand_file.write_bytes(cand_bytes)

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    tex_ref = AssetReference("openassetio://show/textures/chair_albedo", project_id="show", account_id="acct_a")
    seed = PersistentDisposableAssetManager(store_root)
    seed.register_version(
        ref,
        v1_file,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata={"dcc_name": "maya"},
    )
    seed.add_relationship(
        ref,
        tex_ref,
        source_version="v001",
        relation_type="uses_texture",
        target_version="v003",
        target_digest=_sha256_bytes(b"albedo"),
    )
    # Advance `latest` to v002 before the two independent SDK processes run.
    seed.advance_latest(
        ref,
        v2_file,
        exact_version="v002",
        format="usda",
        mime="model/vnd.usd.usda+text",
    )

    reader_script = f"""
    import json
    from dcc_mcp_core.runtime.asset_provider import (
        ASSET_PERMISSION_READ,
        ASSET_PERMISSION_RELATIONSHIP,
        AssetAccessScope,
        AssetReference,
        OpenAssetIOAdapter,
    )
    adapter = OpenAssetIOAdapter.from_disposable_store({str(store_root)!r})
    ref = AssetReference({ref.reference!r}, project_id="show", account_id="acct_a")
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({{ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP}}),
    )
    pinned = adapter.resolve(ref, scope, version="v001")
    edges = adapter.query_relationships(ref, scope, version="v001")
    latest = adapter.resolve(ref, scope)
    print(json.dumps({{
        "pinned_version": pinned.exact_version,
        "pinned_digest": pinned.digest,
        "latest_version": latest.exact_version,
        "relation_count": len(edges),
    }}))
    """
    client_a = _run_sdk_subprocess(reader_script, repo_python)
    client_b = _run_sdk_subprocess(reader_script, repo_python)
    assert client_a == client_b
    assert client_a["pinned_version"] == "v001"
    assert client_a["pinned_digest"] == _sha256_bytes(v1_bytes)
    assert client_a["latest_version"] == "v002"
    assert client_a["relation_count"] == 1

    # Process A publishes a candidate via the official SDK.
    publisher_script = f"""
    import json
    from dcc_mcp_core.runtime.asset_provider import (
        ASSET_PERMISSION_PUBLISH,
        ASSET_PERMISSION_READ,
        AssetAccessScope,
        AssetCandidatePublishRequest,
        AssetReference,
        OpenAssetIOAdapter,
    )
    adapter = OpenAssetIOAdapter.from_disposable_store({str(store_root)!r})
    ref = AssetReference({ref.reference!r}, project_id="show", account_id="acct_a")
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({{ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}}),
    )
    req = AssetCandidatePublishRequest(
        ref=ref,
        scope=scope,
        source_path={str(cand_file)!r},
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="xproc-cand-1",
    )
    receipt = adapter.publish_candidate(req)
    print(json.dumps({{
        "candidate_revision": receipt.candidate_revision,
        "digest": receipt.digest,
        "status": receipt.status,
        "reused": receipt.reused,
    }}))
    """
    pub_out = _run_sdk_subprocess(publisher_script, repo_python)
    assert pub_out["candidate_revision"] == 1
    assert pub_out["digest"] == _sha256_bytes(cand_bytes)
    assert pub_out["status"] == "candidate"
    assert pub_out["reused"] is False

    # Process B reads back cand-r1 and confirms `latest` is still v002.
    readback_script = f"""
    import json
    from dcc_mcp_core.runtime.asset_provider import (
        AssetAccessScope,
        AssetReference,
        OpenAssetIOAdapter,
    )
    adapter = OpenAssetIOAdapter.from_disposable_store({str(store_root)!r})
    ref = AssetReference({ref.reference!r}, project_id="show", account_id="acct_a")
    scope = AssetAccessScope(project_id="show", account_id="acct_a")
    cand = adapter.resolve(ref, scope, version="cand-r1")
    latest = adapter.resolve(ref, scope)
    print(json.dumps({{
        "cand_version": cand.exact_version,
        "cand_digest": cand.digest,
        "latest_version": latest.exact_version,
    }}))
    """
    readback_out = _run_sdk_subprocess(readback_script, repo_python)
    assert readback_out["cand_version"] == "cand-r1"
    assert readback_out["cand_digest"] == _sha256_bytes(cand_bytes)
    assert readback_out["latest_version"] == "v002"


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_entry_point_discovery_returns_ready_adapter(tmp_path: Path) -> None:
    store_root = tmp_path / "store"

    class _FakeEntryPoint:
        name = "openassetio"

        def load(self):
            return lambda: OpenAssetIOAdapter.from_disposable_store(store_root)

    factories = discover_asset_provider_factories(entry_points=lambda group: [_FakeEntryPoint()])
    adapter = factories["openassetio"]()
    health = adapter.health()
    assert health.status is AssetProviderStatus.READY
    assert health.provider == "openassetio"


def test_persistent_disposable_manager_ownerless_lock_and_thread_safety(tmp_path: Path) -> None:
    store_root = tmp_path / "store"
    store_root.mkdir(parents=True, exist_ok=True)
    # Pre-create an ownerless lock file simulating a crashed process; OS-backed lock must still proceed.
    (store_root / "_oaio_disposable_state.lock").write_text("stale", encoding="utf-8")

    cand_a = tmp_path / "cand_a.usda"
    cand_b = tmp_path / "cand_b.usda"
    cand_a.write_bytes(b'#usda 1.0\ndef Xform "A" {}\n')
    cand_b.write_bytes(b'#usda 1.0\ndef Xform "B" {}\n')

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )
    manager = PersistentDisposableAssetManager(store_root)
    barrier = threading.Barrier(2)
    results: list[object] = []
    errors: list[BaseException] = []

    def _publish(source: Path, key: str) -> None:
        try:
            barrier.wait(timeout=5.0)
            req = AssetCandidatePublishRequest(
                ref=ref,
                scope=scope,
                source_path=source,
                expected_head_revision=0,
                format="usda",
                mime="model/vnd.usd.usda+text",
                idempotency_key=key,
            )
            results.append(manager.publish_candidate(req))
        except BaseException as exc:
            errors.append(exc)

    t1 = threading.Thread(target=_publish, args=(cand_a, "thr-a"))
    t2 = threading.Thread(target=_publish, args=(cand_b, "thr-b"))
    t1.start()
    t2.start()
    t1.join(timeout=10.0)
    t2.join(timeout=10.0)

    assert len(results) == 1
    assert len(errors) == 1
    assert isinstance(errors[0], AssetSyncConflictError)


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_relationship_identity_and_versioned_publish_readback(tmp_path: Path) -> None:
    store_root = tmp_path / "store"
    v1_file = tmp_path / "chair_v1.usda"
    cand_file = tmp_path / "chair_cand.usda"
    v1_bytes = b'#usda 1.0\ndef Xform "ChairV1" {}\n'
    cand_bytes = b'#usda 1.0\ndef Xform "ChairCand" {}\n'
    v1_file.write_bytes(v1_bytes)
    cand_file.write_bytes(cand_bytes)

    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    target_ref = AssetReference(
        "openassetio://show/textures/chair?variant=red#mesh",
        project_id="show",
        account_id="acct_a",
    )
    seed = PersistentDisposableAssetManager(store_root)
    seed.register_version(ref, v1_file, exact_version="v001", format="usda", mime="model/vnd.usd.usda+text")
    seed.add_relationship(
        ref,
        target_ref,
        source_version="v001",
        relation_type="uses_texture",
        target_version="v003",
        target_digest=_sha256_bytes(b"albedo"),
    )

    adapter = OpenAssetIOAdapter.from_disposable_store(store_root)
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP, ASSET_PERMISSION_PUBLISH}),
    )
    edges = adapter.query_relationships(ref, scope, version="v001")
    assert len(edges) == 1
    assert edges[0].target_reference == target_ref.reference

    # Publishing through a URI carrying ?version=v001 must read back cand-r1's digest, not v001's.
    versioned_ref = AssetReference(
        "openassetio://show/props/chair?version=v001",
        project_id="show",
        account_id="acct_a",
    )
    receipt = adapter.publish_candidate(
        AssetCandidatePublishRequest(
            ref=versioned_ref,
            scope=scope,
            source_path=cand_file,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="versioned-ref-cand-1",
        )
    )
    assert receipt.candidate_revision == 1
    assert receipt.digest == _sha256_bytes(cand_bytes)
    assert receipt.digest != _sha256_bytes(v1_bytes)


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_publish_only_manager_rejected_before_register(tmp_path: Path) -> None:
    from openassetio.hostApi import Manager

    register_calls = 0

    class _PublishOnlyManager:
        def identifier(self) -> str:
            return "org.example.publish_only"

        def hasCapability(self, cap: object) -> bool:
            return cap == Manager.Capability.kPublishing

        def register(self, *_args: object, **_kwargs: object) -> None:
            nonlocal register_calls
            register_calls += 1

    adapter = OpenAssetIOAdapter(manager=_PublishOnlyManager())
    health = adapter.health()
    assert not health.supports(AssetProviderCapability.PUBLISH)
    assert health.probe_results["publish"] == "requires_resolution"

    cand = tmp_path / "cand.usda"
    cand.write_bytes(b"#usda 1.0\n")
    req = AssetCandidatePublishRequest(
        ref=AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a"),
        scope=AssetAccessScope(
            project_id="show",
            account_id="acct_a",
            permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
        ),
        source_path=cand,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="pub-only-1",
    )
    with pytest.raises(AssetProviderUnavailableError, match="asset:read"):
        adapter.publish_candidate(req)
    assert register_calls == 0


@pytest.mark.skipif(not is_openassetio_available(), reason="optional openassetio SDK not installed")
def test_openassetio_identical_root_bytes_preserve_distinct_dependency_revisions(tmp_path: Path) -> None:
    """A root content hash alone cannot identify a relocated USD assembly."""
    root = AssetReference("openassetio://show/prop/root", project_id="show", account_id="acct_a")
    mesh = AssetReference("openassetio://show/prop/mesh", project_id="show", account_id="acct_a")
    store = tmp_path / "store"
    manager = PersistentDisposableAssetManager(store)
    scene = tmp_path / "root.usda"
    scene.write_bytes(b'#usda 1.0\ndef Xform "Prop" (references = @./mesh.usda@</Prop>) {}\n')
    layer = tmp_path / "mesh.usda"
    texture = AssetReference("openassetio://show/prop/grid", project_id="show", account_id="acct_a")
    grid = tmp_path / "grid.png"
    # Synthetic two-by-two RGB checker.
    grid.write_bytes(
        base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAE0lEQVR4nGP4oMElsmofAxADWQAlKgU9pKXOagAAAABJRU5ErkJggg=="
        )
    )
    texture_digest = _sha256_bytes(grid.read_bytes())
    manager.register_version(texture, grid, exact_version="v001", format="png", mime="image/png")
    panel = (Path(__file__).parent / "fixtures/asset-provider/panel.usda").read_bytes()
    layer_digests = {}
    for version, height in (("v001", 1), ("v002", 2)):
        layer.write_bytes(panel.replace(b"(1,1,0), (0,1,0)", f"(1,{height},0), (0,{height},0)".encode("ascii"), 1))
        layer_digests[version] = _sha256_bytes(layer.read_bytes())
        for ref, source in ((root, scene), (mesh, layer)):
            manager.register_version(ref, source, exact_version=version, format="usda", mime="model/vnd.usd.usda+text")
        manager.add_relationship(
            root,
            mesh,
            source_version=version,
            relation_type="uses_geometry",
            target_version=version,
            target_digest=layer_digests[version],
        )
        manager.add_relationship(
            mesh,
            texture,
            source_version=version,
            relation_type="uses_texture",
            target_version="v001",
            target_digest=texture_digest,
        )
    assert layer_digests["v001"] != layer_digests["v002"]
    grid.unlink()
    # Neither consumer may fall back to the producer's last local layer.
    scene.unlink()
    layer.unlink()
    reader = f"""
    import json
    from dcc_mcp_core.runtime.asset_provider import (
        ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP, AssetAccessScope,
        AssetReference, OpenAssetIOAdapter, PersistentDisposableAssetManager,
    )
    from pathlib import Path
    import hashlib
    scope = AssetAccessScope(
        project_id="show", account_id="acct_a",
        permissions=frozenset({{ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP}}),
    )
    sdk = OpenAssetIOAdapter.from_disposable_store({str(store)!r})
    manager = PersistentDisposableAssetManager(Path({str(store)!r}))
    root = AssetReference({root.reference!r}, project_id="show", account_id="acct_a")
    pinned = sdk.resolve(root, scope, version=version)
    edge, = sdk.query_relationships(root, scope, version=pinned.exact_version)
    target = AssetReference(edge.target_reference, project_id="show", account_id="acct_a")
    member = sdk.resolve(target, scope, version=edge.exact_version)
    assert member.digest == edge.digest
    tex_edge, = sdk.query_relationships(target, scope, version=member.exact_version)
    tex = AssetReference(tex_edge.target_reference, project_id="show", account_id="acct_a")
    grid = sdk.resolve(tex, scope, version=tex_edge.exact_version)
    assert grid.digest == tex_edge.digest
    for receipt, name in ((pinned, "root.usda"), (member, "mesh.usda"), (grid, "grid.png")):
        path = manager.materialize(receipt, scope, output)
        path.rename(output / name)
        receipt.verify_materialized(output / name, scope)
    print(json.dumps({{
        "root": pinned.digest,
        "version": member.exact_version,
        "layer": "sha256:" + hashlib.sha256((output / "mesh.usda").read_bytes()).hexdigest(),
    }}))
    """
    for version in ("v001", None):
        output = tmp_path / (version or "latest")
        setup = f"from pathlib import Path\nversion = {version!r}\noutput = Path({str(output)!r})\n"
        result = _run_sdk_subprocess(setup + textwrap.dedent(reader), Path(__file__).resolve().parents[1] / "python")
        expected = version or "v002"
        assert _sha256_bytes((output / "grid.png").read_bytes()) == texture_digest
        assert result == {
            "root": _sha256_bytes((output / "root.usda").read_bytes()),
            "version": expected,
            "layer": layer_digests[expected],
        }
    assert (tmp_path / "v001/root.usda").read_bytes() == (tmp_path / "latest/root.usda").read_bytes()

    scope = AssetAccessScope(project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ}))
    pinned = manager.resolve(mesh, scope, version="v001")
    damaged = tmp_path / "damaged.usda"
    with pytest.raises(AssetProviderValidationError, match="missing"):
        pinned.verify_materialized(damaged, scope)
    damaged.write_bytes((tmp_path / "latest/mesh.usda").read_bytes())
    assert damaged.stat().st_size == pinned.size_bytes
    with pytest.raises(AssetProviderValidationError, match="digest mismatch"):
        pinned.verify_materialized(damaged, scope)
    other = AssetAccessScope(project_id="other", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ}))
    with pytest.raises(AssetScopeDeniedError):
        pinned.verify_materialized(damaged, other)
    pinned.verify_materialized(tmp_path / "v001/mesh.usda", scope)
