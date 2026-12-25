"""Tests for Windows Python 3.7 vx-org/python archive verification and installation."""

from __future__ import annotations

import contextlib
import copy
import hashlib
from http.server import BaseHTTPRequestHandler
from http.server import HTTPServer
import json
import os
from pathlib import Path
import shutil
from socketserver import ThreadingMixIn
import subprocess
import sys
import threading

import pytest
from scripts.ci.check_python_support import collect_backfill_tooling_errors
from scripts.ci.check_python_support import collect_wheel_action_errors
from scripts.ci.check_python_support import collect_windows_python37_archive_errors

_REPO_ROOT = Path(__file__).resolve().parents[1]
_ACTION_DIR = _REPO_ROOT / ".github" / "actions" / "setup-windows-python37"
_MANIFEST_PATH = _ACTION_DIR / "archives.json"
_INSTALL_PS1 = _ACTION_DIR / "install.ps1"


class _ThreadedHTTPServer(ThreadingMixIn, HTTPServer):
    daemon_threads = True


def _copy_windows_action_tree(tmp_path: Path) -> Path:
    dest = tmp_path / ".github" / "actions" / "setup-windows-python37"
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(str(_ACTION_DIR), str(dest))
    return dest


def test_committed_windows_python37_archive_contract_is_valid() -> None:
    assert collect_windows_python37_archive_errors(_REPO_ROOT) == []


def test_manifest_accepts_future_source_built_vx_org_python_revisions(tmp_path: Path) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    manifest = json.loads((dest / "archives.json").read_text(encoding="utf-8"))
    revision = copy.deepcopy(manifest["archives"]["3.7.9"])
    revision["python_version"] = "3.7.17"
    revision["release_tag"] = "python-3.7.17-r1"
    revision["asset"] = "python-3.7.17-x86_64-pc-windows-msvc.rez.tar.zst"
    revision["sha256"] = "a" * 64
    revision["strip_prefix"] = "python/3.7.17/platform-windows/arch-x86_64/payload/install"
    manifest["archives"]["3.7.17-r1"] = revision
    manifest["default_version"] = "3.7.17-r1"
    (dest / "archives.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    assert collect_windows_python37_archive_errors(tmp_path) == []


@pytest.mark.parametrize(
    "bad_sha256",
    [
        "",
        "079e98ea",
        "0" * 64,
        "079E98EA5A1BB5809924285D529D0F331097BF9062B063051D34CB1657F659FC",
        "g" * 64,
    ],
)
def test_manifest_rejects_malformed_or_zero_sha256(tmp_path: Path, bad_sha256: str) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    manifest = json.loads((dest / "archives.json").read_text(encoding="utf-8"))
    manifest["archives"]["3.7.9"]["sha256"] = bad_sha256
    (dest / "archives.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("sha256" in error for error in errors)


def test_manifest_rejects_non_vx_org_repository_and_missing_headers(tmp_path: Path) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    manifest = json.loads((dest / "archives.json").read_text(encoding="utf-8"))
    manifest["repository"] = "example/python"
    manifest["archives"]["3.7.9"]["required_paths"].remove("libs/python37.lib")
    (dest / "archives.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("vx-org/python" in error for error in errors)
    assert any("libs/python37.lib" in error for error in errors)


@pytest.mark.parametrize("payload", ["null", "[]", '"invalid"', "42"])
def test_manifest_rejects_non_object_root(tmp_path: Path, payload: str) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    (dest / "archives.json").write_text(payload, encoding="utf-8")

    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("root value must be an object" in error for error in errors)


def test_action_rejects_setup_python_or_python_org_ftp_regression(tmp_path: Path) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    action_yml = dest / "action.yml"
    original = action_yml.read_text(encoding="utf-8")
    action_yml.write_text(
        original + "\n    - uses: actions/setup-python@v6\n      # https://www.python.org/ftp/python/3.7.9/\n",
        encoding="utf-8",
    )
    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("actions/setup-python" in error for error in errors)

    script = dest / "install.ps1"
    script.write_text(
        script.read_text(encoding="utf-8") + '\n$legacy = "https://www.python.org/ftp/python/3.7.9"\n',
        encoding="utf-8",
    )
    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("python.org/ftp" in error for error in errors)


def test_wheel_action_enforces_pinned_rust_and_maturin_contract(tmp_path: Path) -> None:
    action = tmp_path / ".github" / "actions" / "build-wheel" / "action.yml"
    action.parent.mkdir(parents=True)
    current = (_REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8")
    action.write_text(current, encoding="utf-8")
    assert collect_wheel_action_errors(tmp_path) == []

    unpinned_maturin = current.replace("default: 'v1.15.0'", "default: 'latest'")
    action.write_text(unpinned_maturin, encoding="utf-8")
    assert any("maturin-version" in error for error in collect_wheel_action_errors(tmp_path))

    no_win_exe = current.replace("python3.7.exe", "python3.7")
    action.write_text(no_win_exe, encoding="utf-8")
    assert any("python3.7.exe" in error for error in collect_wheel_action_errors(tmp_path))

    drifted_rust = current.replace("default: '1.95.0'", "default: '1.98.0'")
    action.write_text(drifted_rust, encoding="utf-8")
    assert any("rust-version" in error for error in collect_wheel_action_errors(tmp_path))


@pytest.mark.skipif(shutil.which("bash") is None, reason="requires bash for action step shell check")
def test_wheel_action_normalizes_windows_py37_interpreter_for_maturin_1_15() -> None:
    action_text = (_REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8")
    snippet_lines = [
        line.strip()
        for line in action_text.splitlines()
        if line.strip().startswith(('padded="', 'maturin_args="${padded', 'maturin_args="${maturin_args%'))
    ]
    assert len(snippet_lines) == 6, f"expected pure-bash Windows python3.7.exe normalization, got {snippet_lines!r}"
    snippet = "; ".join(snippet_lines)
    bash_exe = shutil.which("bash")
    assert bash_exe is not None
    probe = subprocess.run(
        [
            bash_exe,
            "-c",
            (
                'for raw in "-i python3.7" "-i python3.7 --sdist" "--interpreter python3.7" '
                '"--interpreter=python3.7" "-i python3.7.exe"; do '
                'maturin_args="$raw"; '
                f"{snippet}; "
                'printf "%s\\n" "$maturin_args"; '
                "done"
            ),
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    assert probe.stdout.splitlines() == [
        "-i python3.7.exe",
        "-i python3.7.exe --sdist",
        "--interpreter python3.7.exe",
        "--interpreter=python3.7.exe",
        "-i python3.7.exe",
    ]


def test_wheel_action_pins_windows_py37_venv_to_exported_interpreter(tmp_path: Path) -> None:
    action = tmp_path / ".github" / "actions" / "build-wheel" / "action.yml"
    action.parent.mkdir(parents=True)
    current = (_REPO_ROOT / ".github" / "actions" / "build-wheel" / "action.yml").read_text(encoding="utf-8")
    action.write_text(current, encoding="utf-8")
    assert collect_wheel_action_errors(tmp_path) == []

    bare_python_venv = current.replace('"$PYTHON37_EXE" -m venv test-env', "python -m venv test-env")
    action.write_text(bare_python_venv, encoding="utf-8")
    assert any('$PYTHON37_EXE" -m venv test-env' in error for error in collect_wheel_action_errors(tmp_path))

    bare_python_pip = current.replace(
        '"$venv_python" -m pip install --force-reinstall dist/*.whl',
        "pip install --force-reinstall dist/*.whl",
    )
    action.write_text(bare_python_pip, encoding="utf-8")
    assert any('$venv_python" -m pip' in error for error in collect_wheel_action_errors(tmp_path))


def test_setup_windows_python37_contract_requires_exported_interpreter(tmp_path: Path) -> None:
    dest = _copy_windows_action_tree(tmp_path)
    assert collect_windows_python37_archive_errors(tmp_path) == []

    script = dest / "install.ps1"
    script.write_text(script.read_text(encoding="utf-8").replace("PYTHON37_EXE=$pythonExe", ""), encoding="utf-8")
    errors = collect_windows_python37_archive_errors(tmp_path)
    assert any("PYTHON37_EXE=" in error for error in errors)


def test_windows_py37_backfill_overlays_setup_windows_python37(tmp_path: Path) -> None:
    workflow = tmp_path / ".github" / "workflows" / "build-wheels.yml"
    workflow.parent.mkdir(parents=True)
    current = (_REPO_ROOT / ".github" / "workflows" / "build-wheels.yml").read_text(encoding="utf-8")
    workflow.write_text(current, encoding="utf-8")
    assert collect_backfill_tooling_errors(tmp_path) == []

    missing_overlay = current.replace(
        "          cp -R .workflow-tools/.github/actions/setup-windows-python37 .github/actions/setup-windows-python37\n",
        "",
    )
    workflow.write_text(missing_overlay, encoding="utf-8")
    errors = collect_backfill_tooling_errors(tmp_path)
    assert any("overlay .github/actions/setup-windows-python37" in error for error in errors)


def _build_stub_python_executable(target: Path, version_text: str = "Python 3.7.9") -> None:
    """Create a minimal executable named python.exe that prints ``version_text``."""
    target.parent.mkdir(parents=True, exist_ok=True)
    if sys.platform == "win32":
        cs_source = (
            "public static class StubPython {\n"
            "    public static int Main(string[] args) {\n"
            f'        System.Console.WriteLine("{version_text}");\n'
            "        return 0;\n"
            "    }\n"
            "}\n"
        )
        cs_file = target.parent / "StubPython.cs"
        cs_file.write_text(cs_source, encoding="utf-8")
        windir = Path(os.environ.get("SYSTEMROOT") or os.environ.get("WINDIR") or "")
        csc = windir / "Microsoft.NET" / "Framework64" / "v4.0.30319" / "csc.exe"
        subprocess.run(
            [str(csc), "/nologo", "/target:exe", f"/out:{target}", str(cs_file)],
            check=True,
            capture_output=True,
        )
        cs_file.unlink()
    else:
        target.write_bytes(f"#!/usr/bin/env sh\necho '{version_text}'\n".encode())
        target.chmod(0o755)


def _build_portable_archive_zip(root_dir: Path, strip_prefix: str, version_text: str = "Python 3.7.9") -> bytes:
    """Build a deterministic portable archive matching the vx-org/python layout."""
    import zipfile

    staging = root_dir / "archive-staging"
    install_root = staging / Path(strip_prefix)
    _build_stub_python_executable(install_root / "python.exe", version_text=version_text)
    for rel in (
        "python37.dll",
        "Lib/site.py",
        "Lib/venv/__init__.py",
        "include/Python.h",
        "libs/python37.lib",
        "Scripts/pip.exe",
    ):
        file_path = install_root / Path(rel)
        file_path.parent.mkdir(parents=True, exist_ok=True)
        file_path.write_bytes(b"stub\n")

    archive_path = root_dir / "python-3.7.9-x86_64-pc-windows-msvc.zip"
    with zipfile.ZipFile(str(archive_path), "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for item in sorted(staging.rglob("*")):
            if item.is_file():
                arcname = item.relative_to(staging).as_posix()
                info = zipfile.ZipInfo(arcname)
                info.external_attr = (0o755 if arcname.endswith(".exe") else 0o644) << 16
                zf.writestr(info, item.read_bytes())
    return archive_path.read_bytes()


@contextlib.contextmanager
def _serve_bytes(route: str, payload: bytes):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            if self.path == route:
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            else:
                self.send_response(404)
                self.end_headers()

        def log_message(self, format: str, *args: object) -> None:
            return

    server = _ThreadedHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        host, port = server.server_address
        yield f"http://{host}:{port}"
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def _write_test_manifest(path: Path, sha256: str, asset_name: str, strip_prefix: str) -> None:
    manifest = {
        "schema_version": 1,
        "default_version": "3.7.9",
        "repository": "vx-org/python",
        "runtime_name": "vx-org-python37-test",
        "archives": {
            "3.7.9": {
                "python_version": "3.7.9",
                "release_tag": "python-3.7.9",
                "triple": "x86_64-pc-windows-msvc",
                "asset": asset_name,
                "sha256": sha256,
                "strip_prefix": strip_prefix,
                "required_paths": [
                    "python.exe",
                    "python37.dll",
                    "Lib/site.py",
                    "Lib/venv/__init__.py",
                    "include/Python.h",
                    "libs/python37.lib",
                ],
            }
        },
    }
    path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")


@pytest.mark.skipif(
    shutil.which("pwsh") is None or shutil.which("vx") is None,
    reason="requires pwsh and vx for live installer verification",
)
def test_installer_verifies_sha256_and_fails_closed_on_checksum_mismatch(tmp_path: Path) -> None:
    strip_prefix = "python/3.7.9/platform-windows/arch-x86_64/payload/install"
    asset_name = "python-3.7.9-x86_64-pc-windows-msvc.zip"
    archive_bytes = _build_portable_archive_zip(tmp_path, strip_prefix)
    authentic_sha256 = hashlib.sha256(archive_bytes).hexdigest()
    route = f"/python-3.7.9/{asset_name}"

    # 1. Untrusted external origin without AllowTestOrigin must fail closed immediately.
    manifest_ok = tmp_path / "archives-ok.json"
    _write_test_manifest(manifest_ok, authentic_sha256, asset_name, strip_prefix)
    untrusted = subprocess.run(
        [
            "pwsh",
            "-NoLogo",
            "-NoProfile",
            "-File",
            str(_INSTALL_PS1),
            "-ManifestPath",
            str(manifest_ok),
            "-VxHome",
            str(tmp_path / "vx-untrusted"),
            "-BaseUrl",
            "https://example.invalid/releases/download",
            "-SkipPipUpgrade",
        ],
        capture_output=True,
        text=True,
    )
    assert untrusted.returncode != 0
    assert "untrusted" in (untrusted.stdout + untrusted.stderr).lower()

    # 2. Tampered archive bytes (SHA-256 mismatch) must fail closed via vx and leave no store executable.
    tampered_bytes = archive_bytes[:-1] + bytes([archive_bytes[-1] ^ 0xFF])
    bad_vx_home = tmp_path / "vx-mismatch"
    bad_github_path = tmp_path / "github-path-bad.txt"
    with _serve_bytes(route, tampered_bytes) as base_url:
        mismatch = subprocess.run(
            [
                "pwsh",
                "-NoLogo",
                "-NoProfile",
                "-File",
                str(_INSTALL_PS1),
                "-ManifestPath",
                str(manifest_ok),
                "-VxHome",
                str(bad_vx_home),
                "-BaseUrl",
                base_url,
                "-GithubPathFile",
                str(bad_github_path),
                "-CleanStore",
                "-SkipPipUpgrade",
                "-AllowTestOrigin",
            ],
            capture_output=True,
            text=True,
        )
    combined_bad = (mismatch.stdout + mismatch.stderr).lower()
    assert mismatch.returncode != 0
    assert "sha256" in combined_bad or "failed closed" in combined_bad
    assert not (bad_vx_home / "store" / "vx-org-python37-test" / "3.7.9" / "python.exe").exists()
    assert not bad_github_path.exists()

    # 3. Authentic SHA-256 archive installs cleanly, writes receipt, exposes python3.7.exe,
    # updates GITHUB_PATH, and never mutates a caller repository's tracked vx.lock.
    caller_repo = tmp_path / "caller-repo"
    caller_repo.mkdir(parents=True, exist_ok=True)
    (caller_repo / "vx.toml").write_text('[tools]\nuv = "0.12.19"\n', encoding="utf-8")
    sentinel_vx_lock = "# Auto-generated by vx — tracked repository lockfile\nversion = 2\n"
    (caller_repo / "vx.lock").write_text(sentinel_vx_lock, encoding="utf-8")

    ok_vx_home = caller_repo / "nested-vx-home"
    ok_github_path = tmp_path / "github-path-ok.txt"
    with _serve_bytes(route, archive_bytes) as base_url:
        installed = subprocess.run(
            [
                "pwsh",
                "-NoLogo",
                "-NoProfile",
                "-File",
                str(_INSTALL_PS1),
                "-ManifestPath",
                str(manifest_ok),
                "-VxHome",
                str(ok_vx_home),
                "-BaseUrl",
                base_url,
                "-GithubPathFile",
                str(ok_github_path),
                "-CleanStore",
                "-SkipPipUpgrade",
                "-AllowTestOrigin",
            ],
            cwd=str(caller_repo),
            capture_output=True,
            text=True,
        )
    assert installed.returncode == 0, installed.stdout + "\n" + installed.stderr
    assert "Python 3.7.9" in installed.stdout
    assert (caller_repo / "vx.lock").read_text(encoding="utf-8") == sentinel_vx_lock

    install_dir = ok_vx_home / "store" / "vx-org-python37-test" / "3.7.9"
    assert (install_dir / "python.exe").is_file()
    assert (install_dir / "python3.7.exe").is_file()
    receipt = json.loads((install_dir / ".vx-artifact.json").read_text(encoding="utf-8"))
    assert receipt["sha256"] == authentic_sha256
    assert receipt["source"].endswith(route)

    path_entries = [line.strip() for line in ok_github_path.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert path_entries == [str(install_dir), str(install_dir / "Scripts")]
    github_env = tmp_path / "github-env-ok.txt"
    with _serve_bytes(route, archive_bytes) as base_url:
        exported = subprocess.run(
            [
                "pwsh",
                "-NoLogo",
                "-NoProfile",
                "-File",
                str(_INSTALL_PS1),
                "-ManifestPath",
                str(manifest_ok),
                "-VxHome",
                str(ok_vx_home),
                "-BaseUrl",
                base_url,
                "-GithubPathFile",
                str(ok_github_path),
                "-CleanStore",
                "-SkipPipUpgrade",
                "-AllowTestOrigin",
            ],
            cwd=str(caller_repo),
            env={**os.environ, "GITHUB_ENV": str(github_env)},
            capture_output=True,
            text=True,
        )
    assert exported.returncode == 0, exported.stdout + "\n" + exported.stderr
    assert f"PYTHON37_EXE={install_dir / 'python.exe'}" in github_env.read_text(encoding="utf-8")

    # 4. Unverified or tampered warm store receipt is invalidated and fails closed when reacquisition mismatches.
    (install_dir / ".vx-artifact.json").write_text(
        json.dumps({"schema_version": 1, "sha256": "f" * 64, "source": "tampered"}),
        encoding="utf-8",
    )
    with _serve_bytes(route, tampered_bytes) as base_url:
        warm_tampered = subprocess.run(
            [
                "pwsh",
                "-NoLogo",
                "-NoProfile",
                "-File",
                str(_INSTALL_PS1),
                "-ManifestPath",
                str(manifest_ok),
                "-VxHome",
                str(ok_vx_home),
                "-BaseUrl",
                base_url,
                "-SkipPipUpgrade",
                "-AllowTestOrigin",
            ],
            capture_output=True,
            text=True,
        )
    assert warm_tampered.returncode != 0
    assert not (install_dir / "python.exe").exists()
