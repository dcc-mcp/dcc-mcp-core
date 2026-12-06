#!/usr/bin/env python3
"""Windows Authenticode signing and verification gate for release artifacts.

Supports signing and post-packaging verification for:
- Standalone Windows PE files (``.exe``, ``.dll``, ``.pyd``)
- Windows Python wheels (``*.whl``), updating ``*.dist-info/RECORD`` after signing
- Deployable Windows ZIP archives (``*.zip``)

When ``--require-signing`` is set (public release jobs), missing publisher
identity / signing provider credentials or invalid/unsigned PEs fail closed.
Ordinary unsigned PR CI runs without ``--require-signing`` and skips signing
without requiring secrets.
"""

from __future__ import annotations

import argparse
import base64
import csv
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
from typing import Mapping
from typing import Sequence
import zipfile

PE_EXTENSIONS = (".exe", ".dll", ".pyd")
DEFAULT_TIMESTAMP_URL = "http://timestamp.digicert.com"
AZURE_TIMESTAMP_URL = "http://timestamp.acs.microsoft.com"


class AuthenticodeError(RuntimeError):
    """Base error for Windows Authenticode signing and verification."""


class MissingSigningIdentityError(AuthenticodeError):
    """Raised when public release signing is required but credentials are absent."""


class SigningConfigurationError(AuthenticodeError):
    """Raised when signing provider configuration is incomplete or invalid."""


class SignatureVerificationError(AuthenticodeError):
    """Raised when a PE signature, timestamp, or archive RECORD check fails."""


# ``Get-AuthenticodeSignature.TimeStamperCertificate`` only proves that a
# timestamp token exists; it is populated for BOTH legacy Authenticode and
# RFC 3161 timestamps, and both timestamp certificates can carry the same
# Enhanced Key Usage. Scanning the raw signature for an OID is not enough
# either: the OID could belong to an unrelated signer or an empty attribute.
# The authoritative check loads the PKCS#7 signature into Windows'
# ``SignedCms`` and inspects the *verified signer's* counter-signer. A real
# RFC 3161 time stamp token has a non-empty RFC 3161 content type and a
# messageImprint that binds it to the primary signature's digest.
#
# See the Authenticode PE specification, "Timestamped Signatures", and RFC 3161.
RFC3161_PROTOCOL = "RFC3161"
LEGACY_TIMESTAMP_PROTOCOL = "Authenticode"
UNKNOWN_TIMESTAMP_PROTOCOL = "unknown"
NO_TIMESTAMP_PROTOCOL = "none"
# ASN.1 OIDs (dotted form) of the PKCS#7 unsigned attribute that carries an
# RFC 3161 time stamp token on the primary signer:
#   1.2.840.113549.1.9.16.2.14  id-aa-signatureTimeStampToken (standard)
#   1.3.6.1.4.1.311.2.4.2  Microsoft szOID_TIME_STAMP_TOKEN
RFC3161_TIMESTAMP_ATTR_OIDS = (
    "1.2.840.113549.1.9.16.2.14",
    "1.3.6.1.4.1.311.2.4.2",
    "1.3.6.1.4.1.311.3.3.1",
)
# Legacy Authenticode counter-signature attribute OID.
LEGACY_TIMESTAMP_ATTR_OID = "1.3.6.1.4.1.311.3.2.1"


@dataclass(frozen=True)
class SigningProviderConfig:
    """Resolved Windows Authenticode signing provider configuration."""

    provider: str
    timestamp_url: str
    publisher: str | None = None
    thumbprint: str | None = None
    settings: dict[str, str] | None = None


@dataclass(frozen=True)
class PeSignatureStatus:
    """Parsed result from Windows Authenticode verification."""

    path: str
    status: str
    status_message: str
    signer_subject: str | None
    signer_thumbprint: str | None
    has_timestamp: bool
    timestamp_protocol: str


def _is_pe_filename(name: str) -> bool:
    return name.lower().endswith(PE_EXTENSIONS)


def _normalize_distinguished_name(subject: str) -> str:
    """Normalize an X.509 subject for a strict, order-insensitive comparison."""
    parts: list[str] = []
    for component in subject.split(","):
        component = component.strip()
        if not component or "=" not in component:
            # Unrecognized text still has to match exactly somewhere, so keep
            # it verbatim instead of silently skipping a subject component.
            parts.append(component)
            continue
        key, _, value = component.partition("=")
        parts.append(f"{key.strip().upper()}={value.strip().upper()}")
    return ",".join(sorted(part for part in parts if part))


def _subject_matches(actual: str | None, expected: str) -> bool:
    """Match a signer subject exactly (case-insensitive, order-insensitive)."""
    if not actual:
        return False
    return _normalize_distinguished_name(actual) == _normalize_distinguished_name(expected)


def _require_release_identity(
    expected_publisher: str | None, expected_thumbprint: str | None
) -> tuple[str, str]:
    """Fail closed unless the release contract pins both identity anchors."""
    missing = [
        name
        for name, value in (
            ("--publisher / WINDOWS_SIGNING_PUBLISHER", expected_publisher),
            ("--thumbprint / WINDOWS_SIGNING_THUMBPRINT", expected_thumbprint),
        )
        if not value or not value.strip()
    ]
    if missing:
        raise SignatureVerificationError(
            "Release signature verification requires an exact publisher and certificate thumbprint; "
            f"missing: {', '.join(missing)}"
        )
    return expected_publisher.strip(), expected_thumbprint.strip()


def authenticode_blob(path: Path) -> bytes:
    """Return the PKCS#7 WIN_CERTIFICATE payload embedded in a signed PE.

    The certificate table is data directory index 4 of the PE optional header.
    Returns an empty blob for an unsigned, non-PE, or malformed file; callers
    treat that as an unknown protocol rather than as proof of RFC 3161.
    """
    try:
        data = path.read_bytes()
        if data[:2] != b"MZ":
            return b""
        pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
        if data[pe_offset : pe_offset + 4] != b"PE\0\0":
            return b""
        coff = pe_offset + 4
        # The COFF file header is exactly 20 bytes; the optional header starts
        # immediately after it. Reading it 4 bytes late shifts NumberOfRvaAndSizes
        # and the security data directory, yielding a bogus/zero certificate table.
        optional = coff + 20
        magic = struct.unpack_from("<H", data, optional)[0]
        # PE32+ has 16 more bytes of optional header before NumberOfRvaAndSizes.
        count_offset = optional + (108 if magic == 0x20B else 92)
        directory_count = struct.unpack_from("<I", data, count_offset)[0]
        if directory_count < 5:
            return b""
        security = count_offset + 4 + 4 * 8  # IMAGE_DIRECTORY_ENTRY_SECURITY = 4
        table_offset, table_size = struct.unpack_from("<II", data, security)
        if not table_offset or not table_size or table_offset + 8 > len(data):
            return b""
        length, revision, cert_type = struct.unpack_from("<IHH", data, table_offset)
        if revision not in (0x0100, 0x0200) or cert_type != 0x0002:  # WIN_CERT_TYPE_PKCS_SIGNED_DATA
            return b""
        end = min(table_offset + length, table_offset + table_size, len(data))
        if end <= table_offset + 8:
            return b""
        return data[table_offset + 8 : end]
    except (OSError, struct.error, ValueError):
        return b""


def classify_timestamp_evidence(evidence: Mapping[str, object]) -> str:
    """Classify a timestamp from the verified signer's SignedCms evidence.

    Evidence must come from :func:`_signed_cms_timestamp_evidence`, which
    scopes inspection to the signer Windows validated and cryptographically
    verifies the counter-signature. An RFC 3161 result needs ALL of:
      * a recognized RFC 3161 token content type,
      * a non-empty token (an empty attribute is not a stamp), and
      * ``bound`` true, meaning the counter-signature was verified against
        the primary signature (the token covers this signature).
    Anything else fails closed as unknown.
    """
    if not isinstance(evidence, dict):
        return UNKNOWN_TIMESTAMP_PROTOCOL
    protocol = evidence.get("Protocol")
    token_length = evidence.get("TokenLength", 0)
    bound = evidence.get("Bound") is True
    if not isinstance(token_length, int) or token_length <= 0:
        return UNKNOWN_TIMESTAMP_PROTOCOL
    if protocol == RFC3161_PROTOCOL and bound:
        return RFC3161_PROTOCOL
    if protocol == LEGACY_TIMESTAMP_PROTOCOL and bound:
        return LEGACY_TIMESTAMP_PROTOCOL
    return UNKNOWN_TIMESTAMP_PROTOCOL


def _signed_cms_timestamp_script(blob_path: str, rfc_attrs: str, expected_tp: str) -> str:
    """Build the SignedCms inspection script with the blob read from a file.

    The PKCS#7 WIN_CERTIFICATE payload can be tens of thousands of bytes.
    Embedding its Base64 in the PowerShell ``-Command`` argument exceeds the
    Windows ``CreateProcessW`` command-line limit (32,767 characters) for
    large signatures, which surfaces as ``[WinError 206]``. Reading the blob
    from a short-lived file keeps the command line short and constant.
    """
    escaped_path = blob_path.replace("'", "''")
    return (
        "$ErrorActionPreference = 'Stop'; "
        "Add-Type -AssemblyName System.Security; "
        f"$raw = [System.IO.File]::ReadAllBytes('{escaped_path}'); "
        "$cms = New-Object System.Security.Cryptography.Pkcs.SignedCms; "
        "$cms.Decode($raw); "
        f"$expectedTp = '{expected_tp}'; "
        f"$rfcAttrs = @({rfc_attrs}); "
        "$protocol = 'none'; $tokenLength = 0; $bound = $false; "
        "foreach ($signer in $cms.SignerInfos) { "
        "  $tp = ([string]$signer.Certificate.Thumbprint).Replace(' ', '').ToUpperInvariant(); "
        "  if ($expectedTp -and $tp -ne $expectedTp) { continue }; "
        "  foreach ($attr in $signer.UnsignedAttributes) { "
        "    $oid = [string]$attr.Oid.Value; "
        "    if ($rfcAttrs -notcontains $oid) { continue }; "
        "    foreach ($val in $attr.Values) { "
        "      $tokenBytes = $null; "
        "      if ($val -is [byte[]]) { $tokenBytes = $val } "
        "      elseif ($null -ne $val.RawData) { $tokenBytes = [byte[]]$val.RawData }; "
        "      if ($null -eq $tokenBytes -or $tokenBytes.Length -le 0) { continue }; "
        "      $tokenLength = $tokenBytes.Length; "
        "      $protocol = 'RFC3161'; "
        "      try { "
        "        $tok = $null; $decoded = 0; "
        "        if ([System.Security.Cryptography.Pkcs.Rfc3161TimestampToken]::TryDecode($tokenBytes, [ref]$tok, [ref]$decoded)) { "
        "          $signer2 = $null; "
        "          if ($tok.VerifySignatureForSignerInfo($signer, [ref]$signer2, $null)) { $bound = $true } "
        "        } "
        "      } catch { $bound = $false } "
        "    } "
        "  } "
        "  break; "
        "}; "
        "[PSCustomObject]@{ Protocol = $protocol; TokenLength = $tokenLength; Bound = $bound } "
        "| ConvertTo-Json -Compress"
    )


def _signed_cms_timestamp_evidence(
    path: Path, signer_thumbprint: str | None, blob: bytes
) -> dict[str, object]:
    """Collect timestamp evidence from the verified signer via Windows SignedCms.

    ``blob`` is the PKCS#7 WIN_CERTIFICATE payload extracted from the PE (not
    the whole executable). It is handed to PowerShell through a short-lived
    file so the command line stays below the Windows argument limit. Only the
    signer whose certificate thumbprint matches the one Windows validated is
    inspected; tokens on other signers are ignored. For each primary signer
    we read the RFC 3161 signatureTimeStampToken attribute and verify the
    token with ``Rfc3161TimestampToken.VerifySignatureForSignerInfo``, which
    checks both the token signature and that its messageImprint digest matches
    this signer's signature. Only a successfully bound, non-empty RFC 3161
    token is reported as bound.
    """
    rfc_attrs = ", ".join(f"'{oid}'" for oid in RFC3161_TIMESTAMP_ATTR_OIDS)
    expected_tp = (signer_thumbprint or "").replace(" ", "").upper()
    with tempfile.NamedTemporaryFile(
        prefix="dcc-mcp-authenticode-", suffix=".bin", delete=False
    ) as handle:
        blob_path = handle.name
        handle.write(blob)
    try:
        ps_script = _signed_cms_timestamp_script(blob_path, rfc_attrs, expected_tp)
        data = _run_powershell_json(ps_script)
    finally:
        try:
            os.unlink(blob_path)
        except OSError:
            pass
    if not isinstance(data, dict):
        raise SignatureVerificationError(f"Unexpected timestamp inspection payload for {path}")
    return data


def pe_timestamp_protocol(path: Path, signer_thumbprint: str | None = None) -> str:
    """Determine the timestamp protocol bound to the verified signer.

    Inspects only the verified signer's counter-signature and requires a
    non-empty, cryptographically bound token. A stamp on another signer, an
    empty attribute, or an unverified token all fail closed as unknown.
    """
    blob = authenticode_blob(path)
    if not blob:
        return NO_TIMESTAMP_PROTOCOL
    evidence = _signed_cms_timestamp_evidence(path, signer_thumbprint, blob)
    return classify_timestamp_evidence(evidence)


def discover_pe_files(root: Path) -> list[Path]:
    """Return sorted PE files (``.exe``, ``.dll``, ``.pyd``) under ``root``."""
    if root.is_file():
        return [root] if _is_pe_filename(root.name) else []
    return sorted(p for p in root.rglob("*") if p.is_file() and _is_pe_filename(p.name))


def resolve_provider_config(env: Mapping[str, str] | None = None) -> SigningProviderConfig | None:
    """Resolve Windows Authenticode provider settings from environment variables.

    Returns ``None`` when no signing provider is configured so callers can skip
    signing in non-release CI or fail closed when ``require_signing=True``.
    """
    source = os.environ if env is None else env
    provider = source.get("WINDOWS_SIGNING_PROVIDER", "auto").strip().lower()
    publisher = source.get("WINDOWS_SIGNING_PUBLISHER", "").strip() or None
    thumbprint = source.get("WINDOWS_SIGNING_THUMBPRINT", "").strip() or None

    if provider in ("", "auto"):
        if all(
            source.get(key, "").strip()
            for key in ("AZURE_SIGNING_ENDPOINT", "AZURE_SIGNING_ACCOUNT", "AZURE_SIGNING_PROFILE")
        ):
            provider = "azure-trusted-signing"
        elif source.get("WINDOWS_SIGNING_PFX_BASE64", "").strip():
            provider = "pfx"
        elif source.get("WINDOWS_SIGNING_CERT_THUMBPRINT", "").strip():
            provider = "cert-thumbprint"
        elif source.get("SIGNPATH_API_TOKEN", "").strip():
            provider = "signpath"
        else:
            return None

    if provider == "azure-trusted-signing":
        required = ("AZURE_SIGNING_ENDPOINT", "AZURE_SIGNING_ACCOUNT", "AZURE_SIGNING_PROFILE")
        missing = [key for key in required if not source.get(key, "").strip()]
        if missing:
            raise SigningConfigurationError(
                f"azure-trusted-signing provider missing required variables: {', '.join(missing)}"
            )
        ts_url = source.get("WINDOWS_SIGNING_TIMESTAMP_URL", "").strip() or AZURE_TIMESTAMP_URL
        return SigningProviderConfig(
            provider="azure-trusted-signing",
            timestamp_url=ts_url,
            publisher=publisher,
            thumbprint=thumbprint,
            settings={
                "endpoint": source["AZURE_SIGNING_ENDPOINT"].strip(),
                "account": source["AZURE_SIGNING_ACCOUNT"].strip(),
                "profile": source["AZURE_SIGNING_PROFILE"].strip(),
                "dlib_path": source.get("AZURE_SIGNING_DLIB", "").strip(),
            },
        )

    if provider in ("pfx", "pkcs12"):
        missing = [
            key
            for key in ("WINDOWS_SIGNING_PFX_BASE64", "WINDOWS_SIGNING_PFX_PASSWORD")
            if not source.get(key, "").strip()
        ]
        if missing:
            raise SigningConfigurationError(f"pfx provider missing required variables: {', '.join(missing)}")
        ts_url = source.get("WINDOWS_SIGNING_TIMESTAMP_URL", "").strip() or DEFAULT_TIMESTAMP_URL
        return SigningProviderConfig(
            provider="pfx",
            timestamp_url=ts_url,
            publisher=publisher,
            thumbprint=thumbprint,
            settings={
                "pfx_base64": source["WINDOWS_SIGNING_PFX_BASE64"].strip(),
                "pfx_password": source["WINDOWS_SIGNING_PFX_PASSWORD"],
            },
        )

    if provider == "cert-thumbprint":
        cert_sha1 = source.get("WINDOWS_SIGNING_CERT_THUMBPRINT", "").strip()
        if not cert_sha1:
            raise SigningConfigurationError("cert-thumbprint provider missing WINDOWS_SIGNING_CERT_THUMBPRINT")
        ts_url = source.get("WINDOWS_SIGNING_TIMESTAMP_URL", "").strip() or DEFAULT_TIMESTAMP_URL
        return SigningProviderConfig(
            provider="cert-thumbprint",
            timestamp_url=ts_url,
            publisher=publisher,
            thumbprint=thumbprint or cert_sha1,
            settings={
                "cert_thumbprint": cert_sha1,
                "use_machine_store": source.get("WINDOWS_SIGNING_MACHINE_STORE", "0").strip(),
            },
        )

    if provider == "signpath":
        required = (
            "SIGNPATH_API_TOKEN",
            "SIGNPATH_ORGANIZATION_ID",
            "SIGNPATH_PROJECT_SLUG",
            "SIGNPATH_SIGNING_POLICY_SLUG",
        )
        missing = [key for key in required if not source.get(key, "").strip()]
        if missing:
            raise SigningConfigurationError(f"signpath provider missing required variables: {', '.join(missing)}")
        return SigningProviderConfig(
            provider="signpath",
            timestamp_url=source.get("WINDOWS_SIGNING_TIMESTAMP_URL", "").strip() or DEFAULT_TIMESTAMP_URL,
            publisher=publisher,
            thumbprint=thumbprint,
            settings={
                "organization_id": source["SIGNPATH_ORGANIZATION_ID"].strip(),
                "project_slug": source["SIGNPATH_PROJECT_SLUG"].strip(),
                "signing_policy_slug": source["SIGNPATH_SIGNING_POLICY_SLUG"].strip(),
            },
        )

    raise SigningConfigurationError(f"Unsupported WINDOWS_SIGNING_PROVIDER: {provider!r}")


def find_signtool() -> Path:
    """Locate ``signtool.exe`` on PATH or in the Windows Kits SDK."""
    on_path = shutil.which("signtool.exe") or shutil.which("signtool")
    if on_path:
        return Path(on_path)

    kits_root = Path(os.environ.get("PROGRAMFILES(X86)", r"C:\Program Files (x86)")) / "Windows Kits" / "10" / "bin"
    if kits_root.is_dir():
        candidates = sorted(kits_root.glob("*/x64/signtool.exe"), reverse=True)
        if candidates:
            return candidates[0]
    raise AuthenticodeError("signtool.exe not found on PATH or under Windows Kits 10")


def _run_powershell_json(script: str) -> object:
    pwsh = shutil.which("pwsh") or shutil.which("powershell")
    if not pwsh:
        raise AuthenticodeError("PowerShell (pwsh or powershell) is required for Authenticode verification")
    proc = subprocess.run(
        [pwsh, "-NoProfile", "-NonInteractive", "-Command", script],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise AuthenticodeError(f"PowerShell failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}")
    raw = proc.stdout.strip()
    if not raw:
        raise AuthenticodeError("PowerShell returned empty output")
    return json.loads(raw)


def verify_pe_signature(
    path: Path,
    *,
    expected_publisher: str | None = None,
    expected_thumbprint: str | None = None,
    require_timestamp: bool = True,
    require_identity: bool = False,
) -> PeSignatureStatus:
    """Verify a Windows PE file's Authenticode signature and timestamp.

    ``require_identity`` is the release gate: it pins the signer subject and
    certificate thumbprint to the values configured for the release and
    requires an RFC 3161 counter-signature. Ordinary verification keeps the
    historical lenient behavior.
    """
    if not path.is_file():
        raise FileNotFoundError(f"PE file not found: {path}")

    if require_identity:
        expected_publisher, expected_thumbprint = _require_release_identity(
            expected_publisher, expected_thumbprint
        )

    escaped = str(path.resolve()).replace("'", "''")
    ps_script = (
        f"$sig = Get-AuthenticodeSignature -LiteralPath '{escaped}'; "
        "[PSCustomObject]@{"
        "Status = [string]$sig.Status; "
        "StatusMessage = [string]$sig.StatusMessage; "
        "SignerSubject = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Subject } else { $null }; "
        "SignerThumbprint = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Thumbprint } else { $null }; "
        "HasTimestamp = ($null -ne $sig.TimeStamperCertificate)"
        "} | ConvertTo-Json -Compress"
    )
    data = _run_powershell_json(ps_script)
    if not isinstance(data, dict):
        raise SignatureVerificationError(f"Unexpected verification payload for {path}")

    has_timestamp = bool(data.get("HasTimestamp"))
    # Scope timestamp inspection to the signer Windows validated and require
    # a non-empty, cryptographically bound RFC 3161 token. Neither the time
    # stamper certificate EKU nor a raw OID scan can prove that binding.
    signer_thumbprint = data.get("SignerThumbprint")
    protocol = (
        pe_timestamp_protocol(path, signer_thumbprint) if has_timestamp else NO_TIMESTAMP_PROTOCOL
    )
    status = PeSignatureStatus(
        path=str(path),
        status=str(data.get("Status") or ""),
        status_message=str(data.get("StatusMessage") or ""),
        signer_subject=data.get("SignerSubject"),
        signer_thumbprint=data.get("SignerThumbprint"),
        has_timestamp=has_timestamp,
        timestamp_protocol=protocol,
    )
    if status.status != "Valid":
        raise SignatureVerificationError(
            f"{path.name}: Authenticode status is {status.status!r} ({status.status_message})"
        )
    if require_timestamp and not status.has_timestamp:
        raise SignatureVerificationError(f"{path.name}: Authenticode signature is missing a timestamp")
    if require_timestamp and require_identity and status.timestamp_protocol != RFC3161_PROTOCOL:
        raise SignatureVerificationError(
            f"{path.name}: timestamp protocol is {status.timestamp_protocol!r}, RFC 3161 is required"
        )
    if expected_publisher and not _subject_matches(status.signer_subject, expected_publisher):
        raise SignatureVerificationError(
            f"{path.name}: signer subject {status.signer_subject!r} does not exactly match expected {expected_publisher!r}"
        )
    if expected_thumbprint:
        actual_tp = (status.signer_thumbprint or "").replace(" ", "").upper()
        expected_tp = expected_thumbprint.replace(" ", "").upper()
        if actual_tp != expected_tp:
            raise SignatureVerificationError(
                f"{path.name}: signer thumbprint {actual_tp!r} does not match expected {expected_tp!r}"
            )
    return status


def sign_pe_files(paths: Sequence[Path], config: SigningProviderConfig) -> None:
    """Sign one or more Windows PE files using the resolved provider."""
    pe_paths = [Path(p) for p in paths]
    if not pe_paths:
        raise AuthenticodeError("No PE files provided to sign")

    if config.provider == "pfx":
        settings = config.settings or {}
        signtool = find_signtool()
        pfx_bytes = base64.b64decode(settings["pfx_base64"])
        with tempfile.TemporaryDirectory() as tmp:
            pfx_file = Path(tmp) / "signing.pfx"
            pfx_file.write_bytes(pfx_bytes)
            cmd = [
                str(signtool),
                "sign",
                "/fd",
                "SHA256",
                "/tr",
                config.timestamp_url,
                "/td",
                "SHA256",
                "/f",
                str(pfx_file),
                "/p",
                settings["pfx_password"],
            ] + [str(p) for p in pe_paths]
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode != 0:
                raise AuthenticodeError(
                    f"signtool failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}"
                )
        return

    if config.provider == "cert-thumbprint":
        settings = config.settings or {}
        signtool = find_signtool()
        cmd = [
            str(signtool),
            "sign",
            "/fd",
            "SHA256",
            "/tr",
            config.timestamp_url,
            "/td",
            "SHA256",
            "/sha1",
            settings["cert_thumbprint"],
        ]
        if settings.get("use_machine_store") == "1":
            cmd.append("/sm")
        cmd.extend(str(p) for p in pe_paths)
        proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if proc.returncode != 0:
            raise AuthenticodeError(
                f"signtool failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}"
            )
        return

    if config.provider == "azure-trusted-signing":
        settings = config.settings or {}
        dlib = settings.get("dlib_path") or os.environ.get("AZURE_SIGNING_DLIB", "")
        if dlib:
            signtool = find_signtool()
            with tempfile.TemporaryDirectory() as tmp:
                meta_path = Path(tmp) / "metadata.json"
                meta_path.write_text(
                    json.dumps(
                        {
                            "Endpoint": settings["endpoint"],
                            "CodeSigningAccountName": settings["account"],
                            "CertificateProfileName": settings["profile"],
                        }
                    ),
                    encoding="utf-8",
                )
                cmd = [
                    str(signtool),
                    "sign",
                    "/v",
                    "/fd",
                    "SHA256",
                    "/tr",
                    config.timestamp_url,
                    "/td",
                    "SHA256",
                    "/dlib",
                    dlib,
                    "/dmdf",
                    str(meta_path),
                ] + [str(p) for p in pe_paths]
                proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
                if proc.returncode != 0:
                    raise AuthenticodeError(
                        f"Azure Trusted Signing signtool failed ({proc.returncode}): "
                        f"{proc.stderr.strip() or proc.stdout.strip()}"
                    )
            return
        pwsh = shutil.which("pwsh") or shutil.which("powershell")
        if not pwsh:
            raise AuthenticodeError("PowerShell is required for Invoke-TrustedSigning")
        files_literal = ", ".join("'" + str(p.resolve()).replace("'", "''") + "'" for p in pe_paths)
        ps_script = (
            "Import-Module TrustedSigning -ErrorAction Stop; "
            f"Invoke-TrustedSigning -Endpoint '{settings['endpoint']}' "
            f"-CodeSigningAccountName '{settings['account']}' "
            f"-CertificateProfileName '{settings['profile']}' "
            f"-TimestampRfc3161 '{config.timestamp_url}' "
            f"-Files @({files_literal})"
        )
        proc = subprocess.run(
            [pwsh, "-NoProfile", "-NonInteractive", "-Command", ps_script], capture_output=True, text=True, check=False
        )
        if proc.returncode != 0:
            raise AuthenticodeError(
                f"Invoke-TrustedSigning failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}"
            )
        return

    if config.provider == "signpath":
        raise AuthenticodeError(
            "SignPath signing must run in an isolated SignPath submit-signing-request job; "
            "direct local PE signing is not supported for provider='signpath'."
        )

    raise SigningConfigurationError(f"Unsupported signing provider: {config.provider!r}")


def _record_digest(data: bytes) -> str:
    digest = hashlib.sha256(data).digest()
    encoded = base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")
    return f"sha256={encoded}"


def recompute_wheel_record(wheel_dir: Path) -> Path:
    """Recompute ``*.dist-info/RECORD`` for an unpacked wheel directory."""
    records = list(wheel_dir.glob("*.dist-info/RECORD"))
    if len(records) != 1:
        raise SignatureVerificationError(
            f"Expected exactly one *.dist-info/RECORD in {wheel_dir}, found {len(records)}"
        )
    record_path = records[0]
    record_rel = record_path.relative_to(wheel_dir).as_posix()

    rows: list[str] = []
    for file_path in sorted(p for p in wheel_dir.rglob("*") if p.is_file()):
        rel = file_path.relative_to(wheel_dir).as_posix()
        if rel == record_rel:
            continue
        payload = file_path.read_bytes()
        rows.append(f"{rel},{_record_digest(payload)},{len(payload)}")
    rows.append(f"{record_rel},,")
    record_path.write_bytes(("\n".join(rows) + "\n").encode("utf-8"))
    return record_path


def verify_wheel_record(wheel_path: Path) -> list[str]:
    """Verify ``*.dist-info/RECORD`` hashes and byte sizes against wheel contents."""
    errors: list[str] = []
    with zipfile.ZipFile(str(wheel_path), "r") as zf:
        names = [info.filename for info in zf.infolist() if not info.is_dir()]
        record_names = [name for name in names if name.endswith(".dist-info/RECORD")]
        if len(record_names) != 1:
            return [f"{wheel_path.name}: expected exactly one *.dist-info/RECORD, found {len(record_names)}"]
        record_name = record_names[0]
        raw_record = zf.read(record_name).decode("utf-8")
        recorded: dict[str, tuple] = {}
        for row in csv.reader(raw_record.splitlines()):
            if not row:
                continue
            if len(row) != 3:
                errors.append(f"{wheel_path.name}: malformed RECORD row {row!r}")
                continue
            member, digest, size_str = row
            recorded[member] = (digest, size_str)

        for member in names:
            if member not in recorded:
                errors.append(f"{wheel_path.name}: member {member!r} missing from RECORD")
                continue
            digest, size_str = recorded[member]
            if member == record_name:
                if digest or size_str:
                    errors.append(f"{wheel_path.name}: RECORD self-entry must have empty digest and size")
                continue
            payload = zf.read(member)
            expected_digest = _record_digest(payload)
            if digest != expected_digest:
                errors.append(f"{wheel_path.name}: {member} digest {digest!r} != {expected_digest!r}")
            if size_str != str(len(payload)):
                errors.append(f"{wheel_path.name}: {member} size {size_str!r} != {len(payload)!r}")

        extra = sorted(set(recorded) - set(names))
        for member in extra:
            errors.append(f"{wheel_path.name}: RECORD references missing member {member!r}")
    return errors


def _repack_zip_from_dir(source_dir: Path, archive_path: Path) -> None:
    tmp_archive = archive_path.with_suffix(archive_path.suffix + ".tmp")
    with zipfile.ZipFile(str(tmp_archive), "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(p for p in source_dir.rglob("*") if p.is_file()):
            arcname = file_path.relative_to(source_dir).as_posix()
            zf.write(str(file_path), arcname=arcname)
    tmp_archive.replace(archive_path)


def _missing_identity_message(artifact: str) -> str:
    return (
        f"Windows Authenticode signing is required for public release artifact {artifact}, "
        "but no approved Windows publisher identity or signing provider credentials are configured "
        "(expected WINDOWS_SIGNING_PROVIDER with AZURE_SIGNING_*, WINDOWS_SIGNING_PFX_BASE64, "
        "WINDOWS_SIGNING_CERT_THUMBPRINT, or SIGNPATH_API_TOKEN)."
    )


def sign_and_verify_wheel(
    wheel_path: Path,
    config: SigningProviderConfig | None,
    *,
    require_signing: bool = False,
    expect_pe: bool = True,
    expected_publisher: str | None = None,
    expected_thumbprint: str | None = None,
    require_identity: bool = False,
) -> dict[str, object]:
    """Sign Windows PE files inside ``wheel_path``, update RECORD, and verify."""
    if not wheel_path.is_file():
        raise FileNotFoundError(f"Wheel not found: {wheel_path}")

    with tempfile.TemporaryDirectory() as tmp:
        unpack_dir = Path(tmp) / "wheel"
        with zipfile.ZipFile(str(wheel_path), "r") as zf:
            zf.extractall(str(unpack_dir))
        pe_files = discover_pe_files(unpack_dir)
        if expect_pe and not pe_files:
            raise SignatureVerificationError(f"{wheel_path.name}: expected at least one Windows PE file, found none")

        if pe_files:
            if config is None:
                if require_signing:
                    raise MissingSigningIdentityError(_missing_identity_message(wheel_path.name))
            else:
                sign_pe_files(pe_files, config)
                recompute_wheel_record(unpack_dir)
                _repack_zip_from_dir(unpack_dir, wheel_path)

    return verify_wheel(
        wheel_path,
        require_signing=require_signing,
        expect_pe=expect_pe,
        expected_publisher=expected_publisher or (config.publisher if config else None),
        expected_thumbprint=expected_thumbprint or (config.thumbprint if config else None),
        require_identity=require_identity,
    )


def verify_wheel(
    wheel_path: Path,
    *,
    require_signing: bool = False,
    expect_pe: bool = True,
    expected_publisher: str | None = None,
    expected_thumbprint: str | None = None,
    require_identity: bool = False,
) -> dict[str, object]:
    """Verify wheel ``RECORD`` integrity and (when required) PE Authenticode signatures."""
    record_errors = verify_wheel_record(wheel_path)
    if record_errors:
        raise SignatureVerificationError("; ".join(record_errors))

    verified: list[dict[str, object]] = []
    with tempfile.TemporaryDirectory() as tmp:
        unpack_dir = Path(tmp) / "wheel"
        with zipfile.ZipFile(str(wheel_path), "r") as zf:
            zf.extractall(str(unpack_dir))
        pe_files = discover_pe_files(unpack_dir)
        if expect_pe and not pe_files:
            raise SignatureVerificationError(f"{wheel_path.name}: expected at least one Windows PE file, found none")
        if require_signing:
            for pe in pe_files:
                status = verify_pe_signature(
                    pe,
                    expected_publisher=expected_publisher,
                    expected_thumbprint=expected_thumbprint,
                    require_timestamp=True,
                    require_identity=require_identity,
                )
                verified.append(
                    {
                        "member": pe.relative_to(unpack_dir).as_posix(),
                        "status": status.status,
                        "signer_subject": status.signer_subject,
                        "signer_thumbprint": status.signer_thumbprint,
                        "has_timestamp": status.has_timestamp,
                        "timestamp_protocol": status.timestamp_protocol,
                    }
                )
    return {
        "artifact": wheel_path.name,
        "pe_count": len(pe_files),
        "signed_verified": require_signing,
        "verified_pes": verified,
    }


def sign_and_verify_pe(
    pe_path: Path,
    config: SigningProviderConfig | None,
    *,
    require_signing: bool = False,
    expected_publisher: str | None = None,
    expected_thumbprint: str | None = None,
    require_identity: bool = False,
) -> dict[str, object]:
    """Sign a standalone Windows PE file (if configured) and verify it."""
    if not pe_path.is_file():
        raise FileNotFoundError(f"PE file not found: {pe_path}")
    if config is None:
        if require_signing:
            raise MissingSigningIdentityError(_missing_identity_message(pe_path.name))
        return {"artifact": pe_path.name, "signed_verified": False}

    sign_pe_files([pe_path], config)
    status = verify_pe_signature(
        pe_path,
        expected_publisher=expected_publisher or config.publisher,
        expected_thumbprint=expected_thumbprint or config.thumbprint,
        require_timestamp=True,
        require_identity=require_identity,
    )
    return {
        "artifact": pe_path.name,
        "signed_verified": True,
        "signer_subject": status.signer_subject,
        "signer_thumbprint": status.signer_thumbprint,
        "has_timestamp": status.has_timestamp,
        "timestamp_protocol": status.timestamp_protocol,
    }


def verify_zip_pes(
    zip_path: Path,
    *,
    require_signing: bool = False,
    expect_pe: bool = True,
    expected_publisher: str | None = None,
    expected_thumbprint: str | None = None,
    require_identity: bool = False,
) -> dict[str, object]:
    """Verify every Windows PE inside a ZIP archive."""
    if not zip_path.is_file():
        raise FileNotFoundError(f"ZIP archive not found: {zip_path}")
    verified: list[dict[str, object]] = []
    with tempfile.TemporaryDirectory() as tmp:
        unpack_dir = Path(tmp) / "zip"
        with zipfile.ZipFile(str(zip_path), "r") as zf:
            zf.extractall(str(unpack_dir))
        pe_files = discover_pe_files(unpack_dir)
        if expect_pe and not pe_files:
            raise SignatureVerificationError(f"{zip_path.name}: expected at least one Windows PE file, found none")
        if require_signing:
            for pe in pe_files:
                status = verify_pe_signature(
                    pe,
                    expected_publisher=expected_publisher,
                    expected_thumbprint=expected_thumbprint,
                    require_timestamp=True,
                    require_identity=require_identity,
                )
                verified.append(
                    {
                        "member": pe.relative_to(unpack_dir).as_posix(),
                        "status": status.status,
                        "signer_subject": status.signer_subject,
                        "signer_thumbprint": status.signer_thumbprint,
                        "has_timestamp": status.has_timestamp,
                    }
                )
    return {
        "artifact": zip_path.name,
        "pe_count": len(pe_files),
        "signed_verified": require_signing,
        "verified_pes": verified,
    }


def _parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Windows Authenticode signing and verification gate.")
    subparsers = parser.add_subparsers(dest="command", required=True)

    for cmd_name in ("sign-wheel", "verify-wheel", "sign-pe", "verify-pe", "verify-zip"):
        sub = subparsers.add_parser(cmd_name)
        sub.add_argument("targets", nargs="+", type=Path)
        sub.add_argument("--require-signing", action="store_true")
        sub.add_argument("--allow-no-pe", action="store_true")
        sub.add_argument("--publisher", default=None)
        sub.add_argument("--thumbprint", default=None)

    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entrypoint for Windows Authenticode signing and verification."""
    args = _parse_args(argv)
    try:
        config = resolve_provider_config()
        results = []
        for target in args.targets:
            if args.command == "sign-wheel":
                results.append(
                    sign_and_verify_wheel(
                        target,
                        config,
                        require_signing=args.require_signing,
                        expect_pe=not args.allow_no_pe,
                        expected_publisher=args.publisher,
                        expected_thumbprint=args.thumbprint,
                        require_identity=args.require_signing,
                    )
                )
            elif args.command == "verify-wheel":
                results.append(
                    verify_wheel(
                        target,
                        require_signing=args.require_signing,
                        expect_pe=not args.allow_no_pe,
                        expected_publisher=args.publisher or (config.publisher if config else None),
                        expected_thumbprint=args.thumbprint or (config.thumbprint if config else None),
                        require_identity=args.require_signing,
                    )
                )
            elif args.command == "sign-pe":
                results.append(
                    sign_and_verify_pe(
                        target,
                        config,
                        require_signing=args.require_signing,
                        expected_publisher=args.publisher,
                        expected_thumbprint=args.thumbprint,
                        require_identity=args.require_signing,
                    )
                )
            elif args.command == "verify-pe":
                if args.require_signing:
                    status = verify_pe_signature(
                        target,
                        expected_publisher=args.publisher or (config.publisher if config else None),
                        expected_thumbprint=args.thumbprint or (config.thumbprint if config else None),
                        require_timestamp=True,
                        require_identity=True,
                    )
                    results.append(
                        {
                            "artifact": target.name,
                            "status": status.status,
                            "has_timestamp": status.has_timestamp,
                            "timestamp_protocol": status.timestamp_protocol,
                        }
                    )
                else:
                    results.append({"artifact": target.name, "signed_verified": False})
            elif args.command == "verify-zip":
                results.append(
                    verify_zip_pes(
                        target,
                        require_signing=args.require_signing,
                        expect_pe=not args.allow_no_pe,
                        expected_publisher=args.publisher or (config.publisher if config else None),
                        expected_thumbprint=args.thumbprint or (config.thumbprint if config else None),
                        require_identity=args.require_signing,
                    )
                )
        print(json.dumps(results, indent=2))
        return 0
    except AuthenticodeError as exc:
        print(f"::error::{exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
