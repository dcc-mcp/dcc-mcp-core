#!/usr/bin/env python3
"""Package and verify feature-selective dcc-mcp-ffi native SDK artifacts.

Packages an already-built `dcc-mcp-ffi` cdylib (plus Windows import library,
C ABI header, relocatable CMake config, license notices, and a SHA-256
`manifest.json`) without rebuilding any Rust target. The companion `verify`
command enforces fail-closed artifact integrity checks, including rejecting
Windows packages that contain an import `.lib` without the runtime `.dll`.
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
from pathlib import PurePosixPath
import re
import shutil
import stat
import sys
import tarfile
import tempfile
from typing import Iterator
from typing import Sequence
from zipfile import ZIP_DEFLATED
from zipfile import ZipFile
from zipfile import ZipInfo

REPO_ROOT = Path(__file__).resolve().parents[2]
HEADER_SOURCE = REPO_ROOT / "crates" / "dcc-mcp-ffi" / "include" / "dcc_mcp_abi.h"
CMAKE_TEMPLATE_DIR = REPO_ROOT / "templates" / "native-sdk-cmake"
NOTICE_FILES = ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.txt")
OPTIONAL_NOTICE_FILES = ("THIRD_PARTY_LICENSES.txt",)
BASE_FEATURES = ("control-plane", "runtime")
SUPPORTED_OPTIONAL_FEATURES = ("gateway-inproc", "marketplace")
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_SAFE_PART_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._+-]*$")

PLATFORM_SPECS: dict[str, dict[str, str | None]] = {
    "windows-x86_64": {
        "os": "windows",
        "arch": "x86_64",
        "runtime_rel": "bin/dcc_mcp_ffi.dll",
        "implib_rel": "lib/dcc_mcp_ffi.dll.lib",
        "default_format": "zip",
        "default_triple": "x86_64-pc-windows-msvc",
    },
    "windows-aarch64": {
        "os": "windows",
        "arch": "aarch64",
        "runtime_rel": "bin/dcc_mcp_ffi.dll",
        "implib_rel": "lib/dcc_mcp_ffi.dll.lib",
        "default_format": "zip",
        "default_triple": "aarch64-pc-windows-msvc",
    },
    "linux-x86_64": {
        "os": "linux",
        "arch": "x86_64",
        "runtime_rel": "lib/libdcc_mcp_ffi.so",
        "implib_rel": None,
        "default_format": "tar.gz",
        "default_triple": "x86_64-unknown-linux-gnu",
    },
    "linux-aarch64": {
        "os": "linux",
        "arch": "aarch64",
        "runtime_rel": "lib/libdcc_mcp_ffi.so",
        "implib_rel": None,
        "default_format": "tar.gz",
        "default_triple": "aarch64-unknown-linux-gnu",
    },
    "macos-x86_64": {
        "os": "macos",
        "arch": "x86_64",
        "runtime_rel": "lib/libdcc_mcp_ffi.dylib",
        "implib_rel": None,
        "default_format": "tar.gz",
        "default_triple": "x86_64-apple-darwin",
    },
    "macos-aarch64": {
        "os": "macos",
        "arch": "aarch64",
        "runtime_rel": "lib/libdcc_mcp_ffi.dylib",
        "implib_rel": None,
        "default_format": "tar.gz",
        "default_triple": "aarch64-apple-darwin",
    },
    "macos-universal2": {
        "os": "macos",
        "arch": "universal2",
        "runtime_rel": "lib/libdcc_mcp_ffi.dylib",
        "implib_rel": None,
        "default_format": "tar.gz",
        "default_triple": "universal2-apple-darwin",
    },
}


class NativeSdkError(ValueError):
    """Raised when packaging or verifying a native SDK artifact fails."""


def sha256_file(path: Path) -> str:
    """Return the lowercase SHA-256 hex digest of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _validate_part(value: str, label: str) -> str:
    if not value or not _SAFE_PART_RE.fullmatch(value):
        raise NativeSdkError(f"invalid {label}: {value!r}")
    return value


def _validate_rel_path(raw: str) -> str:
    if not raw or raw.startswith("/") or raw.startswith("\\") or "\\" in raw:
        raise NativeSdkError(f"unsafe relative path in manifest or archive: {raw!r}")
    if len(raw) >= 2 and raw[1] == ":":
        raise NativeSdkError(f"absolute Windows path is not allowed: {raw!r}")
    parts = PurePosixPath(raw).parts
    if not parts or any(part in ("", ".", "..") for part in parts):
        raise NativeSdkError(f"path traversal detected: {raw!r}")
    return "/".join(parts)


def read_workspace_version(cargo_toml: Path | None = None) -> str:
    """Read workspace.package.version from Cargo.toml without third-party TOML deps."""
    path = cargo_toml or (REPO_ROOT / "Cargo.toml")
    text = path.read_bytes().decode("utf-8")
    in_ws_pkg = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_ws_pkg = stripped == "[workspace.package]"
            continue
        if in_ws_pkg and stripped.startswith("version"):
            match = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    raise NativeSdkError(f"could not determine workspace.package.version from {path}")


def parse_abi_version(header_path: Path) -> dict[str, object]:
    """Parse DCC_MCP_ABI_{MAJOR,MINOR,PATCH} constants from dcc_mcp_abi.h."""
    if not header_path.is_file():
        raise NativeSdkError(f"ABI header not found: {header_path}")
    text = header_path.read_bytes().decode("utf-8")
    values: dict[str, int] = {}
    for key in ("MAJOR", "MINOR", "PATCH"):
        match = re.search(rf"^\s*#define\s+DCC_MCP_ABI_{key}\s+(\d+)\b", text, re.MULTILINE)
        if not match:
            raise NativeSdkError(f"missing #define DCC_MCP_ABI_{key} in {header_path}")
        values[key.lower()] = int(match.group(1))
    return {
        "major": values["major"],
        "minor": values["minor"],
        "patch": values["patch"],
        "string": f"{values['major']}.{values['minor']}.{values['patch']}",
    }


def normalize_features(raw_features: str | None) -> tuple[list[str], str]:
    """Return sorted enabled features (including base features) and profile name."""
    optional: list[str] = []
    if raw_features:
        for item in raw_features.split(","):
            name = item.strip()
            if not name:
                continue
            if name in BASE_FEATURES:
                continue
            if name not in SUPPORTED_OPTIONAL_FEATURES:
                raise NativeSdkError(
                    f"unsupported dcc-mcp-ffi feature {name!r}; expected one of {SUPPORTED_OPTIONAL_FEATURES}"
                )
            if name not in optional:
                optional.append(name)
    optional.sort()
    all_features = sorted(list(BASE_FEATURES) + optional)
    if not optional:
        profile = "default"
    elif len(optional) == 1:
        profile = optional[0]
    else:
        profile = "full" if tuple(optional) == SUPPORTED_OPTIONAL_FEATURES else "+".join(optional)
    return all_features, profile


def _render_template(template_path: Path, substitutions: dict[str, str]) -> bytes:
    if not template_path.is_file():
        raise NativeSdkError(f"CMake template not found: {template_path}")
    text = template_path.read_bytes().decode("utf-8").replace("\r\n", "\n")
    for key, value in substitutions.items():
        text = text.replace(f"@{key}@", value)
    leftover = re.findall(r"@DCC_MCP_FFI_[A-Z0-9_]+@", text)
    if leftover:
        raise NativeSdkError(f"unsubstituted template placeholders in {template_path}: {leftover}")
    return text.encode("utf-8")


@contextmanager
def _checksums_lock(lock_path: Path) -> Iterator[None]:
    """Acquire an advisory cross-platform exclusive lock for shared manifest updates."""
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+b") as handle:
        if os.name == "nt":
            import msvcrt

            handle.seek(0)
            if handle.tell() == 0 and lock_path.stat().st_size == 0:
                handle.write(b"\0")
                handle.flush()
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
            try:
                yield
            finally:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def _atomic_write_bytes(target: Path, data: bytes) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".tmp", dir=str(target.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
            fh.flush()
            os.fsync(fh.fileno())
        tmp_path.replace(target)
    except BaseException:
        tmp_path.unlink(missing_ok=True)
        raise


def _write_sidecar_and_manifest(archive_path: Path, checksums_path: Path | None) -> str:
    digest = sha256_file(archive_path)
    line = f"{digest}  {archive_path.name}\n"
    sidecar = archive_path.with_name(archive_path.name + ".sha256")
    _atomic_write_bytes(sidecar, line.encode("utf-8"))
    if checksums_path is not None:
        lock_path = checksums_path.with_name(checksums_path.name + ".lock")
        with _checksums_lock(lock_path):
            existing: list[str] = []
            if checksums_path.is_file():
                for raw_line in checksums_path.read_bytes().decode("utf-8").splitlines():
                    if raw_line.strip() and not raw_line.endswith(f"  {archive_path.name}"):
                        existing.append(raw_line)
            existing.append(line.strip())
            _atomic_write_bytes(checksums_path, ("\n".join(sorted(existing)) + "\n").encode("utf-8"))
    return digest


def _read_expected_sha256(archive_path: Path, expected_sha256: str | None, require_sha256: bool) -> str | None:
    if expected_sha256 is not None:
        normalized = expected_sha256.strip().lower()
        if not _SHA256_RE.fullmatch(normalized):
            raise NativeSdkError(f"invalid expected SHA-256 digest: {expected_sha256!r}")
        return normalized
    sidecar = archive_path.with_name(archive_path.name + ".sha256")
    if sidecar.is_file():
        first_line = sidecar.read_bytes().decode("utf-8").splitlines()[0].strip()
        parts = first_line.split()
        if not parts or not _SHA256_RE.fullmatch(parts[0].lower()):
            raise NativeSdkError(f"invalid SHA-256 sidecar format: {sidecar}")
        return parts[0].lower()
    if require_sha256:
        raise NativeSdkError(f"missing required SHA-256 sidecar for {archive_path}")
    return None


def _build_archive(stage_dir: Path, archive_path: Path, archive_format: str) -> None:
    top_name = stage_dir.name
    files = sorted(p for p in stage_dir.rglob("*") if p.is_file())
    if archive_format == "zip":
        with ZipFile(archive_path, "w", ZIP_DEFLATED) as zf:
            for src in files:
                rel = src.relative_to(stage_dir).as_posix()
                info = ZipInfo.from_file(src, arcname=f"{top_name}/{rel}")
                info.compress_type = ZIP_DEFLATED
                info.external_attr = (stat.S_IFREG | 0o644) << 16
                with src.open("rb") as fh, zf.open(info, "w") as out:
                    shutil.copyfileobj(fh, out)
    elif archive_format == "tar.gz":
        with tarfile.open(archive_path, "w:gz") as tf:
            for src in files:
                rel = src.relative_to(stage_dir).as_posix()
                info = tf.gettarinfo(str(src), arcname=f"{top_name}/{rel}")
                info.uid = 0
                info.gid = 0
                info.uname = ""
                info.gname = ""
                info.mode = 0o755 if src.suffix in (".so", ".dylib") else 0o644
                with src.open("rb") as fh:
                    tf.addfile(info, fh)
    else:
        raise NativeSdkError(f"unsupported archive format: {archive_format!r}")


def _ensure_within_dir(target: Path, root: Path, raw_entry: str) -> None:
    try:
        target.relative_to(root)
    except ValueError as exc:
        raise NativeSdkError(f"archive extraction escaped target dir: {raw_entry!r}") from exc


def safe_extract_archive(archive_path: Path, dest_dir: Path) -> Path:
    """Safely extract a .zip or .tar.gz SDK archive and return its single top-level root."""
    if not archive_path.is_file():
        raise NativeSdkError(f"SDK archive not found: {archive_path}")
    dest_dir.mkdir(parents=True, exist_ok=True)
    resolved_dest = dest_dir.resolve()
    seen: set = set()
    top_dirs: set = set()

    if archive_path.name.endswith(".zip"):
        with ZipFile(archive_path, "r") as zf:
            for info in zf.infolist():
                if info.is_dir():
                    continue
                unix_mode = info.external_attr >> 16
                if stat.S_ISLNK(unix_mode):
                    raise NativeSdkError(f"symlink entry is not allowed in SDK archive: {info.filename!r}")
                rel = _validate_rel_path(info.filename)
                if rel in seen:
                    raise NativeSdkError(f"duplicate archive entry: {rel!r}")
                seen.add(rel)
                top_dirs.add(rel.split("/", 1)[0])
                target = (resolved_dest / rel).resolve()
                _ensure_within_dir(target, resolved_dest, rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                with zf.open(info, "r") as src, target.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
    elif archive_path.name.endswith(".tar.gz") or archive_path.name.endswith(".tgz"):
        with tarfile.open(archive_path, "r:gz") as tf:
            for member in tf.getmembers():
                if member.isdir():
                    continue
                if not member.isfile():
                    raise NativeSdkError(
                        f"non-regular entry (symlink/device/fifo) not allowed in SDK archive: {member.name!r}"
                    )
                rel = _validate_rel_path(member.name)
                if rel in seen:
                    raise NativeSdkError(f"duplicate archive entry: {rel!r}")
                seen.add(rel)
                top_dirs.add(rel.split("/", 1)[0])
                target = (resolved_dest / rel).resolve()
                _ensure_within_dir(target, resolved_dest, rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                src = tf.extractfile(member)
                if src is None:
                    raise NativeSdkError(f"could not read archive entry: {member.name!r}")
                with src, target.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
    else:
        raise NativeSdkError(f"unsupported archive extension: {archive_path.name!r}")

    if len(top_dirs) != 1:
        raise NativeSdkError(f"SDK archive must contain a single top-level directory, got {sorted(top_dirs)}")
    root = dest_dir / next(iter(top_dirs))
    if not root.is_dir():
        raise NativeSdkError(f"extracted SDK root directory missing: {root}")
    return root


def package_sdk(
    *,
    platform: str,
    runtime_lib: Path,
    implib: Path | None = None,
    out_dir: Path,
    version: str | None = None,
    features: str | None = None,
    profile_override: str | None = None,
    target_triple: str | None = None,
    archive_format: str | None = None,
    header_path: Path | None = None,
    notice_root: Path | None = None,
    provenance: dict[str, str | None] | None = None,
    checksums_path: Path | None = None,
) -> dict[str, object]:
    """Package a pre-built dcc-mcp-ffi artifact into a relocatable SDK archive."""
    if platform not in PLATFORM_SPECS:
        raise NativeSdkError(f"unsupported platform {platform!r}; expected one of {sorted(PLATFORM_SPECS)}")
    spec = PLATFORM_SPECS[platform]
    resolved_version = _validate_part(version or read_workspace_version(), "version")
    enabled_features, derived_profile = normalize_features(features)
    profile = _validate_part(profile_override or derived_profile, "profile")
    resolved_format = archive_format or str(spec["default_format"])
    if resolved_format not in ("zip", "tar.gz"):
        raise NativeSdkError(f"unsupported archive format: {resolved_format!r}")

    if not runtime_lib.is_file():
        raise NativeSdkError(f"runtime library not found: {runtime_lib}")
    if spec["os"] == "windows" and (implib is None or not implib.is_file()):
        raise NativeSdkError(
            f"Windows native SDK requires import library alongside runtime DLL (missing implib: {implib})"
        )

    src_header = header_path or HEADER_SOURCE
    abi = parse_abi_version(src_header)
    notices_dir = notice_root or REPO_ROOT

    package_stem = f"dcc-mcp-ffi-{resolved_version}-{profile}-{platform}"
    out_dir.mkdir(parents=True, exist_ok=True)
    stage_parent = Path(tempfile.mkdtemp(prefix=f".staging-{package_stem}-", dir=str(out_dir)))
    stage_dir = stage_parent / package_stem
    stage_dir.mkdir(parents=True, exist_ok=True)

    try:
        # 1. Header
        include_dst = stage_dir / "include" / "dcc_mcp_abi.h"
        include_dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(str(src_header), str(include_dst))

        # 2. Runtime library (and Windows import library)
        runtime_rel = str(spec["runtime_rel"])
        runtime_dst = stage_dir / runtime_rel
        runtime_dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(str(runtime_lib), str(runtime_dst))

        implib_rel = spec["implib_rel"]
        if implib_rel is not None and implib is not None:
            implib_dst = stage_dir / implib_rel
            implib_dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(str(implib), str(implib_dst))

        # 3. CMake package config + version check
        cmake_dir = stage_dir / "lib" / "cmake" / "dcc_mcp_ffi"
        cmake_dir.mkdir(parents=True, exist_ok=True)
        subs = {
            "DCC_MCP_FFI_PACKAGE_VERSION": resolved_version,
            "DCC_MCP_FFI_ABI_MAJOR": str(abi["major"]),
            "DCC_MCP_FFI_ABI_MINOR": str(abi["minor"]),
            "DCC_MCP_FFI_ABI_PATCH": str(abi["patch"]),
            "DCC_MCP_FFI_PLATFORM": platform,
            "DCC_MCP_FFI_ARCH": str(spec["arch"]),
            "DCC_MCP_FFI_PROFILE": profile,
            "DCC_MCP_FFI_FEATURES": ";".join(enabled_features),
            "DCC_MCP_FFI_INCLUDE_REL": "include",
            "DCC_MCP_FFI_RUNTIME_REL": runtime_rel,
            "DCC_MCP_FFI_IMPLIB_REL": implib_rel or "",
        }
        (cmake_dir / "dcc_mcp_ffiConfig.cmake").write_bytes(
            _render_template(CMAKE_TEMPLATE_DIR / "dcc_mcp_ffiConfig.cmake.in", subs)
        )
        (cmake_dir / "dcc_mcp_ffiConfigVersion.cmake").write_bytes(
            _render_template(CMAKE_TEMPLATE_DIR / "dcc_mcp_ffiConfigVersion.cmake.in", subs)
        )

        # 4. License & notice files
        for name in NOTICE_FILES:
            src_notice = notices_dir / name
            if not src_notice.is_file():
                raise NativeSdkError(f"required license notice file missing: {src_notice}")
            shutil.copy2(str(src_notice), str(stage_dir / name))
        for name in OPTIONAL_NOTICE_FILES:
            src_notice = notices_dir / name
            if src_notice.is_file():
                shutil.copy2(str(src_notice), str(stage_dir / name))

        # 5. Compute file inventory & manifest.json
        files_inventory: list[dict[str, object]] = []
        for entry in sorted(p for p in stage_dir.rglob("*") if p.is_file()):
            rel = entry.relative_to(stage_dir).as_posix()
            files_inventory.append(
                {
                    "path": rel,
                    "size": entry.stat().st_size,
                    "sha256": sha256_file(entry),
                }
            )

        clean_provenance = {k: v for k, v in (provenance or {}).items() if v}
        manifest: dict[str, object] = {
            "schema_version": 1,
            "package": "dcc-mcp-ffi",
            "version": resolved_version,
            "abi": abi,
            "platform": platform,
            "arch": spec["arch"],
            "target_triple": target_triple or spec["default_triple"],
            "profile": profile,
            "features": enabled_features,
            "capabilities": {
                "embedded_runtime": True,
                "control_plane": True,
                "main_thread_pump": True,
                "gateway_inproc": "gateway-inproc" in enabled_features,
                "marketplace": "marketplace" in enabled_features,
            },
            "layout": {
                "include": "include",
                "header": "include/dcc_mcp_abi.h",
                "runtime_library": runtime_rel,
                "import_library": implib_rel,
                "cmake_config_dir": "lib/cmake/dcc_mcp_ffi",
            },
            "provenance": clean_provenance,
            "files": files_inventory,
        }
        (stage_dir / "manifest.json").write_bytes(
            (json.dumps(manifest, indent=2, sort_keys=True) + "\n").encode("utf-8")
        )

        # 6. Build archive & checksum sidecar
        ext = ".zip" if resolved_format == "zip" else ".tar.gz"
        archive_path = out_dir / f"{package_stem}{ext}"
        if archive_path.exists():
            archive_path.unlink()
        _build_archive(stage_dir, archive_path, resolved_format)
        archive_digest = _write_sidecar_and_manifest(archive_path, checksums_path)

        # 7. Self-verify the exact packaged archive before returning
        verification = verify_sdk_archive(
            archive_path,
            expected_sha256=archive_digest,
            require_sha256=True,
        )
        return {
            "archive_path": archive_path.as_posix(),
            "archive_sha256": archive_digest,
            "archive_size": archive_path.stat().st_size,
            "runtime_size": runtime_dst.stat().st_size,
            "package_name": package_stem,
            "manifest": manifest,
            "verification": verification,
        }
    finally:
        if stage_parent.exists():
            shutil.rmtree(stage_parent, ignore_errors=True)


def verify_sdk_directory(sdk_root: Path) -> dict[str, object]:
    """Verify an extracted native SDK directory fail-closed."""
    if not sdk_root.is_dir():
        raise NativeSdkError(f"SDK directory not found: {sdk_root}")
    manifest_path = sdk_root / "manifest.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        raise NativeSdkError(f"manifest.json missing or invalid in {sdk_root}")

    try:
        manifest = json.loads(manifest_path.read_bytes().decode("utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise NativeSdkError(f"failed to parse manifest.json: {exc}") from exc

    if not isinstance(manifest, dict) or manifest.get("schema_version") != 1:
        raise NativeSdkError("manifest.json must be an object with schema_version == 1")
    if manifest.get("package") != "dcc-mcp-ffi":
        raise NativeSdkError(f"unexpected package name in manifest: {manifest.get('package')!r}")

    platform = manifest.get("platform")
    if not isinstance(platform, str) or platform not in PLATFORM_SPECS:
        raise NativeSdkError(f"unsupported or missing platform in manifest: {platform!r}")
    spec = PLATFORM_SPECS[platform]

    layout = manifest.get("layout")
    if not isinstance(layout, dict):
        raise NativeSdkError("manifest.json missing layout object")

    runtime_rel = _validate_rel_path(str(spec["runtime_rel"]))
    implib_rel = spec["implib_rel"]
    if layout.get("runtime_library") != runtime_rel:
        raise NativeSdkError(
            f"manifest runtime_library mismatch: expected {runtime_rel!r}, got {layout.get('runtime_library')!r}"
        )
    if layout.get("import_library") != implib_rel:
        raise NativeSdkError(
            f"manifest import_library mismatch: expected {implib_rel!r}, got {layout.get('import_library')!r}"
        )

    # Check platform-critical binaries BEFORE generic manifest loop for crisp diagnostics.
    runtime_path = sdk_root / runtime_rel
    if spec["os"] == "windows":
        implib_path = sdk_root / str(implib_rel)
        if not runtime_path.is_file() and implib_path.is_file():
            raise NativeSdkError(
                f"Windows SDK artifact gate failed: import library {implib_rel!r} is present "
                f"but runtime DLL {runtime_rel!r} is missing"
            )
        if not runtime_path.is_file():
            raise NativeSdkError(f"Windows SDK missing runtime DLL: {runtime_rel!r}")
        if not implib_path.is_file():
            raise NativeSdkError(f"Windows SDK missing import library: {implib_rel!r}")
    else:
        if not runtime_path.is_file():
            raise NativeSdkError(f"SDK missing shared library: {runtime_rel!r}")

    # Header and ABI consistency check
    header_path = sdk_root / "include" / "dcc_mcp_abi.h"
    if not header_path.is_file():
        raise NativeSdkError("SDK missing include/dcc_mcp_abi.h")
    header_abi = parse_abi_version(header_path)
    if manifest.get("abi") != header_abi:
        raise NativeSdkError(f"manifest ABI {manifest.get('abi')!r} does not match header ABI {header_abi!r}")

    # CMake config check
    cmake_config = sdk_root / "lib" / "cmake" / "dcc_mcp_ffi" / "dcc_mcp_ffiConfig.cmake"
    cmake_version = sdk_root / "lib" / "cmake" / "dcc_mcp_ffi" / "dcc_mcp_ffiConfigVersion.cmake"
    if not cmake_config.is_file() or not cmake_version.is_file():
        raise NativeSdkError("SDK missing CMake package config files under lib/cmake/dcc_mcp_ffi/")
    cmake_text = cmake_config.read_bytes().decode("utf-8")
    if "IMPORTED_LOCATION" not in cmake_text:
        raise NativeSdkError("dcc_mcp_ffiConfig.cmake must set IMPORTED_LOCATION")
    if spec["os"] == "windows" and "IMPORTED_IMPLIB" not in cmake_text:
        raise NativeSdkError("Windows dcc_mcp_ffiConfig.cmake must set IMPORTED_IMPLIB")

    # Notices check
    for notice in NOTICE_FILES:
        if not (sdk_root / notice).is_file():
            raise NativeSdkError(f"SDK missing required notice file: {notice}")

    # Verify every file recorded in manifest.json
    files = manifest.get("files")
    if not isinstance(files, list) or not files:
        raise NativeSdkError("manifest.json must contain a non-empty files list")

    recorded_paths: dict[str, dict[str, object]] = {}
    for entry in files:
        if not isinstance(entry, dict):
            raise NativeSdkError("manifest files entry must be an object")
        rel = _validate_rel_path(str(entry.get("path", "")))
        if rel in recorded_paths:
            raise NativeSdkError(f"duplicate path in manifest.json: {rel!r}")
        expected_size = entry.get("size")
        expected_hash = str(entry.get("sha256", "")).lower()
        if not isinstance(expected_size, int) or expected_size < 0:
            raise NativeSdkError(f"invalid file size in manifest for {rel!r}: {expected_size!r}")
        if not _SHA256_RE.fullmatch(expected_hash):
            raise NativeSdkError(f"invalid sha256 in manifest for {rel!r}: {expected_hash!r}")
        target = sdk_root / rel
        if not target.is_file() or target.is_symlink():
            raise NativeSdkError(f"manifest file missing or not a regular file: {rel!r}")
        actual_size = target.stat().st_size
        if actual_size != expected_size:
            raise NativeSdkError(f"file size mismatch for {rel!r}: expected {expected_size}, got {actual_size}")
        actual_hash = sha256_file(target)
        if actual_hash != expected_hash:
            raise NativeSdkError(f"SHA-256 mismatch for {rel!r}: expected {expected_hash}, got {actual_hash}")
        recorded_paths[rel] = entry

    required_paths = {
        "include/dcc_mcp_abi.h",
        runtime_rel,
        "lib/cmake/dcc_mcp_ffi/dcc_mcp_ffiConfig.cmake",
        "lib/cmake/dcc_mcp_ffi/dcc_mcp_ffiConfigVersion.cmake",
        *NOTICE_FILES,
    }
    if implib_rel is not None:
        required_paths.add(implib_rel)
    missing_from_manifest = sorted(required_paths - set(recorded_paths))
    if missing_from_manifest:
        raise NativeSdkError(f"required files missing from manifest.json inventory: {missing_from_manifest}")

    # Reject any extra files or symlinks present on disk but absent from manifest.json.
    actual_files: set[str] = set()
    for disk_path in sdk_root.rglob("*"):
        if disk_path.is_symlink():
            rel = disk_path.relative_to(sdk_root).as_posix()
            raise NativeSdkError(f"unexpected symlink in SDK directory: {rel!r}")
        if disk_path.is_file():
            rel = disk_path.relative_to(sdk_root).as_posix()
            if rel != "manifest.json":
                actual_files.add(rel)
    extra_files = sorted(actual_files - set(recorded_paths))
    if extra_files:
        raise NativeSdkError(f"unexpected files not listed in manifest.json: {extra_files}")

    return {
        "ok": True,
        "platform": platform,
        "version": manifest.get("version"),
        "abi": header_abi,
        "profile": manifest.get("profile"),
        "features": manifest.get("features"),
        "file_count": len(recorded_paths),
        "runtime_library": runtime_rel,
        "import_library": implib_rel,
    }


def verify_sdk_archive(
    archive_path: Path,
    *,
    expected_sha256: str | None = None,
    require_sha256: bool = False,
) -> dict[str, object]:
    """Verify archive checksum and extracted SDK payload inside a clean temp dir."""
    import tempfile

    if not archive_path.is_file():
        raise NativeSdkError(f"SDK archive not found: {archive_path}")
    actual_sha = sha256_file(archive_path)
    expected = _read_expected_sha256(archive_path, expected_sha256, require_sha256)
    if expected is not None and actual_sha != expected:
        raise NativeSdkError(f"archive SHA-256 mismatch for {archive_path.name}: expected {expected}, got {actual_sha}")

    with tempfile.TemporaryDirectory(prefix="dcc mcp sdk verify ") as tmp:
        sdk_root = safe_extract_archive(archive_path, Path(tmp))
        result = verify_sdk_directory(sdk_root)
    result["archive_name"] = archive_path.name
    result["archive_sha256"] = actual_sha
    result["checksum_verified"] = expected is not None
    return result


def _parse_provenance(args: argparse.Namespace) -> dict[str, str | None]:
    return {
        "source_commit": args.source_commit,
        "source_ref": args.source_ref,
        "ci_run_id": args.ci_run_id,
        "ci_run_url": args.ci_run_url,
    }


def _cmd_package(args: argparse.Namespace) -> int:
    result = package_sdk(
        platform=args.platform,
        runtime_lib=args.runtime_lib,
        implib=args.implib,
        out_dir=args.out_dir,
        version=args.version,
        features=args.features,
        profile_override=args.profile,
        target_triple=args.target_triple,
        archive_format=args.archive_format,
        header_path=args.header,
        notice_root=args.notice_root,
        provenance=_parse_provenance(args),
        checksums_path=args.checksums_manifest,
    )
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_bytes((json.dumps(result, indent=2, sort_keys=True) + "\n").encode("utf-8"))
    print(json.dumps({"archive_path": result["archive_path"], "archive_sha256": result["archive_sha256"]}))
    return 0


def _cmd_verify(args: argparse.Namespace) -> int:
    if args.archive:
        result = verify_sdk_archive(
            args.archive,
            expected_sha256=args.expected_sha256,
            require_sha256=args.require_sha256,
        )
    else:
        result = verify_sdk_directory(args.sdk_dir)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_bytes((json.dumps(result, indent=2, sort_keys=True) + "\n").encode("utf-8"))
    print(json.dumps(result))
    return 0


def build_parser() -> argparse.ArgumentParser:
    """Create the CLI argument parser."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    pkg = sub.add_parser("package", help="Package a pre-built dcc-mcp-ffi target output.")
    pkg.add_argument("--platform", required=True, choices=sorted(PLATFORM_SPECS))
    pkg.add_argument("--runtime-lib", type=Path, required=True)
    pkg.add_argument("--implib", type=Path, default=None)
    pkg.add_argument("--out-dir", type=Path, required=True)
    pkg.add_argument("--version", default=None)
    pkg.add_argument(
        "--features", default="", help="Comma-separated optional features (e.g. gateway-inproc,marketplace)"
    )
    pkg.add_argument("--profile", default=None)
    pkg.add_argument("--target-triple", default=None)
    pkg.add_argument("--archive-format", choices=("zip", "tar.gz"), default=None)
    pkg.add_argument("--header", type=Path, default=None)
    pkg.add_argument("--notice-root", type=Path, default=None)
    pkg.add_argument("--source-commit", default=None)
    pkg.add_argument("--source-ref", default=None)
    pkg.add_argument("--ci-run-id", default=None)
    pkg.add_argument("--ci-run-url", default=None)
    pkg.add_argument("--checksums-manifest", type=Path, default=None)
    pkg.add_argument("--report", type=Path, default=None)
    pkg.set_defaults(func=_cmd_package)

    ver = sub.add_parser("verify", help="Verify a packaged SDK archive or extracted directory fail-closed.")
    target = ver.add_mutually_exclusive_group(required=True)
    target.add_argument("--archive", type=Path, default=None)
    target.add_argument("--dir", dest="sdk_dir", type=Path, default=None)
    ver.add_argument("--expected-sha256", default=None)
    ver.add_argument("--require-sha256", action="store_true")
    ver.add_argument("--report", type=Path, default=None)
    ver.set_defaults(func=_cmd_verify)
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entry point."""
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except NativeSdkError as exc:
        print(f"native-sdk error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
