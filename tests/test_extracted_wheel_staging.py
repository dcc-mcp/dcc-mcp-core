"""Standalone release candidates must be complete and attributable before upload."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import zipfile

import pytest
from scripts.ci import stage_extracted_wheels as stage

VERSION = "0.36.0"
REVISION = "2" * 40
CORE = "3" * 40
RUN_ID = 1234


def _json(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value), encoding="utf-8")


def _wheel(directory: Path, project: str, target: str) -> Path:
    module = project.replace("-", "_")
    platform = {"windows": "win_amd64", "linux": "manylinux_2_28_x86_64", "macos": "macosx_11_0_arm64"}
    tag = "cp37-cp37m" if target.endswith("py37") else "cp38-abi3"
    if project == stage.SERVER:
        tag = "py3-none"
        platform.update(linux="manylinux_2_17_x86_64", macos="macosx_10_12_universal2")
    tag += "-" + platform[target.split("-")[0]]
    path = directory / f"{module}-{VERSION}-{tag}.whl"
    info = f"{module}-{VERSION}.dist-info"
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr(f"{info}/METADATA", f"Name: {project}\nVersion: {VERSION}\nRequires-Python: >=3.7\n")
        archive.writestr(f"{info}/WHEEL", f"Wheel-Version: 1.0\nTag: {tag}\nRoot-Is-Purelib: false\n")
        archive.writestr(f"{module}/__init__.py", "# package")
        for notice in ("THIRD_PARTY_NOTICES.txt", "THIRD_PARTY_LICENSES.txt"):
            archive.writestr(f"{module}/{notice}", "notice")
        if project == stage.SERVER:
            extension = ".exe" if target.startswith("windows") else ""
            archive.writestr(f"{module}-{VERSION}.data/scripts/dcc-mcp-server{extension}", b"server")
        else:
            suffix = ".pyd" if target.startswith("windows") else ".so"
            archive.writestr(f"{module}/_native{suffix}", b"semantic")
            if target.startswith("linux"):
                archive.writestr(f"{module}.libs/libonnxruntime-12345678.so.1", b"runtime")
                for notice in ("ONNXRUNTIME-LICENSE.txt", "ONNXRUNTIME-NOTICES.txt"):
                    archive.writestr(f"{module}/{notice}", "notice")
    return path


def _record(path: Path, key: str) -> dict:
    return {key: path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(), "size_bytes": path.stat().st_size}


def _server_assets(directory: Path, target: str, wheel: Path, identity: dict) -> None:
    name = stage.SERVER
    suffix = ".exe" if target.startswith("windows") else ""
    raw = directory / f"{name}-{target}{suffix}"
    raw.write_bytes(b"server")
    dist = directory / "dist"
    dist.mkdir()
    bundle = dist / f"{name}-{VERSION}-{target}.zip"
    with zipfile.ZipFile(bundle, "w") as archive:
        archive.writestr(name + suffix, raw.read_bytes())
    manifest = dist / f"dcc-mcp-update-manifest-{target}.json"
    _json(
        manifest,
        {
            name: {
                "version": VERSION,
                "sha256": _record(raw, "name")["sha256"],
                "url": f"https://github.com/dcc-mcp/{name}/releases/download/v{VERSION}/{raw.name}",
            }
        },
    )
    _json(
        dist / f"provenance-receipt-{target}.json",
        {
            **identity,
            "schema": "dcc-mcp-server.provenance.v1",
            "publish_mode": "non_publishing_preview",
            "core_dependency_revision": CORE,
            "source_revision": REVISION,
            "platform": target,
            "version": VERSION,
            "artifacts": [_record(path, "name") for path in (raw, wheel, bundle, manifest)],
        },
    )


def _preview(root: Path, project: str) -> dict:
    repo = f"dcc-mcp/{project}"
    _json(root / ".release-please-manifest.json", {".": VERSION})
    lock = root / "Cargo.lock"
    lock.write_text(
        f'[[package]]\nname="dcc-mcp-sidecar"\nsource="git+https://github.com/dcc-mcp/dcc-mcp-core?rev={CORE}#{CORE}"\n',
        encoding="utf-8",
    )
    identity = {
        "workflow_run_id": str(RUN_ID),
        "repository": repo,
        "cargo_lock_sha256": _record(lock, "name")["sha256"],
    }
    preview = root / "artifacts"
    rows = []
    for target in stage.SERVER_PLATFORMS if project == stage.SERVER else stage.SEMANTIC_TARGETS:
        directory = preview / f"preview-{target}"
        directory.mkdir(parents=True)
        wheel = _wheel(directory, project, target)
        if project == stage.SERVER:
            _server_assets(directory, target, wheel, identity)
        else:
            rows.append(_record(wheel, "filename"))
    if project == stage.SEMANTIC:
        _json(
            preview / "preview-receipt" / "preview-receipt.json",
            {
                **identity,
                "package": project,
                "schema_version": 1,
                "source_sha": REVISION,
                "publish_mode": "non_publishing_preview_only",
                "artifacts": rows,
            },
        )
    return {
        "repository": {"full_name": repo},
        "head_sha": REVISION,
        "id": RUN_ID,
        "head_branch": "main",
        "status": "completed",
        "conclusion": "success",
        "event": "workflow_dispatch",
        "path": f".github/workflows/{stage.WORKFLOWS[project]}",
    }


@pytest.mark.parametrize(("project", "count"), [(stage.SERVER, 3), (stage.SEMANTIC, 5)])
def test_complete_standalone_preview(tmp_path: Path, project: str, count: int) -> None:
    run = _preview(tmp_path, project)
    preview = tmp_path / "artifacts"
    wheels = stage.verify_preview(tmp_path, preview, project, VERSION, REVISION, run)
    assert len(wheels) == count
    assert set(wheels) == set(preview.rglob("*.whl"))
    wheels[0].unlink()
    with pytest.raises(ValueError, match="one wheel"):
        stage.verify_preview(tmp_path, preview, project, VERSION, REVISION, run)


@pytest.mark.parametrize("field", ["head_branch", "event", "path", "head_sha", "conclusion", "status", "id"])
def test_rejects_unrelated_workflow(tmp_path: Path, field: str) -> None:
    run = _preview(tmp_path, stage.SEMANTIC)
    run[field] = "unexpected"
    with pytest.raises(ValueError, match="unexpected"):
        stage.verify_preview(tmp_path, tmp_path / "artifacts", stage.SEMANTIC, VERSION, REVISION, run)


@pytest.mark.parametrize("field", ["sha256", "size_bytes", "cargo_lock_sha256", "repository", "source_sha"])
def test_rejects_mixed_receipts(tmp_path: Path, field: str) -> None:
    run = _preview(tmp_path, stage.SEMANTIC)
    receipt = tmp_path / "artifacts/preview-receipt/preview-receipt.json"
    data = json.loads(receipt.read_text(encoding="utf-8"))
    row = data if field in data else data["artifacts"][0]
    row[field] = "stale"
    _json(receipt, data)
    with pytest.raises(ValueError, match=field):
        stage.verify_preview(tmp_path, tmp_path / "artifacts", stage.SEMANTIC, VERSION, REVISION, run)


def test_rejects_different_portable_binary_even_when_receipted(tmp_path: Path) -> None:
    run = _preview(tmp_path, stage.SERVER)
    dist = tmp_path / "artifacts/preview-linux-x86_64/dist"
    bundle = next(dist.glob("*.zip"))
    with zipfile.ZipFile(bundle, "w") as archive:
        archive.writestr(stage.SERVER, b"another build")
    receipt = next(dist.glob("provenance-*.json"))
    data = json.loads(receipt.read_text(encoding="utf-8"))
    data["artifacts"][2] = _record(bundle, "name")
    _json(receipt, data)
    with pytest.raises(ValueError, match="matching executable"):
        stage.verify_preview(tmp_path, tmp_path / "artifacts", stage.SERVER, VERSION, REVISION, run)


def test_pypi_requires_a_fresh_version_and_space_for_every_wheel(tmp_path: Path) -> None:
    wheel = tmp_path / "server.whl"
    wheel.write_bytes(b"server")
    row = {"filename": "prior.whl", "size": 20}
    metadata = {"info": {"name": stage.SERVER}, "releases": {"0.35.0": [row]}}
    stage.check_pypi(stage.SERVER, VERSION, [wheel], metadata)
    for old in ("0.35.0", "0.34.9"):
        with pytest.raises(ValueError, match="new version"):
            stage.check_pypi(stage.SERVER, old, [wheel], metadata)
    row["size"] = stage.budget.DEFAULT_LIMIT_GB * stage.budget.GIB - 1
    with pytest.raises(ValueError, match="storage"):
        stage.check_pypi(stage.SERVER, VERSION, [wheel], metadata)


def test_rejects_mixed_core_sources(tmp_path: Path) -> None:
    run = _preview(tmp_path, stage.SERVER)
    with (tmp_path / "Cargo.lock").open("a", encoding="utf-8") as lock:
        lock.write('[[package]]\nname="dcc-mcp-http"\nsource="registry+different"\n')
    with pytest.raises(ValueError, match="one locked Core revision"):
        stage.verify_preview(tmp_path, tmp_path / "artifacts", stage.SERVER, VERSION, REVISION, run)


def test_missing_pypi_upload_does_not_free_a_legacy_version(tmp_path: Path) -> None:
    metadata = {"info": {"name": stage.SERVER}, "releases": {"0.22.6": [{"filename": "prior.whl", "size": 1}]}}
    with pytest.raises(ValueError, match="legacy"):
        stage.check_pypi(stage.SERVER, "0.22.8", [], metadata)
