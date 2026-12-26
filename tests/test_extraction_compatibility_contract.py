"""Non-destructive compatibility contract tests for Server and Semantic extraction.

These tests lock down the repository invariants that allow ``dcc-mcp-server``
and ``dcc-mcp-core-semantic`` to be extracted into independent repositories
and SemVer release streams without breaking Core, Python 3.7 hosts, installer
URLs, or runtime fallback paths.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import types

import pytest

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python 3.7 compatibility
    import tomli as tomllib

ROOT = Path(__file__).resolve().parents[1]


def _load_toml(relative_path: str) -> dict:
    return tomllib.loads((ROOT / relative_path).read_text(encoding="utf-8"))


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_pyproject_pins_and_python37_floor() -> None:
    pyproject = _load_toml("pyproject.toml")
    project = pyproject["project"]
    assert project["requires-python"] == ">=3.7"
    assert "dcc-mcp-server>=0.18.17,<1.0.0" in project["dependencies"]

    semantic_extra = project["optional-dependencies"]["semantic"]
    assert "dcc-mcp-core-semantic>=0.17.37" in semantic_extra
    assert "fastembed>=0.3; python_version>='3.8'" in semantic_extra

    baseline = json.loads((ROOT / "config/vfx-platform-baseline.json").read_text(encoding="utf-8"))
    py37_floor = baseline["python37_floor"]
    assert py37_floor["floor"] == ">=3.7"
    assert py37_floor["expires"] >= "2028-12-31"


def test_semantic_crate_has_zero_core_dependencies() -> None:
    manifest = _load_toml("crates/dcc-mcp-semantic/Cargo.toml")
    deps = manifest.get("dependencies", {})
    core_deps = sorted(name for name in deps if name.startswith("dcc-mcp-"))
    assert core_deps == [], f"dcc-mcp-semantic must not depend on Core crates: {core_deps}"

    fastembed_dep = deps["fastembed"]
    assert fastembed_dep["default-features"] is False
    features = set(fastembed_dep["features"])
    assert "hf-hub-rustls-tls" in features
    assert "ort-download-binaries-rustls-tls" in features


def test_server_and_sdk_keep_http_and_gateway_decoupled() -> None:
    server_deps = _load_toml("crates/dcc-mcp-server/Cargo.toml")["dependencies"]
    assert server_deps["dcc-mcp-http"]["default-features"] is False
    assert server_deps["dcc-mcp-sidecar"]["default-features"] is False
    assert server_deps["dcc-mcp-sidecar"]["optional"] is True
    assert server_deps["dcc-mcp-gateway"]["optional"] is True
    assert server_deps["dcc-mcp-telemetry"]["optional"] is True

    sdk_deps = _load_toml("crates/dcc-mcp-sdk/Cargo.toml")["dependencies"]
    assert sdk_deps["dcc-mcp-http"]["default-features"] is False
    assert sdk_deps["dcc-mcp-http"]["optional"] is True
    assert sdk_deps["dcc-mcp-gateway"]["optional"] is True


def test_companion_python_packages_preserve_public_surface() -> None:
    server_pkg = _load_toml("pkg/dcc-mcp-server-bin/pyproject.toml")["project"]
    assert server_pkg["name"] == "dcc-mcp-server"
    assert server_pkg["requires-python"] == ">=3.7"
    assert server_pkg["dependencies"] == []

    server_init = (ROOT / "pkg/dcc-mcp-server-bin/python/dcc_mcp_server/__init__.py").read_text(encoding="utf-8")
    assert "def binary_path()" in server_init
    assert '__all__ = ["__version__", "binary_path"]' in server_init

    semantic_pkg = _load_toml("pkg/dcc-mcp-core-semantic/pyproject.toml")["project"]
    assert semantic_pkg["name"] == "dcc-mcp-core-semantic"
    assert semantic_pkg["requires-python"] == ">=3.7"
    assert semantic_pkg["dependencies"] == []

    semantic_init = (ROOT / "pkg/dcc-mcp-core-semantic/python/dcc_mcp_core_semantic/__init__.py").read_text(
        encoding="utf-8"
    )
    assert "OnnxEmbedder = NativeEmbedder" in semantic_init
    assert '__all__ = ["NativeEmbedder", "OnnxEmbedder", "native"]' in semantic_init


def test_onnx_embedder_accepts_independent_semantic_version_and_falls_back(monkeypatch: pytest.MonkeyPatch) -> None:
    from dcc_mcp_core.vector_embedder import EmbedderError
    from dcc_mcp_core.vector_embedder import OnnxEmbedder

    calls = []

    class _FakeNativeEmbedder:
        def __init__(self, model_name=None, cache_dir=None):
            calls.append(("native", model_name, cache_dir))
            if model_name == "unsupported-by-native":
                raise RuntimeError("unknown embedding model: unsupported-by-native")

        def embed_batch(self, texts):
            return [[0.25] * 4 for _ in texts]

    fake_native = types.ModuleType("dcc_mcp_core_semantic.native")
    fake_native.NativeEmbedder = _FakeNativeEmbedder
    fake_semantic = types.ModuleType("dcc_mcp_core_semantic")
    fake_semantic.__version__ = "1.4.2"  # intentionally distinct from Core's version
    fake_semantic.native = fake_native

    class _FakeTextEmbedding:
        def __init__(self, model_name=None, cache_dir=None):
            calls.append(("fastembed", model_name, cache_dir))

        def embed(self, texts):
            return [[0.5] * 4 for _ in texts]

    fake_fastembed = types.ModuleType("fastembed")
    fake_fastembed.TextEmbedding = _FakeTextEmbedding

    monkeypatch.setitem(sys.modules, "dcc_mcp_core_semantic", fake_semantic)
    monkeypatch.setitem(sys.modules, "dcc_mcp_core_semantic.native", fake_native)
    monkeypatch.setitem(sys.modules, "fastembed", fake_fastembed)

    native_embedder = OnnxEmbedder(model_name="BAAI/bge-small-en-v1.5", cache_dir=None)
    assert native_embedder.backend_name == "native"
    assert native_embedder.dim == 4
    assert len(native_embedder.embed("hello")) == 4

    fallback_embedder = OnnxEmbedder(model_name="unsupported-by-native", cache_dir=None)
    assert fallback_embedder.backend_name == "python-fastembed"
    assert fallback_embedder.dim == 4

    monkeypatch.setitem(sys.modules, "dcc_mcp_core_semantic", None)
    monkeypatch.setitem(sys.modules, "dcc_mcp_core_semantic.native", None)
    monkeypatch.setitem(sys.modules, "fastembed", None)
    with pytest.raises(EmbedderError, match=r"dcc-mcp-core\[semantic\]"):
        OnnxEmbedder(model_name="BAAI/bge-small-en-v1.5", cache_dir=None)


def test_resolve_server_bin_honors_env_path_and_independent_package(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    from dcc_mcp_core._server import _gateway_server_bin as server_bin

    monkeypatch.setattr(server_bin, "_SERVER_BIN_WARNED", set())
    monkeypatch.setattr(server_bin, "_SERVER_VERSION_DRIFT_WARNED", set())
    monkeypatch.setattr(server_bin, "_SERVER_BINARY_VERSION_CACHE", {})

    explicit = str(tmp_path / "custom-dcc-mcp-server")
    monkeypatch.setenv("DCC_MCP_SERVER_BIN", explicit)
    assert server_bin._resolve_server_bin() == explicit

    monkeypatch.delenv("DCC_MCP_SERVER_BIN", raising=False)

    package_binary = tmp_path / "dcc-mcp-server"
    package_binary.write_bytes(b"")
    fake_server_pkg = types.ModuleType("dcc_mcp_server")
    fake_server_pkg.__version__ = "0.18.17"
    fake_server_pkg.binary_path = lambda: package_binary
    monkeypatch.setitem(sys.modules, "dcc_mcp_server", fake_server_pkg)

    path_binary = str(tmp_path / "path-dcc-mcp-server")
    monkeypatch.setattr(server_bin.shutil, "which", lambda _name: path_binary)
    monkeypatch.setattr(server_bin, "_server_binary_version", lambda _cmd: "0.18.17")
    assert server_bin._resolve_server_bin() == path_binary

    monkeypatch.setattr(server_bin.shutil, "which", lambda _name: None)
    assert server_bin._resolve_server_bin() == str(package_binary)


def test_installer_urls_and_update_manifest_contract(tmp_path: Path) -> None:
    for rel_path in ("scripts/install-cli.sh", "scripts/install-cli.ps1"):
        text = (ROOT / rel_path).read_text(encoding="utf-8")
        assert "https://github.com/dcc-mcp/dcc-mcp-cli/releases" in text
        assert "dcc-mcp-update-manifest-" in text
        assert "dcc-mcp-cli" in text

    mod = _load_module("generate_update_manifest", ROOT / "scripts/release/generate_update_manifest.py")
    server_bin = tmp_path / "dcc-mcp-server-linux-x86_64"
    payload = b"server-preview-binary"
    server_bin.write_bytes(payload)
    expected_sha = hashlib.sha256(payload).hexdigest()

    manifest_path = mod.generate_manifest(
        version="0.99.0",
        platform="linux-x86_64",
        release_tag="v0.99.0",
        repo="dcc-mcp/dcc-mcp-server",
        assets={"dcc-mcp-server": server_bin},
        out_dir=tmp_path / "out",
    )
    assert manifest_path.name == "dcc-mcp-update-manifest-linux-x86_64.json"
    data = json.loads(manifest_path.read_text(encoding="utf-8"))
    entry = data["dcc-mcp-server"]
    assert entry["version"] == "0.99.0"
    assert (
        entry["url"]
        == "https://github.com/dcc-mcp/dcc-mcp-server/releases/download/v0.99.0/dcc-mcp-server-linux-x86_64"
    )
    assert entry["sha256"] == expected_sha
    assert b"\r\n" not in manifest_path.read_bytes()
