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
    optional = coff + 20  # the optional header begins right after the 20-byte COFF header
    data.extend(b"\x00" * 2)  # make room for the optional header magic
    struct.pack_into("<H", data, optional, 0x20B)  # PE32+ optional header magic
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


def test_resolve_provider_config_rejects_azure_out_of_scope() -> None:
    # Azure Artifact Signing rotates its leaf certificate daily, so it cannot
    # satisfy the exact-thumbprint release gate. Explicit selection fails closed;
    # in auto mode Azure variables alone no longer detect a provider (skip).
    azure_vars = {
        "AZURE_SIGNING_ENDPOINT": "https://eus.codesigning.azure.net",
        "AZURE_SIGNING_ACCOUNT": "dcc-mcp-signing",
        "AZURE_SIGNING_PROFILE": "public-trust",
        "WINDOWS_SIGNING_PUBLISHER": "CN=DCC-MCP",
    }
    assert auth.resolve_provider_config(azure_vars) is None
    with pytest.raises(auth.SigningConfigurationError, match="azure-trusted-signing is not supported"):
        auth.resolve_provider_config({**azure_vars, "WINDOWS_SIGNING_PROVIDER": "azure-trusted-signing"})


def test_resolve_provider_config_rejects_signpath_out_of_scope() -> None:
    # SignPath signs through an isolated submit-signing-request job that the
    # release workflow does not define. Auto-detecting it from an API token
    # alone must not select an unusable provider for a public release; explicit
    # selection fails closed with guidance toward supported providers.
    signpath_vars = {
        "SIGNPATH_API_TOKEN": "unused-token",
        "SIGNPATH_ORGANIZATION_ID": "org",
        "SIGNPATH_PROJECT_SLUG": "project",
        "SIGNPATH_SIGNING_POLICY_SLUG": "policy",
        "WINDOWS_SIGNING_PUBLISHER": "CN=DCC-MCP",
    }
    assert auth.resolve_provider_config(signpath_vars) is None
    with pytest.raises(auth.SigningConfigurationError, match="signpath is not supported"):
        auth.resolve_provider_config({**signpath_vars, "WINDOWS_SIGNING_PROVIDER": "signpath"})


def test_resolve_provider_config_detects_pfx() -> None:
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
        provider="pfx",
        timestamp_url=auth.DEFAULT_TIMESTAMP_URL,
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


def _rfc3161_evidence(*, token_length: int = 512, bound: bool = True) -> dict[str, object]:
    return {"Protocol": auth.RFC3161_PROTOCOL, "TokenLength": token_length, "Bound": bound}


def test_timestamp_requires_bound_nonempty_rfc3161_token() -> None:
    """Only a non-empty RFC 3161 token bound to the signature counts.

    Regression: an empty attribute (TokenLength 0) and an unverified token
    (Bound false) must not be classified as RFC 3161, even when the protocol
    says RFC 3161. Tokens on other signers never reach this classifier.
    """
    assert auth.classify_timestamp_evidence(_rfc3161_evidence()) == auth.RFC3161_PROTOCOL
    assert auth.classify_timestamp_evidence(_rfc3161_evidence(token_length=0)) == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_evidence(_rfc3161_evidence(bound=False)) == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_evidence({"Protocol": auth.RFC3161_PROTOCOL}) == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    assert auth.classify_timestamp_evidence({}) == auth.UNKNOWN_TIMESTAMP_PROTOCOL


def test_timestamp_evidence_classifies_both_formats() -> None:
    """Realistic SignedCms evidence for both timestamp formats."""
    legacy = {"Protocol": auth.LEGACY_TIMESTAMP_PROTOCOL, "TokenLength": 256, "Bound": True}
    assert auth.classify_timestamp_evidence(legacy) == auth.LEGACY_TIMESTAMP_PROTOCOL
    # A legacy token that failed counter-signature verification is unknown.
    legacy["Bound"] = False
    assert auth.classify_timestamp_evidence(legacy) == auth.UNKNOWN_TIMESTAMP_PROTOCOL
    # The RFC 3161 signatureTimeStampToken attribute OIDs are both recognized.
    assert "1.2.840.113549.1.9.16.2.14" in auth.RFC3161_TIMESTAMP_ATTR_OIDS
    assert "1.3.6.1.4.1.311.2.4.2" in auth.RFC3161_TIMESTAMP_ATTR_OIDS


def test_pe_timestamp_protocol_uses_verified_signer_evidence(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """pe_timestamp_protocol scopes to the verified signer and fails closed."""
    pe = _build_signed_pe(tmp_path / "signed.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
    calls: list[tuple[str | None, bytes]] = []

    def fake_evidence(path: Path, signer_thumbprint: str | None, blob: bytes) -> dict[str, object]:
        calls.append((signer_thumbprint, blob))
        return _rfc3161_evidence()

    monkeypatch.setattr(auth, "_signed_cms_timestamp_evidence", fake_evidence)
    assert auth.pe_timestamp_protocol(pe, "AA BB CC DD") == auth.RFC3161_PROTOCOL
    assert len(calls) == 1 and calls[0][0] == "AA BB CC DD"  # thumbprint scopes inspection
    assert calls[0][1]  # the extracted PKCS#7 blob (not the whole PE) is passed
    assert calls[0][1][:2] != b"MZ"  # it is signature data, not the executable

    # An empty attribute from the verified signer must fail closed.
    monkeypatch.setattr(auth, "_signed_cms_timestamp_evidence", lambda _p, _t, _b: _rfc3161_evidence(token_length=0))
    assert auth.pe_timestamp_protocol(pe) == auth.UNKNOWN_TIMESTAMP_PROTOCOL


def test_signed_cms_script_is_valid_single_line(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """Regression: no '#' comment and read the PKCS#7 blob from a file.

    A '#' comment in the single-line PowerShell command swallows the rest of
    the line (MissingEndCurlyBrace). Passing the whole PE to SignedCms.Decode
    fails instead of decoding the WIN_CERTIFICATE payload. The blob must be
    read from a file so large signatures do not exceed the command-line limit.
    """
    pe = _build_signed_pe(tmp_path / "signed.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
    seen: list[str] = []

    def capture(script: str) -> dict[str, object]:
        seen.append(script)
        return {"Protocol": "none", "TokenLength": 0, "Bound": False}

    monkeypatch.setattr(auth, "_run_powershell_json", capture)
    auth._signed_cms_timestamp_evidence(pe, "AABBCCDD", b"\x30\x82\x00\x10sig")
    assert seen
    script = seen[0]
    assert "#" not in script  # single-line PowerShell must not contain comments
    assert "ReadAllBytes" in script  # reads the extracted blob from a file
    assert "FromBase64String" not in script  # not embedded in the command line
    assert "System.IO.File" in script  # explicit file read, not the whole PE file
    assert "Rfc3161TimestampToken" in script  # genuine token binding check
    assert "TryDecode" in script  # .NET exposes TryDecode, not Decode
    assert "VerifySignatureForSignerInfo" in script
    assert "UnsignedAttributes" in script  # RFC 3161 token lives in unsigned attrs


def test_large_signature_blob_is_not_embedded_in_command(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """Regression: a large PKCS#7 blob must stay off the PowerShell command line.

    A 30,144-byte signature Base64-encodes to ~40 KB, which exceeds the
    Windows CreateProcessW argument limit (32,767 characters) and surfaces as
    ``[WinError 206]``. The generated script must stay short regardless of the
    blob size, and the temporary blob file must be removed after inspection.
    """
    pe = _build_signed_pe(tmp_path / "signed.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
    blob = bytes(range(256)) * 118  # 30,208 bytes, comparable to a large real signature
    assert len(blob) > 30_000
    seen: list[str] = []
    blob_paths: list[Path] = []

    def capture(script: str) -> dict[str, object]:
        seen.append(script)
        # Extract the file path from ReadAllBytes('...') to verify contents.
        marker = "ReadAllBytes('"
        start = script.index(marker) + len(marker)
        end = script.index("')", start)
        blob_path = Path(script[start:end].replace("''", "'"))
        blob_paths.append(blob_path)
        assert blob_path.read_bytes() == blob
        return {"Protocol": "RFC3161", "TokenLength": 6044, "Bound": True}

    monkeypatch.setattr(auth, "_run_powershell_json", capture)
    evidence = auth._signed_cms_timestamp_evidence(pe, "AABBCCDD", blob)
    assert evidence == {"Protocol": "RFC3161", "TokenLength": 6044, "Bound": True}
    assert seen
    assert len(seen[0]) < 2000  # constant-size script, independent of blob length
    assert "FromBase64String" not in seen[0]
    assert len(blob_paths) == 1 and not blob_paths[0].exists()  # temp file cleaned up


def test_pe_optional_header_offset_matches_spec(tmp_path: Path) -> None:
    """Regression: optional header starts after the 20-byte COFF header.

    Reading it 4 bytes late shifts NumberOfRvaAndSizes and the security data
    directory, so a real signed PE yields a zero-length certificate table.
    """
    pe = _build_signed_pe(tmp_path / "signed.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
    data = pe.read_bytes()
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    coff = pe_offset + 4
    optional = coff + 20  # correct per PE spec
    magic = struct.unpack_from("<H", data, optional)[0]
    assert magic in (0x10B, 0x20B)  # PE32 / PE32+
    count_offset = optional + (108 if magic == 0x20B else 92)
    assert struct.unpack_from("<I", data, count_offset)[0] >= 5
    # The parser reads the certificate table using this same layout.
    assert len(auth.authenticode_blob(pe)) > 0


@pytest.mark.skipif(sys.platform != "win32", reason="needs Windows signed binary")
def test_real_signed_pe_rfc3161_detection() -> None:
    """Real-signed PE (e.g. VS Code) must be detected as RFC 3161.

    Skipped when no signed sample is installed. This covers the exact
    regression where a valid signature produced a zero-byte blob.
    """
    import os

    program_files = os.environ.get("PROGRAMFILES", "")
    program_files_x86 = os.environ.get("PROGRAMFILES(X86)", "")
    candidates = [
        Path(program_files) / "Microsoft VS Code" / "Code.exe" if program_files else None,
        Path(program_files_x86) / "Microsoft VS Code" / "Code.exe" if program_files_x86 else None,
    ]
    sample = next((p for p in candidates if p is not None and p.is_file()), None)
    if sample is None:
        pytest.skip("no signed PE sample installed")
    assert len(auth.authenticode_blob(sample)) > 0
    assert auth.pe_timestamp_protocol(sample) == auth.RFC3161_PROTOCOL


def test_release_verification_requires_publisher_and_thumbprint(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pe_path = _build_signed_pe(tmp_path / "_core.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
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
    monkeypatch.setattr(auth, "_signed_cms_timestamp_evidence", lambda _p, _t, _b: _rfc3161_evidence())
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
    pe_path = _build_signed_pe(tmp_path / "_core.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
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
    monkeypatch.setattr(auth, "_signed_cms_timestamp_evidence", lambda _p, _t, _b: _rfc3161_evidence())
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
    # Both timestamp certificates carry the same EKU, so only a bound RFC 3161
    # token from the verified signer can pass. A legacy Authenticode token and
    # an empty/unbound token must be rejected by the release gate.
    signed = _build_signed_pe(tmp_path / "signed.pyd", timestamp_oid=b"\x2b\x06\x01\x04\x01\x82\x37\x03\x03\x01")
    evidence_cases = [
        {"Protocol": auth.LEGACY_TIMESTAMP_PROTOCOL, "TokenLength": 256, "Bound": True},
        _rfc3161_evidence(token_length=0),  # empty attribute
        _rfc3161_evidence(bound=False),  # token not bound to the signature
    ]
    for evidence in evidence_cases:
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
        monkeypatch.setattr(auth, "_signed_cms_timestamp_evidence", lambda _p, _t, _b, e=evidence: e)
        with pytest.raises(auth.SignatureVerificationError, match="RFC 3161"):
            auth.verify_pe_signature(
                signed,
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
    "WINDOWS_SIGNING_REQUIRED",
}


def test_release_workflows_do_not_wire_azure_signing_secrets() -> None:
    # Azure Artifact Signing is out of scope: its daily leaf rotation cannot
    # satisfy the exact-thumbprint release gate. Ensure no workflow still
    # advertises or forwards those credentials.
    yaml = pytest.importorskip("yaml")
    azure_keys = {
        "AZURE_SIGNING_ENDPOINT",
        "AZURE_SIGNING_ACCOUNT",
        "AZURE_SIGNING_PROFILE",
        "AZURE_SIGNING_DLIB",
    }
    release_text = (REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
    build_text = (REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8")
    for key in azure_keys:
        assert key not in release_text
        assert key not in build_text
    release = yaml.safe_load(release_text)
    build = yaml.safe_load(build_text)
    for job in ("build-binaries", "build-semantic-wheels"):
        assert azure_keys.isdisjoint(_signing_env_names(release["jobs"][job]))
    for job in ("windows", "windows-py37"):
        assert azure_keys.isdisjoint(_signing_env_names(build["jobs"][job]))
    triggers = build.get("on", build.get(True, {}))
    assert azure_keys.isdisjoint(set(triggers.get("workflow_call", {}).get("secrets", {})))
    assert azure_keys.isdisjoint(set(release["jobs"]["build-wheels"]["secrets"]))


def test_release_workflows_do_not_wire_signpath_signing_secrets() -> None:
    # SignPath signs through an isolated submit-signing-request job that is not
    # part of this workflow. Forwarding its credentials into local sign-wheel /
    # sign-pe jobs would make a SignPath-only release fail closed. Externally
    # signed artifacts are still verified with the generic identity pins.
    yaml = pytest.importorskip("yaml")
    signpath_keys = {
        "SIGNPATH_API_TOKEN",
        "SIGNPATH_ORGANIZATION_ID",
        "SIGNPATH_PROJECT_SLUG",
        "SIGNPATH_SIGNING_POLICY_SLUG",
    }
    release = yaml.safe_load((REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8"))
    build = yaml.safe_load((REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8"))
    for job in ("build-binaries", "build-semantic-wheels"):
        assert signpath_keys.isdisjoint(_signing_env_names(release["jobs"][job]))
    for job in ("windows", "windows-py37"):
        assert signpath_keys.isdisjoint(_signing_env_names(build["jobs"][job]))
    triggers = build.get("on", build.get(True, {}))
    assert signpath_keys.isdisjoint(set(triggers.get("workflow_call", {}).get("secrets", {})))
    assert signpath_keys.isdisjoint(set(release["jobs"]["build-wheels"]["secrets"]))


def test_release_and_build_wheels_workflows_wire_authenticode_gates() -> None:
    yaml = pytest.importorskip("yaml")
    build_wheels = yaml.safe_load(
        (REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8")
    )
    for job_name in ("windows", "windows-py37"):
        job = build_wheels["jobs"][job_name]
        assert _signing_env_names(job) >= EXPECTED_SIGNING_ENV
        steps = job["steps"]
        build_step = next(s for s in steps if s.get("uses") == "./.github/actions/build-wheel")
        # Signing happens inside the action BEFORE its upload step, so the
        # published artifact is the signed wheel rather than a local copy.
        assert (
            build_step["with"]["sign-windows-wheel"] == "${{ inputs['release-tag-name'] != '' && 'true' || 'false' }}"
        )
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
    assert 'python "$AUTHENTICODE_SCRIPT" sign-wheel dist/*.whl --sign-if-configured' in action

    # Downloaded Windows wheels are verified before publication.
    verifier = build_wheels["jobs"]["verify-signed-wheels"]
    assert verifier["runs-on"] == "windows-latest"
    assert "verify-signed-wheels" in build_wheels["jobs"]["publish-release"]["needs"]
    verify_run = "\n".join(s.get("run", "") for s in verifier["steps"])
    assert "verify-wheel" in verify_run and "--sign-if-configured" in verify_run

    # Old-tag reuse verifies signatures before republishing to PyPI when configured.
    reuse = build_wheels["jobs"]["reuse-release-assets"]
    assert reuse["runs-on"] == "windows-latest"
    reuse_run = "\n".join(s.get("run", "") for s in reuse["steps"])
    assert "verify-wheel" in reuse_run and "--sign-if-configured" in reuse_run

    # Read-only verification jobs derive a non-secret WINDOWS_SIGNING_REQUIRED
    # signal from all signing indicators without exposing private-key secrets.
    private_signing_keys = {
        "WINDOWS_SIGNING_PROVIDER",
        "WINDOWS_SIGNING_PFX_BASE64",
        "WINDOWS_SIGNING_PFX_PASSWORD",
        "WINDOWS_SIGNING_CERT_THUMBPRINT",
    }
    derived_indicators = (
        "vars.WINDOWS_SIGNING_REQUIRED",
        "secrets.WINDOWS_SIGNING_REQUIRED",
        "secrets.WINDOWS_SIGNING_PROVIDER",
        "secrets.WINDOWS_SIGNING_PUBLISHER",
        "secrets.WINDOWS_SIGNING_THUMBPRINT",
        "secrets.WINDOWS_SIGNING_PFX_BASE64",
        "secrets.WINDOWS_SIGNING_PFX_PASSWORD",
        "secrets.WINDOWS_SIGNING_CERT_THUMBPRINT",
    )
    for ro_job in (verifier, reuse):
        ro_env = ro_job.get("env", {})
        assert "WINDOWS_SIGNING_REQUIRED" in ro_env
        assert private_signing_keys.isdisjoint(set(ro_env))
        required_expr = str(ro_env["WINDOWS_SIGNING_REQUIRED"])
        for indicator in derived_indicators:
            assert indicator in required_expr

    # Build/signing jobs propagate WINDOWS_SIGNING_REQUIRED from vars or secrets.
    for job_name in ("windows", "windows-py37"):
        required_expr = str(build_wheels["jobs"][job_name]["env"]["WINDOWS_SIGNING_REQUIRED"])
        assert "vars.WINDOWS_SIGNING_REQUIRED" in required_expr
        assert "secrets.WINDOWS_SIGNING_REQUIRED" in required_expr

    # Reusable workflow forwards the credential set from the caller. PyYAML
    # 1.1 parses the unquoted `on:` key as boolean True.
    triggers = build_wheels.get("on", build_wheels.get(True, {}))
    called_secrets = triggers.get("workflow_call", {}).get("secrets", {})
    assert set(called_secrets) >= EXPECTED_SIGNING_ENV

    release = yaml.safe_load((REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8"))
    for job_name in ("build-binaries", "build-semantic-wheels"):
        assert _signing_env_names(release["jobs"][job_name]) >= EXPECTED_SIGNING_ENV
        required_expr = str(release["jobs"][job_name]["env"]["WINDOWS_SIGNING_REQUIRED"])
        assert "vars.WINDOWS_SIGNING_REQUIRED" in required_expr
        assert "secrets.WINDOWS_SIGNING_REQUIRED" in required_expr

    # The reusable caller forwards the signing secrets as well.
    caller_secrets = release["jobs"]["build-wheels"]["secrets"]
    assert set(caller_secrets) >= EXPECTED_SIGNING_ENV

    bin_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-binaries"]["steps"])
    assert ".workflow-tools/scripts/release/windows_authenticode.py" in bin_steps
    assert "sign-pe target/x86_64-pc-windows-msvc/release/dcc-mcp-server.exe" in bin_steps
    assert "--sign-if-configured" in bin_steps
    assert "verify-zip" in bin_steps
    assert "verify-wheel pkg/dcc-mcp-server-bin/wheels/*.whl" in bin_steps

    sem_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-semantic-wheels"]["steps"])
    assert "sign-wheel pkg/dcc-mcp-core-semantic/wheels/*.whl --sign-if-configured" in sem_steps

    # All release signing invocations use the workflow-owned script copy.
    for job_name in ("build-binaries", "build-semantic-wheels"):
        for step in release["jobs"][job_name]["steps"]:
            run = step.get("run", "")
            if "windows_authenticode.py" in run:
                assert ".workflow-tools/scripts/release/windows_authenticode.py" in run

    # The action uses the caller-supplied workflow script path, so a backfill
    # of an old tag cannot silently use a pre-gate signing implementation.
    assert "AUTHENTICODE_SCRIPT" in action


def test_sign_if_configured_skips_when_unconfigured_and_enforces_when_configured(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    exe_path = tmp_path / "dcc-mcp-server.exe"
    exe_path.write_bytes(b"MZ-fake-pe")
    zip_path = tmp_path / "dcc-mcp-server-bundle.zip"
    with zipfile.ZipFile(str(zip_path), "w") as zf:
        zf.writestr("dcc-mcp-server.exe", b"MZ-fake-pe")

    for key in (
        "WINDOWS_SIGNING_PROVIDER",
        "WINDOWS_SIGNING_PUBLISHER",
        "WINDOWS_SIGNING_THUMBPRINT",
        "WINDOWS_SIGNING_PFX_BASE64",
        "WINDOWS_SIGNING_PFX_PASSWORD",
        "WINDOWS_SIGNING_CERT_THUMBPRINT",
        "WINDOWS_SIGNING_REQUIRED",
    ):
        monkeypatch.delenv(key, raising=False)

    # 1. Unconfigured OSS repo: --sign-if-configured succeeds and verifies RECORD/PE without signing.
    assert auth.main(["sign-wheel", str(wheel_path), "--sign-if-configured"]) == 0
    out = json.loads(capsys.readouterr().out)
    assert out[0]["signed_verified"] is False
    assert out[0]["pe_count"] == 1

    assert auth.main(["verify-wheel", str(wheel_path), "--sign-if-configured"]) == 0
    out_v = json.loads(capsys.readouterr().out)
    assert out_v[0]["signed_verified"] is False

    assert auth.main(["sign-pe", str(exe_path), "--sign-if-configured"]) == 0
    assert auth.main(["verify-pe", str(exe_path), "--sign-if-configured"]) == 0
    assert auth.main(["verify-zip", str(zip_path), "--sign-if-configured"]) == 0
    capsys.readouterr()

    # 2. WINDOWS_SIGNING_REQUIRED=true fails closed even with --sign-if-configured.
    monkeypatch.setenv("WINDOWS_SIGNING_REQUIRED", "true")
    assert auth.main(["sign-wheel", str(wheel_path), "--sign-if-configured"]) == 1
    assert "::error::" in capsys.readouterr().err
    monkeypatch.delenv("WINDOWS_SIGNING_REQUIRED", raising=False)

    # 3. Partial identity pin (publisher set without signing credentials) fails closed.
    monkeypatch.setenv("WINDOWS_SIGNING_PUBLISHER", "CN=DCC-MCP")
    assert auth.main(["sign-wheel", str(wheel_path), "--sign-if-configured"]) == 1
    assert "::error::" in capsys.readouterr().err
    monkeypatch.delenv("WINDOWS_SIGNING_PUBLISHER", raising=False)

    # 4. Partial PFX secret (password without PFX blob) fails closed.
    monkeypatch.setenv("WINDOWS_SIGNING_PFX_PASSWORD", "secret")
    assert auth.main(["sign-wheel", str(wheel_path), "--sign-if-configured"]) == 1
    assert "::error::" in capsys.readouterr().err
    monkeypatch.delenv("WINDOWS_SIGNING_PFX_PASSWORD", raising=False)

    # 5. build-wheels.yml invocation form: --sign-if-configured --publisher "" --thumbprint "".
    assert (
        auth.main(["verify-wheel", str(wheel_path), "--sign-if-configured", "--publisher", "", "--thumbprint", ""]) == 0
    )
    out_empty_flags = json.loads(capsys.readouterr().out)
    assert out_empty_flags[0]["signed_verified"] is False

    # Same invocation fails closed when the derived WINDOWS_SIGNING_REQUIRED flag is true.
    monkeypatch.setenv("WINDOWS_SIGNING_REQUIRED", "true")
    assert (
        auth.main(["verify-wheel", str(wheel_path), "--sign-if-configured", "--publisher", "", "--thumbprint", ""]) == 1
    )
    assert "::error::" in capsys.readouterr().err


def test_verify_commands_preserve_env_identity_anchors_without_provider_config(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    exe_path = tmp_path / "dcc-mcp-server.exe"
    exe_path.write_bytes(b"MZ-signed")
    zip_path = tmp_path / "dcc-mcp-server-bundle.zip"
    with zipfile.ZipFile(str(zip_path), "w") as zf:
        zf.writestr("dcc-mcp-server.exe", b"MZ-signed")

    for key in (
        "WINDOWS_SIGNING_PROVIDER",
        "WINDOWS_SIGNING_PFX_BASE64",
        "WINDOWS_SIGNING_PFX_PASSWORD",
        "WINDOWS_SIGNING_CERT_THUMBPRINT",
        "WINDOWS_SIGNING_REQUIRED",
    ):
        monkeypatch.delenv(key, raising=False)

    monkeypatch.setenv("WINDOWS_SIGNING_PUBLISHER", "CN=DCC-MCP")
    monkeypatch.setenv("WINDOWS_SIGNING_THUMBPRINT", "AABBCCDD")

    seen_calls: list[dict[str, object]] = []

    def _fake_verify(
        path: Path,
        *,
        expected_publisher: str | None = None,
        expected_thumbprint: str | None = None,
        require_timestamp: bool = True,
        require_identity: bool = False,
    ) -> auth.PeSignatureStatus:
        seen_calls.append(
            {
                "name": path.name,
                "publisher": expected_publisher,
                "thumbprint": expected_thumbprint,
                "require_timestamp": require_timestamp,
                "require_identity": require_identity,
            }
        )
        return auth.PeSignatureStatus(
            path=str(path),
            status="Valid",
            status_message="Signature verified.",
            signer_subject="CN=DCC-MCP",
            signer_thumbprint="AABBCCDD",
            has_timestamp=True,
            timestamp_protocol=auth.RFC3161_PROTOCOL,
        )

    monkeypatch.setattr(auth, "verify_pe_signature", _fake_verify)

    for cmd, target in (
        ("verify-wheel", wheel_path),
        ("verify-pe", exe_path),
        ("verify-zip", zip_path),
    ):
        assert auth.main([cmd, str(target), "--sign-if-configured"]) == 0
        capsys.readouterr()

    assert len(seen_calls) == 3
    for call in seen_calls:
        assert call["publisher"] == "CN=DCC-MCP"
        assert call["thumbprint"] == "AABBCCDD"
        assert call["require_timestamp"] is True
        assert call["require_identity"] is True


def test_sign_if_configured_enforces_identity_when_provider_configured(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    wheel_path = _build_synthetic_wheel(tmp_path)
    exe_path = tmp_path / "dcc-mcp-server.exe"
    exe_path.write_bytes(b"MZ-unsigned")

    for key in (
        "WINDOWS_SIGNING_PROVIDER",
        "WINDOWS_SIGNING_PFX_BASE64",
        "WINDOWS_SIGNING_PFX_PASSWORD",
        "WINDOWS_SIGNING_REQUIRED",
    ):
        monkeypatch.delenv(key, raising=False)

    monkeypatch.setenv("WINDOWS_SIGNING_CERT_THUMBPRINT", "AABBCCDD")
    monkeypatch.setenv("WINDOWS_SIGNING_PUBLISHER", "CN=DCC-MCP")
    monkeypatch.setenv("WINDOWS_SIGNING_THUMBPRINT", "AABBCCDD")

    signed_paths: list[str] = []
    seen_verify: list[dict[str, object]] = []

    monkeypatch.setattr(auth, "sign_pe_files", lambda paths, _cfg: signed_paths.extend(Path(p).name for p in paths))

    def _fake_verify(
        path: Path,
        *,
        expected_publisher: str | None = None,
        expected_thumbprint: str | None = None,
        require_timestamp: bool = True,
        require_identity: bool = False,
    ) -> auth.PeSignatureStatus:
        seen_verify.append(
            {
                "name": path.name,
                "publisher": expected_publisher,
                "thumbprint": expected_thumbprint,
                "require_identity": require_identity,
            }
        )
        return auth.PeSignatureStatus(
            path=str(path),
            status="Valid",
            status_message="Signature verified.",
            signer_subject="CN=DCC-MCP",
            signer_thumbprint="AABBCCDD",
            has_timestamp=True,
            timestamp_protocol=auth.RFC3161_PROTOCOL,
        )

    monkeypatch.setattr(auth, "verify_pe_signature", _fake_verify)

    assert auth.main(["sign-wheel", str(wheel_path), "--sign-if-configured"]) == 0
    out_w = json.loads(capsys.readouterr().out)
    assert out_w[0]["signed_verified"] is True

    assert auth.main(["sign-pe", str(exe_path), "--sign-if-configured"]) == 0
    out_p = json.loads(capsys.readouterr().out)
    assert out_p[0]["signed_verified"] is True

    assert signed_paths == ["_core.pyd", "dcc-mcp-server.exe"]
    assert seen_verify == [
        {"name": "_core.pyd", "publisher": "CN=DCC-MCP", "thumbprint": "AABBCCDD", "require_identity": True},
        {
            "name": "dcc-mcp-server.exe",
            "publisher": "CN=DCC-MCP",
            "thumbprint": "AABBCCDD",
            "require_identity": True,
        },
    ]
