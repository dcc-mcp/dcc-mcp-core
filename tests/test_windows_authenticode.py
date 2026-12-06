"""Tests for the Windows Authenticode signing and verification gate."""

from __future__ import annotations

import base64
import hashlib
import importlib.util
import json
from pathlib import Path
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
    ) -> auth.PeSignatureStatus:
        assert b"-signed-authenticode" in path.read_bytes()
        assert expected_publisher == "CN=DCC-MCP"
        assert require_timestamp is True
        return auth.PeSignatureStatus(
            path=str(path),
            status="Valid",
            status_message="Signature verified.",
            signer_subject="CN=DCC-MCP, O=DCC-MCP",
            signer_thumbprint="AABBCCDD",
            has_timestamp=True,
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


def test_verify_pe_signature_rejects_unsigned_untrusted_and_untimestamped(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pe_path = tmp_path / "_core.pyd"
    pe_path.write_bytes(b"MZ")

    monkeypatch.setattr(
        auth,
        "_run_powershell_json",
        lambda _s: {
            "Status": "NotSigned",
            "StatusMessage": "The file is not signed.",
            "SignerSubject": None,
            "SignerThumbprint": None,
            "HasTimestamp": False,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="NotSigned"):
        auth.verify_pe_signature(pe_path)

    monkeypatch.setattr(
        auth,
        "_run_powershell_json",
        lambda _s: {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=DCC-MCP",
            "SignerThumbprint": "AABBCC",
            "HasTimestamp": False,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="timestamp"):
        auth.verify_pe_signature(pe_path, require_timestamp=True)

    monkeypatch.setattr(
        auth,
        "_run_powershell_json",
        lambda _s: {
            "Status": "Valid",
            "StatusMessage": "Signature verified.",
            "SignerSubject": "CN=Other",
            "SignerThumbprint": "AABBCC",
            "HasTimestamp": True,
        },
    )
    with pytest.raises(auth.SignatureVerificationError, match="signer subject"):
        auth.verify_pe_signature(pe_path, expected_publisher="CN=DCC-MCP")


@pytest.mark.skipif(sys.platform != "win32", reason="Windows Authenticode API is Windows-only")
def test_windows_native_get_authenticodesignature_rejects_unsigned_file(tmp_path: Path) -> None:
    unsigned_pe = tmp_path / "_core.pyd"
    unsigned_pe.write_bytes(b"MZ" + b"\x00" * 64)
    with pytest.raises(auth.SignatureVerificationError):
        auth.verify_pe_signature(unsigned_pe)


def test_release_and_build_wheels_workflows_wire_authenticode_gates() -> None:
    yaml = pytest.importorskip("yaml")
    build_wheels = yaml.safe_load(
        (REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8")
    )
    for job_name in ("windows", "windows-py37"):
        step = next(
            s for s in build_wheels["jobs"][job_name]["steps"] if s.get("uses") == "./.github/actions/build-wheel"
        )
        assert step["with"]["require-windows-signing"] == "${{ inputs['release-tag-name'] != '' && 'true' || 'false' }}"

    release = yaml.safe_load((REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8"))
    bin_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-binaries"]["steps"])
    assert "windows_authenticode.py" in bin_steps
    assert "sign-pe target/x86_64-pc-windows-msvc/release/dcc-mcp-server.exe" in bin_steps
    assert "verify-zip" in bin_steps
    assert "verify-wheel pkg/dcc-mcp-server-bin/wheels/*.whl" in bin_steps

    sem_steps = "\n".join(s.get("run", "") for s in release["jobs"]["build-semantic-wheels"]["steps"])
    assert "sign-wheel pkg/dcc-mcp-core-semantic/wheels/*.whl --require-signing" in sem_steps
