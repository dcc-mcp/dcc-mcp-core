#!/usr/bin/env python3
"""Relocated out-of-tree C and C++ smoke runner for packaged dcc-mcp-ffi SDKs.

Extracts the exact packaged archive into a clean temporary directory containing
spaces, verifies its SHA-256 digest and manifest fail-closed, then configures,
builds, and runs separate minimal C and C++ consumers against that relocated
prefix. On Windows the runtime environment strips any inherited SDK/Cargo DLL
search paths so execution proves CMake `$<TARGET_RUNTIME_DLLS:...>` staging.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from typing import Sequence

REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from scripts.release.package_native_sdk import NativeSdkError  # noqa: E402
from scripts.release.package_native_sdk import safe_extract_archive  # noqa: E402
from scripts.release.package_native_sdk import sha256_file  # noqa: E402
from scripts.release.package_native_sdk import verify_sdk_archive  # noqa: E402
from scripts.release.package_native_sdk import verify_sdk_directory  # noqa: E402


def _stripped_consumer_env(sdk_root: Path) -> dict[str, str]:
    """Return an environment with SDK and Cargo target directories removed from PATH."""
    env = dict(os.environ)
    if sys.platform == "win32":
        system_root = env.get("SystemRoot", r"C:\Windows")
        system32 = str(Path(system_root) / "System32")
        env["PATH"] = system32
        return env

    # On POSIX, strip LD_LIBRARY_PATH / DYLD_LIBRARY_PATH entries pointing at the SDK/target.
    blocked = {str(sdk_root.resolve()), str((REPO_ROOT / "target").resolve())}
    for key in ("LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH"):
        raw = env.get(key)
        if not raw:
            continue
        kept = []
        for entry in raw.split(os.pathsep):
            if not entry:
                continue
            resolved = str(Path(entry).resolve())
            if any(resolved.startswith(prefix) for prefix in blocked):
                continue
            kept.append(entry)
        if kept:
            env[key] = os.pathsep.join(kept)
        else:
            env.pop(key, None)
    return env


def _find_executable(build_dir: Path, name: str, config: str) -> Path:
    candidates = [
        build_dir / config / f"{name}.exe",
        build_dir / f"{name}.exe",
        build_dir / config / name,
        build_dir / name,
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise NativeSdkError(f"built consumer executable {name!r} not found under {build_dir}")


def _run_cmd(cmd: list[str], *, env: dict[str, str] | None = None, label: str) -> subprocess.CompletedProcess:
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        raise NativeSdkError(
            f"{label} failed (exit {proc.returncode}):\n"
            f"CMD: {' '.join(cmd)}\n"
            f"STDOUT:\n{proc.stdout}\n"
            f"STDERR:\n{proc.stderr}"
        )
    return proc


def _run_consumer(
    *,
    kind: str,
    source_dir: Path,
    build_dir: Path,
    sdk_root: Path,
    registry_dir: Path,
    exe_name: str,
    expected_marker: str,
    config: str,
    cmake_generator: str | None,
    cmake_arch: str | None,
) -> dict[str, object]:
    configure_cmd = [
        "cmake",
        "-S",
        str(source_dir),
        "-B",
        str(build_dir),
        f"-DCMAKE_PREFIX_PATH={sdk_root}",
    ]
    if cmake_generator:
        configure_cmd.extend(["-G", cmake_generator])
    if cmake_arch:
        configure_cmd.extend(["-A", cmake_arch])
    if sys.platform != "win32":
        configure_cmd.append(f"-DCMAKE_BUILD_TYPE={config}")

    t0 = time.monotonic()
    _run_cmd(configure_cmd, label=f"cmake configure ({kind})")
    t_cfg = time.monotonic()

    build_cmd = ["cmake", "--build", str(build_dir), "--config", config]
    _run_cmd(build_cmd, label=f"cmake build ({kind})")
    t_build = time.monotonic()

    exe = _find_executable(build_dir, exe_name, config)
    staged_dll = None
    if sys.platform == "win32":
        dll_path = exe.parent / "dcc_mcp_ffi.dll"
        if not dll_path.is_file():
            raise NativeSdkError(
                f"{kind} consumer did not stage runtime DLL via TARGET_RUNTIME_DLLS: expected {dll_path}"
            )
        staged_dll = dll_path.name

    consumer_env = _stripped_consumer_env(sdk_root)
    t_run_start = time.monotonic()
    proc = _run_cmd([str(exe), str(registry_dir)], env=consumer_env, label=f"run {kind} consumer")
    t_run_end = time.monotonic()

    stdout = proc.stdout.strip()
    if expected_marker not in stdout:
        raise NativeSdkError(f"{kind} consumer output missing {expected_marker!r}: {stdout!r}")

    return {
        "kind": kind,
        "executable": exe.name,
        "staged_runtime_dll": staged_dll,
        "stdout": stdout,
        "configure_ms": round((t_cfg - t0) * 1000.0, 2),
        "build_ms": round((t_build - t_cfg) * 1000.0, 2),
        "run_ms": round((t_run_end - t_run_start) * 1000.0, 2),
    }


def run_relocated_smoke(
    *,
    archive_path: Path,
    expected_sha256: str | None = None,
    require_sha256: bool = True,
    config: str = "Release",
    cmake_generator: str | None = None,
    cmake_arch: str | None = None,
    consumer_root: Path | None = None,
) -> dict[str, object]:
    """Verify and smoke-test a packaged SDK archive from a clean prefix with spaces."""
    archive_ver = verify_sdk_archive(
        archive_path,
        expected_sha256=expected_sha256,
        require_sha256=require_sha256,
    )
    consumers_base = consumer_root or (REPO_ROOT / "examples" / "native-sdk-consumer")

    with tempfile.TemporaryDirectory(prefix="dcc mcp relocated sdk ") as tmp_raw:
        tmp_root = Path(tmp_raw)
        extract_base = tmp_root / "clean prefix with spaces"
        sdk_root = safe_extract_archive(archive_path, extract_base)
        dir_ver = verify_sdk_directory(sdk_root)
        reg_c = tmp_root / "registry c"
        reg_cpp = tmp_root / "registry cpp"
        reg_c.mkdir(parents=True, exist_ok=True)
        reg_cpp.mkdir(parents=True, exist_ok=True)

        c_res = _run_consumer(
            kind="c",
            source_dir=consumers_base / "c",
            build_dir=tmp_root / "build c consumer",
            sdk_root=sdk_root,
            registry_dir=reg_c,
            exe_name="dcc_mcp_ffi_c_consumer",
            expected_marker="C_CONSUMER_OK",
            config=config,
            cmake_generator=cmake_generator,
            cmake_arch=cmake_arch,
        )
        cpp_res = _run_consumer(
            kind="cpp",
            source_dir=consumers_base / "cpp",
            build_dir=tmp_root / "build cpp consumer",
            sdk_root=sdk_root,
            registry_dir=reg_cpp,
            exe_name="dcc_mcp_ffi_cpp_consumer",
            expected_marker="CPP_CONSUMER_OK",
            config=config,
            cmake_generator=cmake_generator,
            cmake_arch=cmake_arch,
        )

    return {
        "ok": True,
        "archive_name": archive_path.name,
        "archive_sha256": sha256_file(archive_path),
        "checksum_verified": archive_ver["checksum_verified"],
        "relocated_prefix_has_spaces": " " in str(sdk_root),
        "platform": dir_ver["platform"],
        "version": dir_ver["version"],
        "abi": dir_ver["abi"],
        "profile": dir_ver["profile"],
        "features": dir_ver["features"],
        "config": config,
        "consumers": [c_res, cpp_res],
    }


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--expected-sha256", default=None)
    parser.add_argument("--allow-missing-sha256", action="store_true")
    parser.add_argument("--config", default="Release")
    parser.add_argument("--generator", default=None)
    parser.add_argument("--arch", default=None)
    parser.add_argument("--report", type=Path, default=None)
    args = parser.parse_args(argv)

    try:
        report = run_relocated_smoke(
            archive_path=args.archive,
            expected_sha256=args.expected_sha256,
            require_sha256=not args.allow_missing_sha256,
            config=args.config,
            cmake_generator=args.generator,
            cmake_arch=args.arch,
        )
    except NativeSdkError as exc:
        print(f"native-sdk smoke failed: {exc}", file=sys.stderr)
        return 1

    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_bytes((json.dumps(report, indent=2, sort_keys=True) + "\n").encode("utf-8"))
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
