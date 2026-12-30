"""Unit and negative-gate tests for native SDK packaging and CMake templates."""

from __future__ import annotations

import json
from pathlib import Path
import shutil
import sys
import zipfile

import pytest

REPO_ROOT = Path(__file__).resolve().parents[1]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from scripts.ci.smoke_native_sdk import validate_macos_dependencies  # noqa: E402
from scripts.ci.smoke_native_sdk import validate_macos_dylib_install_name  # noqa: E402
from scripts.release.package_native_sdk import HEADER_SOURCE  # noqa: E402
from scripts.release.package_native_sdk import NativeSdkError  # noqa: E402
from scripts.release.package_native_sdk import normalize_features  # noqa: E402
from scripts.release.package_native_sdk import package_sdk  # noqa: E402
from scripts.release.package_native_sdk import parse_abi_version  # noqa: E402
from scripts.release.package_native_sdk import safe_extract_archive  # noqa: E402
from scripts.release.package_native_sdk import verify_sdk_archive  # noqa: E402
from scripts.release.package_native_sdk import verify_sdk_directory  # noqa: E402


def _make_fake_notices(root: Path) -> None:
    root.mkdir(parents=True, exist_ok=True)
    for name in ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.txt"):
        (root / name).write_bytes(f"fake {name}\n".encode())


def _build_fake_windows_package(tmp_path: Path, features: str = "") -> dict:
    runtime = tmp_path / "dcc_mcp_ffi.dll"
    implib = tmp_path / "dcc_mcp_ffi.dll.lib"
    runtime.write_bytes(b"MZ-fake-dll")
    implib.write_bytes(b"!<arch>-fake-implib")
    notices = tmp_path / "notices"
    _make_fake_notices(notices)
    out_dir = tmp_path / "dist"
    checksums = out_dir / "SHA256SUMS.txt"
    return package_sdk(
        platform="windows-x86_64",
        runtime_lib=runtime,
        implib=implib,
        out_dir=out_dir,
        version="0.22.8",
        features=features,
        notice_root=notices,
        provenance={"source_commit": "deadbeef"},
        checksums_path=checksums,
    )


def test_parse_abi_version_matches_header() -> None:
    abi = parse_abi_version(HEADER_SOURCE)
    assert abi == {"major": 1, "minor": 0, "patch": 0, "string": "1.0.0"}


@pytest.mark.parametrize(
    ("raw", "expected_features", "expected_profile"),
    [
        ("", ["control-plane", "runtime"], "default"),
        ("gateway-inproc", ["control-plane", "gateway-inproc", "runtime"], "gateway-inproc"),
        ("marketplace,gateway-inproc", ["control-plane", "gateway-inproc", "marketplace", "runtime"], "full"),
        ("runtime,marketplace", ["control-plane", "marketplace", "runtime"], "marketplace"),
    ],
)
def test_normalize_features_profiles(raw: str, expected_features: list, expected_profile: str) -> None:
    feats, profile = normalize_features(raw)
    assert feats == expected_features
    assert profile == expected_profile


def test_normalize_features_rejects_unknown() -> None:
    with pytest.raises(NativeSdkError, match="unsupported dcc-mcp-ffi feature"):
        normalize_features("unknown-feature")


def test_package_and_verify_windows_sdk_with_sidecar(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path, features="gateway-inproc")
    archive = Path(result["archive_path"])
    assert archive.is_file()
    sidecar = archive.with_name(archive.name + ".sha256")
    assert sidecar.is_file()
    assert sidecar.read_text(encoding="utf-8").startswith(result["archive_sha256"])

    manifest = result["manifest"]
    assert manifest["profile"] == "gateway-inproc"
    assert manifest["capabilities"]["gateway_inproc"] is True
    assert manifest["capabilities"]["marketplace"] is False
    assert manifest["layout"]["runtime_library"] == "bin/dcc_mcp_ffi.dll"
    assert manifest["layout"]["import_library"] == "lib/dcc_mcp_ffi.dll.lib"
    assert manifest["provenance"] == {"source_commit": "deadbeef"}

    extract_dir = tmp_path / "prefix with spaces"
    root = safe_extract_archive(archive, extract_dir)
    cmake_cfg = (root / "lib" / "cmake" / "dcc_mcp_ffi" / "dcc_mcp_ffiConfig.cmake").read_text(encoding="utf-8")
    assert "IMPORTED_IMPLIB" in cmake_cfg
    assert "IMPORTED_LOCATION" in cmake_cfg
    assert "bin/dcc_mcp_ffi.dll" in cmake_cfg
    assert "lib/dcc_mcp_ffi.dll.lib" in cmake_cfg
    assert "check_required_components" not in cmake_cfg
    assert "@PACKAGE_INIT@" not in cmake_cfg
    assert verify_sdk_directory(root)["ok"] is True


def test_windows_negative_missing_dll_with_import_lib_fails_gate(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path)
    archive = Path(result["archive_path"])
    root = safe_extract_archive(archive, tmp_path / "extracted")
    dll_path = root / "bin" / "dcc_mcp_ffi.dll"
    implib_path = root / "lib" / "dcc_mcp_ffi.dll.lib"
    assert implib_path.is_file()
    dll_path.unlink()

    with pytest.raises(NativeSdkError, match=r"runtime DLL.*missing"):
        verify_sdk_directory(root)

    # Also prove archive-level gate rejects a repackaged archive missing only the DLL.
    bad_archive = tmp_path / "bad-missing-dll.zip"
    with zipfile.ZipFile(bad_archive, "w", zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(p for p in root.rglob("*") if p.is_file()):
            rel = path.relative_to(root).as_posix()
            zf.write(path, arcname=f"{root.name}/{rel}")
    with pytest.raises(NativeSdkError, match=r"runtime DLL.*missing"):
        verify_sdk_archive(bad_archive, require_sha256=False)


def test_windows_package_rejects_missing_implib(tmp_path: Path) -> None:
    runtime = tmp_path / "dcc_mcp_ffi.dll"
    runtime.write_bytes(b"MZ-fake-dll")
    notices = tmp_path / "notices"
    _make_fake_notices(notices)

    with pytest.raises(NativeSdkError, match="import library"):
        package_sdk(
            platform="windows-x86_64",
            runtime_lib=runtime,
            implib=None,
            out_dir=tmp_path / "dist",
            version="0.22.8",
            notice_root=notices,
        )


@pytest.mark.parametrize(
    ("platform", "filename"),
    [
        ("linux-x86_64", "libdcc_mcp_ffi.so"),
        ("macos-universal2", "libdcc_mcp_ffi.dylib"),
    ],
)
def test_package_and_verify_posix_sdk_tarball(tmp_path: Path, platform: str, filename: str) -> None:
    lib = tmp_path / filename
    lib.write_bytes(b"fake-shared-lib")
    notices = tmp_path / "notices"
    _make_fake_notices(notices)
    res = package_sdk(
        platform=platform,
        runtime_lib=lib,
        out_dir=tmp_path / "dist",
        version="0.22.8",
        notice_root=notices,
    )
    archive = Path(res["archive_path"])
    assert archive.name.endswith(".tar.gz")
    verified = verify_sdk_archive(archive, require_sha256=True)
    assert verified["ok"] is True
    assert verified["checksum_verified"] is True
    assert verified["platform"] == platform
    assert verified["import_library"] is None


def test_verify_detects_tampered_file_and_bad_checksum(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path)
    archive = Path(result["archive_path"])
    root = safe_extract_archive(archive, tmp_path / "tamper")
    # Tampering a header fails closed with a clear diagnostic (missing define or hash mismatch).
    (root / "include" / "dcc_mcp_abi.h").write_bytes(b"/* tampered */\n")
    with pytest.raises(NativeSdkError, match=r"DCC_MCP_ABI_MAJOR|mismatch"):
        verify_sdk_directory(root)

    # Tampering a non-header file triggers the manifest file-size/SHA-256 check.
    root2 = safe_extract_archive(archive, tmp_path / "tamper_notice")
    (root2 / "NOTICE").write_bytes(b"tampered notice\n")
    with pytest.raises(NativeSdkError, match=r"mismatch"):
        verify_sdk_directory(root2)

    with pytest.raises(NativeSdkError, match="archive SHA-256 mismatch"):
        verify_sdk_archive(archive, expected_sha256="0" * 64, require_sha256=True)


def test_verify_detects_manifest_abi_mismatch(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path)
    archive = Path(result["archive_path"])
    root = safe_extract_archive(archive, tmp_path / "abi_mismatch")
    manifest_path = root / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    manifest["abi"]["major"] = 99
    manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
    with pytest.raises(NativeSdkError, match="does not match header ABI"):
        verify_sdk_directory(root)


def test_verify_rejects_missing_cmake_config_and_path_traversal(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path)
    archive = Path(result["archive_path"])
    root = safe_extract_archive(archive, tmp_path / "no_cmake")
    shutil.rmtree(root / "lib" / "cmake")
    with pytest.raises(NativeSdkError, match="CMake package config"):
        verify_sdk_directory(root)

    bad_zip = tmp_path / "traversal.zip"
    with zipfile.ZipFile(bad_zip, "w") as zf:
        zf.writestr("sdk/../evil.txt", "boom")
    with pytest.raises(NativeSdkError, match="path traversal"):
        safe_extract_archive(bad_zip, tmp_path / "extract_traversal")


def test_consumer_templates_stage_runtime_dlls() -> None:
    for lang in ("c", "cpp"):
        text = (REPO_ROOT / "examples" / "native-sdk-consumer" / lang / "CMakeLists.txt").read_text(encoding="utf-8")
        assert "find_package(dcc_mcp_ffi CONFIG REQUIRED)" in text
        assert "dcc_mcp_ffi::dcc_mcp_ffi" in text
        assert "TARGET_RUNTIME_DLLS" in text


def test_macos_build_rs_sets_rpath_install_name() -> None:
    build_rs = (REPO_ROOT / "crates" / "dcc-mcp-ffi" / "build.rs").read_text(encoding="utf-8")
    assert "CARGO_CFG_TARGET_OS" in build_rs
    assert '"macos"' in build_rs
    assert "cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libdcc_mcp_ffi.dylib" in build_rs


def test_cmake_version_template_has_no_undefined_major_branch() -> None:
    tmpl = (REPO_ROOT / "templates" / "native-sdk-cmake" / "dcc_mcp_ffiConfigVersion.cmake.in").read_text(
        encoding="utf-8"
    )
    assert "PACKAGE_VERSION_MAJOR" not in tmpl
    assert "PACKAGE_FIND_VERSION_MAJOR" not in tmpl


def test_validate_macos_dylib_install_name() -> None:
    good = "/tmp/clean prefix with spaces/lib/libdcc_mcp_ffi.dylib:\n@rpath/libdcc_mcp_ffi.dylib\n"
    assert validate_macos_dylib_install_name(good) == ["@rpath/libdcc_mcp_ffi.dylib"]

    universal_good = (
        "/tmp/libdcc_mcp_ffi.dylib (architecture x86_64):\n"
        "@rpath/libdcc_mcp_ffi.dylib\n"
        "/tmp/libdcc_mcp_ffi.dylib (architecture arm64):\n"
        "@rpath/libdcc_mcp_ffi.dylib\n"
    )
    assert validate_macos_dylib_install_name(universal_good) == [
        "@rpath/libdcc_mcp_ffi.dylib",
        "@rpath/libdcc_mcp_ffi.dylib",
    ]

    bad_build_tree = (
        "/Users/runner/work/dcc-mcp-core/target/x86_64-apple-darwin/release/deps/libdcc_mcp_ffi.dylib:\n"
        "/Users/runner/work/dcc-mcp-core/target/x86_64-apple-darwin/release/deps/libdcc_mcp_ffi.dylib\n"
    )
    with pytest.raises(NativeSdkError, match=r"@rpath/libdcc_mcp_ffi\.dylib"):
        validate_macos_dylib_install_name(bad_build_tree)


def test_validate_macos_dependencies() -> None:
    good_consumer = (
        "/tmp/build c consumer/dcc_mcp_ffi_c_consumer:\n"
        "\t@rpath/libdcc_mcp_ffi.dylib (compatibility version 0.0.0, current version 0.0.0)\n"
        "\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1336.0.0)\n"
    )
    deps = validate_macos_dependencies(good_consumer, label="c consumer", require_rpath_dep=True)
    assert "@rpath/libdcc_mcp_ffi.dylib" in deps

    bad_target_ref = (
        "/tmp/build c consumer/dcc_mcp_ffi_c_consumer:\n"
        "\t/Users/runner/work/dcc-mcp-core/target/x86_64-apple-darwin/release/deps/libdcc_mcp_ffi.dylib "
        "(compatibility version 0.0.0, current version 0.0.0)\n"
        "\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1336.0.0)\n"
    )
    with pytest.raises(NativeSdkError, match="target/"):
        validate_macos_dependencies(bad_target_ref, label="c consumer", require_rpath_dep=True)

    missing_rpath = (
        "/tmp/build c consumer/dcc_mcp_ffi_c_consumer:\n"
        "\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1336.0.0)\n"
    )
    with pytest.raises(NativeSdkError, match=r"@rpath/libdcc_mcp_ffi\.dylib"):
        validate_macos_dependencies(missing_rpath, label="c consumer", require_rpath_dep=True)


def test_verify_rejects_extra_unlisted_file(tmp_path: Path) -> None:
    result = _build_fake_windows_package(tmp_path)
    archive = Path(result["archive_path"])
    root = safe_extract_archive(archive, tmp_path / "extra_file")
    (root / "bin" / "unlisted.dll").write_bytes(b"extra")
    with pytest.raises(NativeSdkError, match=r"not listed in manifest\.json"):
        verify_sdk_directory(root)


def test_concurrent_checksums_manifest_preserves_both_entries(tmp_path: Path) -> None:
    from concurrent.futures import ThreadPoolExecutor

    notices = tmp_path / "notices"
    _make_fake_notices(notices)
    out_dir = tmp_path / "dist"
    checksums = out_dir / "SHA256SUMS.txt"

    lib_x64 = tmp_path / "x64" / "libdcc_mcp_ffi.so"
    lib_arm64 = tmp_path / "arm64" / "libdcc_mcp_ffi.so"
    lib_x64.parent.mkdir()
    lib_arm64.parent.mkdir()
    lib_x64.write_bytes(b"fake-linux-x64")
    lib_arm64.write_bytes(b"fake-linux-arm64")

    def _pkg(spec: tuple[str, Path]) -> dict:
        platform, lib = spec
        return package_sdk(
            platform=platform,
            runtime_lib=lib,
            out_dir=out_dir,
            version="0.22.8",
            notice_root=notices,
            checksums_path=checksums,
        )

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(
            pool.map(
                _pkg,
                [("linux-x86_64", lib_x64), ("linux-aarch64", lib_arm64)],
            )
        )

    manifest_lines = checksums.read_text(encoding="utf-8").splitlines()
    assert len(manifest_lines) == 2
    for res in results:
        name = Path(res["archive_path"]).name
        assert any(line.endswith(f"  {name}") for line in manifest_lines)


def test_stripped_consumer_env_clears_posix_loader_vars(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    from scripts.ci import smoke_native_sdk

    monkeypatch.setattr(smoke_native_sdk.sys, "platform", "linux")
    monkeypatch.setenv("LD_LIBRARY_PATH", "/some/other/old-sdk/lib")
    monkeypatch.setenv("DYLD_LIBRARY_PATH", "/some/other/old-sdk/lib")
    monkeypatch.setenv("DYLD_FALLBACK_LIBRARY_PATH", "/some/other/old-sdk/lib")
    env = smoke_native_sdk._stripped_consumer_env(tmp_path)
    assert "LD_LIBRARY_PATH" not in env
    assert "DYLD_LIBRARY_PATH" not in env
    assert "DYLD_FALLBACK_LIBRARY_PATH" not in env


def test_cmake_config_uses_not_found_message_and_target_arch_signals() -> None:
    tmpl = (REPO_ROOT / "templates" / "native-sdk-cmake" / "dcc_mcp_ffiConfig.cmake.in").read_text(encoding="utf-8")
    assert "FATAL_ERROR" not in tmpl
    assert "_NOT_FOUND_MESSAGE" in tmpl
    assert "CMAKE_C_COMPILER_ARCHITECTURE_ID" in tmpl
    assert "CMAKE_CXX_COMPILER_TARGET" in tmpl


def test_consumers_assert_actual_callback_count_and_affinity_error() -> None:
    c_src = (REPO_ROOT / "examples" / "native-sdk-consumer" / "c" / "main.c").read_text(encoding="utf-8")
    assert "int actual_calls = ctx->calls;" in c_src
    assert "calls=%d" in c_src

    cpp_src = (REPO_ROOT / "examples" / "native-sdk-consumer" / "cpp" / "main.cpp").read_text(encoding="utf-8")
    assert 'reject_err_text.find("THREAD_AFFINITY_VIOLATION")' in cpp_src
    assert "const int actual_calls = state->calls.load" in cpp_src
    assert '<< " calls=" << actual_calls' in cpp_src
