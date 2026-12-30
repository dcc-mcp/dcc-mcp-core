from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest

from dcc_mcp_core import AssetManagementProvider
from dcc_mcp_core.asset_sync import AssetSyncConflictError
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_PUBLISH
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_READ
from dcc_mcp_core.runtime.asset_provider import ASSET_PERMISSION_RELATIONSHIP
from dcc_mcp_core.runtime.asset_provider import ASSET_PROVIDER_ENTRY_POINT_GROUP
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
from dcc_mcp_core.runtime.asset_provider import DisabledAssetProvider
from dcc_mcp_core.runtime.asset_provider import LocalAssetManagerProvider
from dcc_mcp_core.runtime.asset_provider import OpenAssetIOAdapter
from dcc_mcp_core.runtime.asset_provider import _scope_channel_id
from dcc_mcp_core.runtime.asset_provider import build_usd_asset_resource_spec
from dcc_mcp_core.runtime.asset_provider import discover_asset_provider_factories
from dcc_mcp_core.usd_resources import build_usd_project_resources


def _sha256_bytes(data: bytes) -> str:
    return f"sha256:{hashlib.sha256(data).hexdigest()}"


def test_capability_declaration_and_disabled_default(tmp_path: Path) -> None:
    disabled = DisabledAssetProvider()
    health = disabled.health()
    assert health.status is AssetProviderStatus.DISABLED
    assert health.capabilities == ()
    assert not health.supports(AssetProviderCapability.READ)

    # Ordinary unmanaged local-path OpenUSD workflow stays unaffected.
    stage = tmp_path / "scene.usda"
    stage.write_text("#usda 1.0\n", encoding="utf-8")
    records = build_usd_project_resources(project_root=tmp_path, stage=stage)
    assert any(record.uri == "openusd://stage" for record in records)

    ref = AssetReference("asset://show/hero_chair", project_id="show", account_id="acct_a")
    scope = AssetAccessScope(project_id="show", account_id="acct_a")
    with pytest.raises(AssetProviderUnavailableError, match="disabled"):
        disabled.resolve(ref, scope)

    manager = LocalAssetManagerProvider(tmp_path / "store")
    m_health = manager.health()
    assert m_health.status is AssetProviderStatus.READY
    assert m_health.supports(AssetProviderCapability.READ)
    assert m_health.supports(AssetProviderCapability.RELATIONSHIP)
    assert m_health.supports(AssetProviderCapability.PUBLISH)
    assert m_health.probe_results == {"read": "pass", "relationship": "pass", "publish": "pass"}


def test_scoped_resolution_task_lock_and_latest_advance(tmp_path: Path) -> None:
    v1_file = tmp_path / "chair_v1.usda"
    v2_file = tmp_path / "chair_v2.usda"
    v1_bytes = b'#usda 1.0\ndef Xform "ChairV1" {}\n'
    v2_bytes = b'#usda 1.0\ndef Xform "ChairV2" {}\n'
    v1_file.write_bytes(v1_bytes)
    v2_file.write_bytes(v2_bytes)

    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("openassetio://show/props/chair", project_id="show", account_id="acct_a")
    tex_ref = AssetReference("openassetio://show/textures/chair_albedo", project_id="show", account_id="acct_a")

    seeded_v1 = manager.register_version(
        ref,
        v1_file,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata={"dcc_name": "maya"},
    )
    assert seeded_v1.digest == _sha256_bytes(v1_bytes)
    assert seeded_v1.file_ref["uri"].startswith("artefact://sha256/")

    manager.add_relationship(
        ref,
        tex_ref,
        source_version="v001",
        relation_type="uses_texture",
        target_version="v003",
        target_digest=_sha256_bytes(b"albedo"),
    )

    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_RELATIONSHIP}),
    )
    initial = manager.resolve(ref, scope)
    task_lock = initial.pin_for_task("task_001")

    # Advance `latest` while task_001 is active.
    seeded_v2 = manager.advance_latest(
        ref,
        v2_file,
        exact_version="v002",
        format="usda",
        mime="model/vnd.usd.usda+text",
    )
    assert seeded_v2.exact_version == "v002"

    # Task lock retains v001 and original SHA-256 digest.
    pinned = manager.resolve(ref, scope, task_lock=task_lock)
    assert pinned.exact_version == "v001"
    assert pinned.digest == _sha256_bytes(v1_bytes)

    # Fresh unpinned read sees v002.
    fresh = manager.resolve(ref, scope)
    assert fresh.exact_version == "v002"
    assert fresh.digest == _sha256_bytes(v2_bytes)

    # Trying to override a locked task with a different version fails explicitly.
    with pytest.raises(AssetProviderValidationError, match="locked to version"):
        manager.resolve(ref, scope, version="v002", task_lock=task_lock)

    # Relationship query respects the pinned task version.
    rels = manager.query_relationships(ref, scope, task_lock=task_lock)
    assert len(rels) == 1
    assert rels[0].target_reference == tex_ref.reference
    assert rels[0].exact_version == "v003"

    # Portable DTO is strictly JSON-safe and contains no local workstation path.
    encoded = json.dumps(pinned.to_dict())
    assert str(tmp_path) not in encoded
    assert "latest" not in pinned.exact_version


def test_account_isolation_and_auth_failures(tmp_path: Path) -> None:
    asset_file = tmp_path / "prop.usda"
    asset_file.write_bytes(b"#usda 1.0\n")

    now = [1000.0]
    manager = LocalAssetManagerProvider(tmp_path / "store", now_fn=lambda: now[0])
    ref = AssetReference("asset://show/prop", project_id="show", account_id="acct_a")
    manager.register_version(ref, asset_file, exact_version="v001", format="usda", mime="model/vnd.usd.usda+text")

    # Second account denied.
    other_account = AssetAccessScope(project_id="show", account_id="acct_b")
    with pytest.raises(AssetScopeDeniedError, match="cannot access"):
        manager.resolve(ref, other_account)

    # Revoked authorization fails explicitly.
    revoked = AssetAccessScope(project_id="show", account_id="acct_a", revoked=True)
    with pytest.raises(AssetAuthorizationError, match="revoked"):
        manager.resolve(ref, revoked)

    # Expired authorization fails explicitly.
    expiring = AssetAccessScope(project_id="show", account_id="acct_a", expires_unix_secs=999.0)
    with pytest.raises(AssetAuthorizationError, match="expired"):
        manager.resolve(ref, expiring)

    # Read permission never grants publish.
    read_only = AssetAccessScope(project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ}))
    req = AssetCandidatePublishRequest(
        ref=ref,
        scope=read_only,
        source_path=asset_file,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="pub-read-only",
    )
    with pytest.raises(AssetPermissionDeniedError, match="asset:publish"):
        manager.publish_candidate(req)


def test_portable_dto_rejects_paths_secrets_and_mutable_aliases(tmp_path: Path) -> None:
    with pytest.raises(AssetProviderValidationError, match="local path"):
        AssetReference("C:\\studio\\asset.usd", project_id="show", account_id="acct_a")
    with pytest.raises(AssetProviderValidationError, match="local path"):
        AssetReference("/studio/asset.usd", project_id="show", account_id="acct_a")
    with pytest.raises(AssetProviderValidationError, match="local path"):
        AssetReference("file:///studio/asset.usd", project_id="show", account_id="acct_a")

    asset_file = tmp_path / "prop.usda"
    asset_file.write_bytes(b"#usda 1.0\n")
    ref = AssetReference("asset://show/prop", project_id="show", account_id="acct_a")
    manager = LocalAssetManagerProvider(tmp_path / "store")

    with pytest.raises(AssetProviderValidationError, match="immutable"):
        manager.register_version(ref, asset_file, exact_version="latest", format="usda", mime="model/vnd.usd.usda+text")

    with pytest.raises(AssetProviderValidationError, match="credential key"):
        manager.register_version(
            ref,
            asset_file,
            exact_version="v001",
            format="usda",
            mime="model/vnd.usd.usda+text",
            metadata={"api_key": "should-fail"},
        )

    with pytest.raises(AssetProviderValidationError, match="local filesystem path"):
        manager.register_version(
            ref,
            asset_file,
            exact_version="v001",
            format="usda",
            mime="model/vnd.usd.usda+text",
            metadata={"source": str(asset_file)},
        )


def test_candidate_publish_idempotency_conflict_and_backend_failure(tmp_path: Path) -> None:
    source = tmp_path / "chair_edit.usda"
    original_bytes = b'#usda 1.0\ndef Xform "EditedChair" {}\n'
    source.write_bytes(original_bytes)

    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("asset://show/chair", project_id="show", account_id="acct_a")
    publish_scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )

    req = AssetCandidatePublishRequest(
        ref=ref,
        scope=publish_scope,
        source_path=source,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="idem-001",
        metadata={"dcc_name": "houdini"},
    )
    preflight = manager.preflight_publish(req)
    assert preflight.ok is True
    assert preflight.observed_head_revision == 0

    receipt = manager.publish_candidate(req)
    assert receipt.status == "candidate"
    assert receipt.preflight_passed is True
    assert receipt.reused is False
    assert receipt.candidate_revision == 1
    assert receipt.digest == _sha256_bytes(original_bytes)
    assert receipt.file_ref["uri"].startswith("artefact://sha256/")

    # Source file is never mutated in place.
    assert source.read_bytes() == original_bytes

    # Retry with the same idempotency_key returns existing receipt without duplicate revision.
    retry = manager.publish_candidate(req)
    assert retry.reused is True
    assert retry.candidate_revision == 1
    assert retry.digest == receipt.digest

    # Reusing the same idempotency key with modified payload fails explicitly.
    other_source = tmp_path / "chair_other.usda"
    other_source.write_bytes(b'#usda 1.0\ndef Xform "Different" {}\n')
    bad_retry = AssetCandidatePublishRequest(
        ref=ref,
        scope=publish_scope,
        source_path=other_source,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="idem-001",
    )
    with pytest.raises(AssetProviderValidationError, match="idempotency_key"):
        manager.publish_candidate(bad_retry)

    # Stale expected_head_revision fails preflight honestly and raises AssetSyncConflictError on publish.
    stale_req = AssetCandidatePublishRequest(
        ref=ref,
        scope=publish_scope,
        source_path=other_source,
        expected_head_revision=0,
        format="usda",
        mime="model/vnd.usd.usda+text",
        idempotency_key="idem-stale",
    )
    stale_preflight = manager.preflight_publish(stale_req)
    assert stale_preflight.ok is False
    assert stale_preflight.observed_head_revision == 1
    assert stale_preflight.expected_head_revision == 0
    assert stale_preflight.reason == "head is revision 1, expected 0"
    with pytest.raises(AssetSyncConflictError, match="head is revision 1, expected 0"):
        manager.publish_candidate(stale_req)

    # Reusing the same idempotency_key with changed format, mime, or metadata fails explicitly.
    for bad_kwargs in (
        {"format": "usdc", "mime": "model/vnd.usd.usda+text", "metadata": {"dcc_name": "houdini"}},
        {"format": "usda", "mime": "model/vnd.usd.usdc+binary", "metadata": {"dcc_name": "houdini"}},
        {"format": "usda", "mime": "model/vnd.usd.usda+text", "metadata": {"dcc_name": "maya"}},
    ):
        changed_meta_retry = AssetCandidatePublishRequest(
            ref=ref,
            scope=publish_scope,
            source_path=source,
            expected_head_revision=0,
            idempotency_key="idem-001",
            **bad_kwargs,
        )
        with pytest.raises(AssetProviderValidationError, match="idempotency_key"):
            manager.publish_candidate(changed_meta_retry)

    # Backend failures are reported honestly.
    manager.set_backend_error("connection refused")
    assert manager.health().status is AssetProviderStatus.DEGRADED
    with pytest.raises(AssetProviderUnavailableError, match="connection refused"):
        manager.resolve(ref, publish_scope, version="cand-r1")


def test_scope_channel_id_collision_resistance_and_max_length(tmp_path: Path) -> None:
    ch_a = _scope_channel_id("a__b", "c")
    ch_b = _scope_channel_id("a", "b__c")
    assert ch_a != ch_b
    assert len(f"cand__{ch_a}") <= 128

    asset_a = tmp_path / "a.usda"
    asset_b = tmp_path / "b.usda"
    asset_a.write_bytes(b'#usda 1.0\ndef Xform "A" {}\n')
    asset_b.write_bytes(b'#usda 1.0\ndef Xform "B" {}\n')

    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref_a = AssetReference("asset://shared/prop", project_id="a__b", account_id="c")
    ref_b = AssetReference("asset://shared/prop", project_id="a", account_id="b__c")
    scope_a = AssetAccessScope(
        project_id="a__b",
        account_id="c",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )
    scope_b = AssetAccessScope(
        project_id="a",
        account_id="b__c",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )

    rec_a = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=ref_a,
            scope=scope_a,
            source_path=asset_a,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="cand-a",
        )
    )
    rec_b = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=ref_b,
            scope=scope_b,
            source_path=asset_b,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="cand-b",
        )
    )
    assert rec_a.candidate_revision == 1
    assert rec_b.candidate_revision == 1

    # Maximum-length (128-char) project_id and account_id stay within FileAssetSyncStore limits.
    long_project = "p" * 128
    long_account = "a" * 128
    long_ch = _scope_channel_id(long_project, long_account)
    assert len(f"cand__{long_ch}") <= 128
    long_ref = AssetReference("asset://long/prop", project_id=long_project, account_id=long_account)
    long_scope = AssetAccessScope(
        project_id=long_project,
        account_id=long_account,
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )
    long_rec = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=long_ref,
            scope=long_scope,
            source_path=asset_a,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="cand-long",
        )
    )
    assert long_rec.candidate_revision == 1


def test_resolve_strips_whitespace_around_mutable_alias(tmp_path: Path) -> None:
    v1_file = tmp_path / "v1.usda"
    v2_file = tmp_path / "v2.usda"
    v1_file.write_bytes(b'#usda 1.0\ndef Xform "V1" {}\n')
    v2_file.write_bytes(b'#usda 1.0\ndef Xform "V2" {}\n')

    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("asset://show/alias_prop", project_id="show", account_id="acct_a")
    scope = AssetAccessScope(project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ}))

    manager.register_version(ref, v1_file, exact_version="v001", format="usda", mime="model/vnd.usd.usda+text")
    manager.advance_latest(ref, v2_file, exact_version="v002", format="usda", mime="model/vnd.usd.usda+text")

    assert manager.resolve(ref, scope, version="latest").exact_version == "v002"
    assert manager.resolve(ref, scope, version=" latest ").exact_version == "v002"
    assert manager.resolve(ref, scope, version="  HEAD  ").exact_version == "v002"


def test_dual_client_read_publish_reread_with_openusd_route(tmp_path: Path) -> None:
    seed_file = tmp_path / "hero_v1.usda"
    seed_file.write_bytes(b'#usda 1.0\ndef Xform "HeroV1" {}\n')
    edit_file = tmp_path / "hero_cand.usda"
    edit_bytes = b'#usda 1.0\ndef Xform "HeroCandidate" {}\n'
    edit_file.write_bytes(edit_bytes)

    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("asset://show/hero", project_id="show", account_id="acct_a")
    manager.register_version(ref, seed_file, exact_version="v001", format="usda", mime="model/vnd.usd.usda+text")

    # Client 1: standalone CLI/MCP-style client reads v001 and publishes a candidate revision.
    cli_scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )
    cli_read = manager.resolve(ref, cli_scope)
    assert cli_read.exact_version == "v001"

    receipt = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=ref,
            scope=cli_scope,
            source_path=edit_file,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="cli-cand-1",
            metadata={"client": "cli-mcp"},
        )
    )
    assert receipt.status == "candidate"
    assert str(tmp_path) not in json.dumps(receipt.to_dict())

    # Client 2: native DCC/OpenUSD route rereads the pinned candidate revision and exposes it via usd_resources.
    usd_scope = AssetAccessScope(project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ}))
    reread = manager.resolve(ref, usd_scope, version=f"cand-r{receipt.candidate_revision}")
    assert reread.digest == _sha256_bytes(edit_bytes)
    assert reread.file_ref["uri"] == receipt.file_ref["uri"]

    materialized = manager.materialize(reread, usd_scope, tmp_path / "consumer_root", subfolder="inputs")
    assert materialized.read_bytes() == edit_bytes

    usd_spec = build_usd_asset_resource_spec(reread)
    resources = build_usd_project_resources(project_root=tmp_path / "usd_project", assets=[usd_spec])
    asset_entry = next(r for r in resources if r.kind == "asset")
    assert asset_entry.file_ref["uri"] == receipt.file_ref["uri"]
    assert asset_entry.metadata["managed_reference"] == ref.reference
    assert asset_entry.metadata["exact_version"] == f"cand-r{receipt.candidate_revision}"
    assert asset_entry.metadata["digest"] == receipt.digest
    assert asset_entry.path is None


def test_openassetio_adapter_and_entry_point_discovery_are_lazy() -> None:
    adapter = OpenAssetIOAdapter()
    health = adapter.health()
    assert health.provider == "openassetio"
    assert health.status in {AssetProviderStatus.DISABLED, AssetProviderStatus.DEGRADED}

    class EntryPoint:
        name = "openassetio"

        def load(self):
            return lambda **_kwargs: DisabledAssetProvider()

    seen = []

    def entry_points(*, group):
        seen.append(group)
        return [EntryPoint()]

    factories = discover_asset_provider_factories(entry_points=entry_points)
    assert seen == [ASSET_PROVIDER_ENTRY_POINT_GROUP]
    assert factories["openassetio"]().health().status is AssetProviderStatus.DISABLED
    assert AssetManagementProvider.__name__ == "AssetManagementProvider"


def test_metadata_snapshot_isolation_and_version_conflict_guards(tmp_path: Path) -> None:
    source = tmp_path / "prop.usda"
    source.write_bytes(b'#usda 1.0\ndef Xform "Prop" {}\n')
    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("asset://show/prop", project_id="show", account_id="acct_a")
    read_scope = AssetAccessScope(
        project_id="show", account_id="acct_a", permissions=frozenset({ASSET_PERMISSION_READ})
    )

    caller_meta = {"variant": {"label": "before"}, "tags": ["hero"]}
    seeded = manager.register_version(
        ref,
        source,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata=caller_meta,
    )
    caller_meta["variant"]["label"] = "after-caller"
    caller_meta["tags"].append("mutated")
    seeded.metadata["variant"]["label"] = "after-receipt"

    reread = manager.resolve(ref, read_scope, version="v001")
    assert reread.metadata["variant"]["label"] == "before"
    assert reread.metadata["tags"] == ["hero"]

    # Identical bytes with a new logical version and metadata preserve the new metadata.
    seeded_v2 = manager.register_version(
        ref,
        source,
        exact_version="v002",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata={"variant": {"label": "v2"}},
    )
    assert seeded_v2.exact_version == "v002"
    assert seeded_v2.metadata["variant"]["label"] == "v2"
    assert manager.resolve(ref, read_scope, version="v002").metadata["variant"]["label"] == "v2"

    # Conflicting re-registration for an existing exact_version is rejected; identical re-registration is allowed.
    with pytest.raises(AssetProviderValidationError, match="already registered"):
        manager.register_version(
            ref,
            source,
            exact_version="v001",
            format="usda",
            mime="model/vnd.usd.usda+text",
            metadata={"variant": {"label": "conflict"}},
        )
    assert (
        manager.register_version(
            ref,
            source,
            exact_version="v001",
            format="usda",
            mime="model/vnd.usd.usda+text",
            metadata={"variant": {"label": "before"}, "tags": ["hero"]},
            set_as_latest=False,
        ).exact_version
        == "v001"
    )

    # Reserved candidate version labels cannot be seeded directly.
    with pytest.raises(AssetProviderValidationError, match="reserved"):
        manager.register_version(
            ref,
            source,
            exact_version="cand-r1",
            format="usda",
            mime="model/vnd.usd.usda+text",
        )


def test_identical_byte_candidates_preserve_metadata_and_revisions(tmp_path: Path) -> None:
    source = tmp_path / "same.usda"
    source.write_bytes(b'#usda 1.0\ndef Xform "Same" {}\n')
    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref = AssetReference("asset://show/same_bytes", project_id="show", account_id="acct_a")
    scope = AssetAccessScope(
        project_id="show",
        account_id="acct_a",
        permissions=frozenset({ASSET_PERMISSION_READ, ASSET_PERMISSION_PUBLISH}),
    )

    first = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=ref,
            scope=scope,
            source_path=source,
            expected_head_revision=0,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="same-1",
            metadata={"note": "first"},
        )
    )
    second = manager.publish_candidate(
        AssetCandidatePublishRequest(
            ref=ref,
            scope=scope,
            source_path=source,
            expected_head_revision=1,
            format="usda",
            mime="model/vnd.usd.usda+text",
            idempotency_key="same-2",
            metadata={"note": "second"},
        )
    )
    assert first.candidate_revision == 1
    assert second.candidate_revision == 2
    assert second.base_revision == 1
    assert manager.resolve(ref, scope, version="cand-r1").metadata["note"] == "first"
    assert manager.resolve(ref, scope, version="cand-r2").metadata["note"] == "second"


def test_usd_asset_spec_preserves_identity_and_unique_uri(tmp_path: Path) -> None:
    source = tmp_path / "hero.usda"
    source.write_bytes(b'#usda 1.0\ndef Xform "Hero" {}\n')
    manager = LocalAssetManagerProvider(tmp_path / "store")
    ref_a = AssetReference("asset://show/hero_a", project_id="show", account_id="acct_a")
    ref_b = AssetReference("asset://show/hero_b", project_id="show", account_id="acct_a")

    res_a = manager.register_version(
        ref_a,
        source,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
        metadata={
            "managed_reference": "asset://spoofed/ref",
            "project_id": "spoofed",
            "account_id": "spoofed",
            "exact_version": "v999",
            "digest": "sha256:" + "0" * 64,
            "dcc_name": "maya",
        },
    )
    res_b = manager.register_version(
        ref_b,
        source,
        exact_version="v001",
        format="usda",
        mime="model/vnd.usd.usda+text",
    )

    spec_a = build_usd_asset_resource_spec(res_a)
    spec_b = build_usd_asset_resource_spec(res_b)
    assert spec_a["uri"] != spec_b["uri"]
    assert spec_a["metadata"]["managed_reference"] == ref_a.reference
    assert spec_a["metadata"]["project_id"] == "show"
    assert spec_a["metadata"]["account_id"] == "acct_a"
    assert spec_a["metadata"]["exact_version"] == "v001"
    assert spec_a["metadata"]["digest"] == res_a.digest
    assert spec_a["metadata"]["dcc_name"] == "maya"


def test_discover_asset_provider_factories_handles_missing_metadata_backport(monkeypatch: pytest.MonkeyPatch) -> None:
    real_import = __import__

    def fake_import(name, *args, **kwargs):
        if name in {"importlib.metadata", "importlib_metadata"} or (
            name == "importlib" and args and len(args) >= 3 and args[2] and "metadata" in args[2]
        ):
            raise ImportError(f"missing {name}")
        return real_import(name, *args, **kwargs)

    monkeypatch.setattr("builtins.__import__", fake_import)
    with pytest.raises(AssetProviderUnavailableError, match="importlib-metadata"):
        discover_asset_provider_factories()
