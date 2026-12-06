"""Tests for the Windows Authenticode signing and verification gate."""

from __future__ import annotations

import base64
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import sys
import zipfile

import pytest

REPO_ROOT = Path(__file__).resolve().parents[1]
MODULE_PATH = REPO_ROOT / "scripts" / "release" / "windows_authenticode.py"
_SPEC = importlib.util.spec_from_file_location("windows_authenticode", MODULE_PATH)
assert _SPEC is not None and _SPEC.loader is not None
auth = importlib.util.module_from_spec(_SPEC)
sys.modules["windows_authenticode"] = auth
_SPEC.loader.exec_module(auth)


def _der(tag: int, value: bytes) -> bytes:
    """Wrap a value in a single-byte-length DER TLV."""
    assert len(value) < 128
    return bytes([tag, len(value)]) + value


def _build_signed_pe(path: Path, *, timestamp_oid: bytes | None) -> Path:
    """Build a minimal PE with a WIN_CERTIFICATE table for protocol tests.

    The counter-signature attribute is encoded as a DER SET containing a
    SEQUENCE whose first element is the timestamp OID, mirroring a real
    PKCS#7 unsigned attribute so the structural parser can classify it.
    ``timestamp_oid=None`` produces a signature with no timestamp attribute.
    """
    # DOS header with e_lfanew at 0x3C pointing to the PE header.
    data = bytearray(b"MZ" + b"\x00" * 0x3E)
    pe_offset = 0x80
    struct.pack_into("<I", data, 0x3C, pe_offset)
    data.extend(b"\x00" * (pe_offset - len(data)))
    data.extend(b"PE\x00\x00")  # signature
    coff = pe_offset + 4
    data.extend(struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, 0, 0))  # COFF header (20 bytes)
    magic_offset = coff + 20
    data.extend(b"\x00" * 2)  # make room for the optional header magic
    struct.pack_into("<H", data, magic_offset, 0x20B)  # PE32+ optional header magic
    optional = coff + 24
    # NumberOfRvaAndSizes lives at optional+108 for PE32+.
    count_offset = optional + 108
    data.extend(b"\x00" * (count_offset + 4 - len(data)))
    struct.pack_into("<I", data, count_offset, 16)
    security = count_offset + 4 + 4 * 8  # directory index 4
    data.extend(b"\x00" * (security + 8 - len(data)))

    # PKCS#7 ContentInfo SEQUENCE with an optional counter-signature
    # attribute: SET { SEQUENCE { OID(timestamp), SET {} } }.
    attr_value = _der(0x06, timestamp_oid) + _der(0x31, b"") if timestamp_oid is not None else b""
    attr = _der(0x31, _der(0x30, attr_value))
    payload = _der(0x30, attr)
    cert_length = 8 + len(payload)
    table_offset = len(data)
    struct.pack_into("<II", data, security, table_offset, cert_length)
    # WIN_CERTIFICATE: dwLength, wRevision=0x0200, wCertificateType=0x0002.
    data.extend(struct.pack("<IHH", cert_length, 0x0200, 0x0002))
    data.extend(payload)
    path.write_bytes(bytes(data))
    return path


def _record_line(member: str, data: bytes) -> str:
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")
    return f"{member},sha256={digest},{len(data)}"


def _build_synthetic_wheel(tmp_path: Path, *, include_pe: bool = True) -> Path:
    wheel_path = tmp_path / "dcc_mcp_core-0.22.5-cp38-abi3-win_amd64.whl"
    files = {
        "dcc_mcp_core/__init__.py": b'__version__ = "0.22.5"\n',
        "dcc_mcp_core-0.22.5.dist-info/METADATA": b"Metadata-Version: 2.1\nName: dcc-mcp-core\nVersion: 0.22.5\n",
        "dcc_mcp_core-0.22.5.dist-info/WHEEL": b"Wheel-Version: 1.0\nRoot-Is-Purelib: false\nTag: cp38-abi3-win_amd64\n",
    }
    if include_pe:
        files["dcc_mcp_core/_core.pyd"] = b"MZ-unsigned-pe-bytes"

    record_lines = [_record_line(name, payload) for name, payload in sorted(files.items())]
    record_lines.append("dcc_mcp_core-0.22.5.dist-info/RECORD,,")
    files["dcc_mcp_core-0.22.5.dist-info/RECORD"] = ("\n".join(record_lines) + "\n").encode("utf-8")

    with zipfile.ZipFile(wheel_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, payload in files.items():
            zf.writestr(name, payload)
    return wheel_path


def test_resolve_provider_config_none_when_unconfigured() -> None:
    assert auth.resolve_provider_config({}) is None


def test_resolve_provider_config_detects_azure_and_pfx() -> None:
    az = auth.resolve_provider_config(
        {
            "AZURE_SIGNING_ENDPOINT": "https://eus.codesigning.azure.net",
            "AZURE_SIGNING_ACCOUNT": "dcc-mcp-signing",
            "AZURE_SIGNING_PROFILE": "public-trust",
            "WINDOWS_SIGNING_PUBLISHER": "CN=DCC-MCP",
        }
    )
    assert az is not None
    assert az.provider == "azure-trusted-signing"
    assert az.publisher == "CN=DCC-MCP"
    assert az.timestamp_url == auth.AZURE_TIMESTAMP_URL

    pfx = auth.resolve_provider_config(
        {
            "WINDOWS_SIGNING_PFX_BASE64": "AQID",
            "WINDOWS_SIGNING_PFX_PASSWORD": "super-secret-value",
        }
    )
    assert pfx is not None
    assert pfx.provider == "pfx"
    assert pfx.timestamp_url == auth.DEFAULT_TIMESTAMP_URL


def test_resolve_provider_config_rejects_incomplete_provider_without_leaking_secrets() -> None:
    with pytest.raises(auth.SigningConfigurationError, match="WINDOWS_SIGNING_PFX_PASSWORD"):
        auth.resolve_provider_config(
            {
                "WINDOWS_SIGNING_PROVIDER": "pfx",
                "WINDOWS_SIGNING_PFX_BASE64": "SECRET_BYTES_SHOULD_NOT_LEAK",
            }
        )


def test_no_secret_path_skips_in_pr_ci_and_fails_closed_in_release(tmp_path: Path) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    pr_result = auth.sign_and_verify_wheel(wheel_path, None, require_signing=False)
    assert pr_result["signed_verified"] is False
    assert pr_result["pe_count"] == 1

    with pytest.raises(auth.MissingSigningIdentityError, match="no approved Windows publisher identity"):
        auth.sign_and_verify_wheel(wheel_path, None, require_signing=True)

    exe_path = tmp_path / "dcc-mcp-server.exe"
    exe_path.write_bytes(b"MZ-unsigned")
    assert auth.sign_and_verify_pe(exe_path, None, require_signing=False)["signed_verified"] is False
    with pytest.raises(auth.MissingSigningIdentityError, match="no approved Windows publisher identity"):
        auth.sign_and_verify_pe(exe_path, None, require_signing=True)


def test_sign_wheel_updates_record_and_verifies_pes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    config = auth.SigningProviderConfig(
        provider="azure-trusted-signing",
        timestamp_url=auth.AZURE_TIMESTAMP_URL,
        publisher="CN=DCC-MCP",
    )

    def fake_sign(paths: list[Path], _cfg: auth.SigningProviderConfig) -> None:
        for p in paths:
            p.write_bytes(p.read_bytes() + b"-signed-authenticode")

    def fake_verify(
        path: Path,
        *,
        expected_publisher: str | None = None,
        expected_thumbprint: str | None = None,
        require_timestamp: bool = True,
        require_identity: bool = False,
    ) -> auth.PeSignatureStatus:
        assert b"-signed-authenticode" in path.read_bytes()
        assert expected_publisher == "CN=DCC-MCP"
        assert require_timestamp is True
        assert require_identity is False
        return auth.PeSignatureStatus(
            path=str(path),
            status="Valid",
            status_message="Signature verified.",
            signer_subject="CN=DCC-MCP, O=DCC-MCP",
            signer_thumbprint="AABBCCDD",
            has_timestamp=True,
            timestamp_protocol=auth.RFC3161_PROTOCOL,
        )

    monkeypatch.setattr(auth, "sign_pe_files", fake_sign)
    monkeypatch.setattr(auth, "verify_pe_signature", fake_verify)

    result = auth.sign_and_verify_wheel(wheel_path, config, require_signing=True)
    assert result["signed_verified"] is True
    assert result["pe_count"] == 1
    assert auth.verify_wheel_record(wheel_path) == []


def test_verify_wheel_rejects_tampered_record(tmp_path: Path) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    tampered = tmp_path / "tampered.whl"
    with zipfile.ZipFile(wheel_path, "r") as src, zipfile.ZipFile(tampered, "w") as dst:
        for info in src.infolist():
            data = src.read(info.filename)
            if info.filename == "dcc_mcp_core/_core.pyd":
                data = b"MZ-tampered-after-record"
            dst.writestr(info, data)

    with pytest.raises(auth.SignatureVerificationError, match="digest"):
        auth.verify_wheel(tampered, require_signing=False)


def _fake_powershell(monkeypatch: pytest.MonkeyPatch, payload: dict[str, object]) -> None:
    monkeypatch.setattr(auth, "_run_powershell_json", lambda _s: payload)


def test_verify_pe_signature_rejects_unsigned_untrusted_and_untimestamped(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pe_path = tmp_path / "_core.pyd"
    pe_path.write_bytes(b"MZ")

    _fake_powershell(
        monkeypatch,
        {
            "Status": "NotSigned",
            "StatusMessage": "The file is not signed.",
            "SignerSubject": None,
            "SignerThumbprint": None,
            "HasTimestamp": False,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="NotSigned"):
        auth.verify_pe_signature(pe_path)

    _fake_powershell(
        monkeypatch,
        {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=DCC-MCP",
            "SignerThumbprint": "AABBCC",
            "HasTimestamp": False,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="timestamp"):
        auth.verify_pe_signature(pe_path, require_timestamp=True)

    _fake_powershell(
        monkeypatch,
        {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=Other",
            "SignerThumbprint": "AABBCC",
            "HasTimestamp": True,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="signer subject"):
        auth.verify_pe_signature(pe_path, expected_publisher="CN=DCC-MCP")


def test_timestamp_protocol_classification_parses_der() -> None:
    """Only structurally parsed DER OIDs count as a timestamp attribute."""
    rfc3161_oid = bytes.fromhex("2b060104018237030301")
    legacy_oid = bytes.fromhex("2b060104018237030201")
    rfc_attr = _der(0x30, _der(0x06, rfc3161_oid))
    legacy_attr = _der(0x30, _der(0x06, legacy_oid))
    assert auth.classify_timestamp_protocol(rfc_attr) == auth.RFC3161_PROTOCOL
    assert auth.classify_timestamp_protocol(legacy_attr) == auth.LEGACY_TIMESTAMP_PROTOCOL
    # Raw bytes that merely contain the OID pattern are not a DER attribute.
    assert auth.classify_timestamp_protocol(b"prefix" + rfc3161_oid + b"tail") == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_protocol(b"no timestamp token here") == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_protocol(b"") == auth.UNKNOWN_TIMESTAMP_PROTOCOL


def _pkcs7_with_timestamp(timestamp_oid: bytes | None) -> bytes:
    """Build a PKCS#7-like ContentInfo with a counter-signature attribute.

    Mirrors the nesting that Windows produces: ContentInfo SEQUENCE ->
    SignedData SEQUENCE -> SignerInfos SET -> SignerInfo SEQUENCE ->
    unsignedAttrs [0] -> Attribute SEQUENCE -> OID. The other OIDs are
    ordinary PKCS#7 identifiers that must not be mistaken for a timestamp.
    """
    signed_data_oid = bytes.fromhex("2a864886f70d010702")  # id-signedData
    data_oid = bytes.fromhex("2a864886f70d010701")  # id-data
    attr = b""
    if timestamp_oid is not None:
        # Attribute ::= SEQUENCE { attrType OID, attrValues SET { ... } }
        attr = _der(0x30, _der(0x06, timestamp_oid) + _der(0x31, b""))
    signer_info = _der(0x30, _der(0x06, data_oid) + _der(0xA0, attr))
    signer_infos = _der(0x31, signer_info)
    signed_data = _der(0x30, _der(0x06, data_oid) + signer_infos)
    content_info = _der(0x30, _der(0x06, signed_data_oid) + _der(0xA0, signed_data))
    return content_info


def test_timestamp_protocol_parses_nested_pkcs7_attribute() -> None:
    """The gate reads the OID of the signature's counter-signature attribute."""
    rfc3161_oid = bytes.fromhex("2b060104018237030301")
    legacy_oid = bytes.fromhex("2b060104018237030201")
    assert auth.classify_timestamp_protocol(_pkcs7_with_timestamp(rfc3161_oid)) == auth.RFC3161_PROTOCOL
    assert auth.classify_timestamp_protocol(_pkcs7_with_timestamp(legacy_oid)) == auth.LEGACY_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_protocol(_pkcs7_with_timestamp(None)) == auth.UNKNOWN_TIMESTAMP_PROTOCOL


def test_pe_timestamp_protocol_reads_signed_pe_structure(tmp_path: Path) -> None:
    """Regression: both timestamp formats must be distinguishable from a real PE layout."""
    rfc3161_oid = bytes.fromhex("2b060104018237030301")
    legacy_oid = bytes.fromhex("2b060104018237030201")
    rfc = _build_signed_pe(tmp_path / "rfc3161.pyd", timestamp_oid=rfc3161_oid)
    legacy = _build_signed_pe(tmp_path / "legacy.pyd", timestamp_oid=legacy_oid)
    no_ts = _build_signed_pe(tmp_path / "untimestamped.pyd", timestamp_oid=None)
    assert auth.pe_timestamp_protocol(rfc) == auth.RFC3161_PROTOCOL
    assert auth.pe_timestamp_protocol(legacy) == auth.LEGACY_TIMESTAMP_PROTOCOL
    assert auth.pe_timestamp_protocol(no_ts) == auth.UNKNOWN_TIMESTAMP_PROTOCOL


def test_release_verification_requires_publisher_and_thumbprint(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pe_path = _build_signed_pe(
        tmp_path / "_core.pyd", timestamp_oid=bytes.fromhex("2b060104018237030301")
    )
    _fake_powershell(
        monkeypatch,
        {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=DCC-MCP, O=DCC-MCP",
            "SignerThumbprint": "AA BB CC DD",
            "HasTimestamp": True,
        },
    )
    # require_identity fails closed unless both anchors are configured.
    with pytest.raises(auth.SignatureVerificationError, match="requires an exact publisher"):
        auth.verify_pe_signature(pe_path, require_identity=True)
    with pytest.raises(auth.SignatureVerificationError, match="requires an exact publisher"):
        auth.verify_pe_signature(pe_path, expected_publisher="CN=DCC-MCP", require_identity=True)

    status = auth.verify_pe_signature(
        pe_path,
        expected_publisher="cn=dcc-mcp, o=dcc-mcp",
        expected_thumbprint="aabbccdd",
        require_identity=True,
    )
    assert status.timestamp_protocol == auth.RFC3161_PROTOCOL


def test_release_verification_rejects_substring_publisher_and_wrong_thumbprint(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pe_path = _build_signed_pe(
        tmp_path / "_core.pyd", timestamp_oid=bytes.fromhex("2b060104018237030301")
    )
    _fake_powershell(
        monkeypatch,
        {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=DCC-MCP-Evil, O=Attacker",
            "SignerThumbprint": "AABBCCDD",
            "HasTimestamp": True,
        },
    )
    # A substring of the signer subject must not pass as an exact match.
    with pytest.raises(auth.SignatureVerificationError, match="exactly match"):
        auth.verify_pe_signature(
            pe_path,
            expected_publisher="CN=DCC-MCP",
            expected_thumbprint="AABBCCDD",
            require_identity=True,
        )
    with pytest.raises(auth.SignatureVerificationError, match="thumbprint"):
        auth.verify_pe_signature(
            pe_path,
            expected_publisher="CN=DCC-MCP-Evil, O=Attacker",
            expected_thumbprint="FFFFFFFF",
            require_identity=True,
        )


def test_release_verification_requires_rfc3161_counter_signature(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Both timestamp certificates carry the same EKU, so only the embedded
    # counter-signature OID can prove RFC 3161. A legacy Authenticode
    # timestamp must be rejected by the release gate.
    legacy = _build_signed_pe(
        tmp_path / "legacy.pyd", timestamp_oid=bytes.fromhex("2b060104018237030201")
    )
    unknown = _build_signed_pe(tmp_path / "unknown.pyd", timestamp_oid=None)
    for pe_path in (legacy, unknown):
        _fake_powershell(
            monkeypatch,
            {
                "Status": "Valid",
                "StatusMessage": "Signature verified.",
                "SignerSubject": "CN=DCC-MCP",
                "SignerThumbprint": "AABBCCDD",
                "HasTimestamp": True,
            },
        )
        with pytest.raises(auth.SignatureVerificationError, match="RFC 3161"):
            auth.verify_pe_signature(
                pe_path,
                expected_publisher="CN=DCC-MCP",
                expected_thumbprint="AABBCCDD",
                require_identity=True,
            )


@pytest.mark.skipif(sys.platform != "win32", reason="Windows Authenticode API is Windows-only")
def test_windows_native_get_authenticodesignature_rejects_unsigned_file(tmp_path: Path) -> None:
    unsigned_pe = tmp_path / "_core.pyd"
    unsigned_pe.write_bytes(b"MZ" + b"\x00" * 64)
    with pytest.raises(auth.SignatureVerificationError):
        auth.verify_pe_signature(unsigned_pe)


def _signing_env_names(job: dict[str, object]) -> set[str]:
    env = job.get("env", {})
    assert isinstance(env, dict)
    return set(env)


EXPECTED_SIGNING_ENV = {
    "WINDOWS_SIGNING_PROVIDER",
    "WINDOWS_SIGNING_PUBLISHER",
    "WINDOWS_SIGNING_THUMBPRINT",
    "WINDOWS_SIGNING_TIMESTAMP_URL",
    "WINDOWS_SIGNING_CERT_THUMBPRINT",
    "WINDOWS_SIGNING_MACHINE_STORE",
    "WINDOWS_SIGNING_PFX_BASE64",
    "WINDOWS_SIGNING_PFX_PASSWORD",
    "AZURE_SIGNING_ENDPOINT",
    "AZURE_SIGNING_ACCOUNT",
    "AZURE_SIGNING_PROFILE",
    "AZURE_SIGNING_DLIB",
    "SIGNPATH_API_TOKEN",
    "SIGNPATH_ORGANIZATION_ID",
    "SIGNPATH_PROJECT_SLUG",
    "SIGNPATH_SIGNING_POLICY_SLUG",
}


def test_release_and_build_wheels_workflows_wire_authenticode_gates() -> None:
    yaml = pytest.importorskip("yaml")
    build_wheels = yaml.safe_load(
        (REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8")
    )
    for job_name in ("windows", "windows-py37"):
        job = build_wheels["jobs"][job_name]
        assert EXPECTED_SIGNING_ENV <= _signing_env_names(job)
        steps = job["steps"]
        build_step = next(s for s in steps if s.get("uses") == "./.github/actions/build-wheel")
        # Signing happens inside the action BEFORE its upload step, so the
        # published artifact is the signed wheel rather than a local copy.
        assert build_step["with"]["sign-windows-wheel"] == "${{ inputs['release-tag-name'] != '' && 'true' || 'false' }}"
        assert build_step["with"]["authenticode-script"] == ".workflow-tools/scripts/release/windows_authenticode.py"
        # The gate script is fetched from the workflow commit so old-tag
        # backfills cannot silently skip signing.
        tooling = [s for s in steps if s.get("name") == "Checkout workflow compatibility tooling"]
        assert tooling and tooling[0]["with"]["ref"] == "${{ github.workflow_sha }}"
        assert "scripts/release" in tooling[0]["with"]["sparse-checkout"]
        # Old tags carry a pre-gate composite action, so the current action
        # must be overlaid from the workflow ref before it is invoked.
        assert ".github/actions/build-wheel" in tooling[0]["with"]["sparse-checkout"]
        restore = [s for s in steps if s.get("name") == "Restore current build action for backfills"]
        assert len(restore) == 1
        assert ".github/actions/build-wheel" in restore[0]["run"]
        tooling_index = steps.index(tooling[0])
        assert tooling_index < steps.index(restore[0]) < steps.index(build_step)

    # The action signs in place before its own upload step.
    action = (REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8")
    sign_marker = "Sign Windows wheel PEs before upload"
    upload_marker = "name: Upload wheel"
    assert sign_marker in action and upload_marker in action
    assert action.index(sign_marker) < action.index(upload_marker)

    # Downloaded Windows wheels are verified before publication.
    verifier = build_wheels["jobs"]["verify-signed-wheels"]
    assert verifier["runs-on"] == "windows-latest"
    assert "verify-signed-wheels" in build_wheels["jobs"]["publish-release"]["needs"]
    verify_run = "\n".join(s.get("run", "") for s in verifier["steps"])
    assert "verify-wheel" in verify_run and "--require-signing" in verify_run

    # Old-tag reuse verifies signatures before republishing to PyPI.
    reuse = build_wheels["jobs"]["reuse-release-assets"]
    assert reuse["runs-on"] == "windows-latest"
    reuse_run = "\n".join(s.get("run", "") for s in reuse["steps"])
    assert "verify-wheel" in reuse_run and "--require-signing" in reuse_run

    # Reusable workflow forwards the credential set from the caller. PyYAML
    # 1.1 parses the unquoted `on:` key as boolean True.
    triggers = build_wheels.get("on", build_wheels.get(True, {}))
    called_secrets = triggers.get("workflow_call", {}).get("secrets", {})
    assert EXPECTED_SIGNING_ENV <= set(called_secrets)

    release = yaml.safe_load((REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8"))
    for job_name in ("build-binaries", "build-semantic-wheels"):
        assert EXPECTED_SIGNING_ENV <= _signing_env_names(release["jobs"][job_name])

    # The reusable caller forwards the signing secrets as well.
    caller_secrets = release["jobs"]["build-wheels"]["secrets"]
    assert EXPECTED_SIGNING_ENV <= set(caller_secrets)

    bin_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-binaries"]["steps"])
    assert ".workflow-tools/scripts/release/windows_authenticode.py" in bin_steps
    assert "sign-pe target/x86_64-pc-windows-msvc/release/dcc-mcp-server.exe" in bin_steps
    assert "verify-zip" in bin_steps
    assert "verify-wheel pkg/dcc-mcp-server-bin/wheels/*.whl" in bin_steps

    sem_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-semantic-wheels"]["steps"])
    assert "sign-wheel pkg/dcc-mcp-core-semantic/wheels/*.whl --require-signing" in sem_steps

    # All release signing invocations use the workflow-owned script copy.
    for job_name in ("build-binaries", "build-semantic-wheels"):
        for step in release["jobs"][job_name]["steps"]:
            run = step.get("run", "")
            if "windows_authenticode.py" in run:
                assert ".workflow-tools/scripts/release/windows_authenticode.py" in run

    # The action uses the caller-supplied workflow script path, so a backfill
    # of an old tag cannot silently use a pre-gate signing implementation.
    assert "AUTHENTICODE_SCRIPT" in action
