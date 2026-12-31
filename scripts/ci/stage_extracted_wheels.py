"""Validate one standalone preview and stage only its verified PyPI wheels.

Run from a clean checkout of the standalone repository. Only the caller's
reviewed source revision, the Actions run metadata, the checked-out lockfile
and the approved release version are trusted inputs. This module never
publishes or imports a candidate wheel.
"""

from __future__ import annotations

import argparse
from email.parser import Parser
import hashlib
import json
from pathlib import Path
import re
import shutil
import urllib.request
import zipfile

try:
    import tomllib
except ImportError:  # Python 3.7-3.10
    import tomli as tomllib

if __package__:
    from . import check_pypi_project_size as budget
    from .check_python_wheel import validate_wheel
    from .python_support_contract import load_contract
else:
    import check_pypi_project_size as budget
    from check_python_wheel import validate_wheel
    from python_support_contract import load_contract


SERVER = "dcc-mcp-server"
SEMANTIC = "dcc-mcp-core-semantic"
# Both packages already have Core release artifacts through v0.22.8, even
# where the corresponding PyPI upload did not finish. Never reuse those versions.
LEGACY_CEILING = (0, 22, 8)
WORKFLOWS = {SERVER: "preview-release.yml", SEMANTIC: "preview-wheels.yml"}
SERVER_PLATFORMS = {
    "windows-x86_64": {"allowed_platform_tags": ["win_amd64"]},
    "linux-x86_64": {"allowed_platform_tags": ["manylinux2014_x86_64", "manylinux_2_17_x86_64"]},
    "macos-universal2": {
        "allowed_platform_tag_patterns": ["macosx_*_universal2", "macosx_*_x86_64", "macosx_*_arm64"],
        "required_platform_tag_patterns": ["macosx_*_universal2"],
    },
}
SEMANTIC_TARGETS = {
    "linux-py37": ("semantic_native_py37", "linux-x86_64"),
    "windows-py37": ("semantic_native_py37", "windows-x86_64"),
    "linux-abi3": ("semantic_abi3", "linux-x86_64"),
    "windows-abi3": ("semantic_abi3", "windows-x86_64"),
    "macos-abi3": ("semantic_abi3", "macos-native"),
}


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _require(data: dict, **fields) -> None:
    for key, value in fields.items():
        if data.get(key) != value:
            raise ValueError(f"unexpected {key}, expected {value!r}")


def _read(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _verify_record(path: Path, receipt: dict, key: str) -> str:
    matches = [row for row in receipt["artifacts"] if row.get(key) == path.name]
    if len(matches) != 1:
        raise ValueError(f"expected one receipt entry for {path.name}")
    digest = _sha256(path)
    _require(matches[0], size_bytes=path.stat().st_size, sha256=digest)
    return digest


def _check_server(root: Path, platform: str, version: str, receipt: dict, wheel: Path) -> None:
    _require(
        receipt,
        schema="dcc-mcp-server.provenance.v1",
        version=version,
        publish_mode="non_publishing_preview",
        platform=platform,
    )
    binary = SERVER + (".exe" if platform == "windows-x86_64" else "")
    raw = root / binary.replace(SERVER, f"{SERVER}-{platform}")
    bundle = root / "dist" / f"{SERVER}-{version}-{platform}.zip"
    manifest = root / "dist" / f"dcc-mcp-update-manifest-{platform}.json"
    digest = _verify_record(raw, receipt, "name")
    _verify_record(bundle, receipt, "name")
    _verify_record(manifest, receipt, "name")
    _verify_record(wheel, receipt, "name")
    _require(
        _read(manifest)[SERVER],
        version=version,
        sha256=digest,
        url=f"https://github.com/dcc-mcp/{SERVER}/releases/download/v{version}/{raw.name}",
    )
    for path, member in ((bundle, binary), (wheel, f"dcc_mcp_server-{version}.data/scripts/{binary}")):
        with zipfile.ZipFile(path) as archive:
            if archive.namelist().count(member) != 1 or hashlib.sha256(archive.read(member)).hexdigest() != digest:
                raise ValueError(f"{path.name} does not contain exactly one matching executable")


def _check_wheel(wheel: Path, project: str, version: str, target: str, contract: dict) -> None:
    module = project.replace("-", "_")
    if not wheel.name.startswith(f"{module}-{version}-") or len(wheel.name.split("-")) != 5:
        raise ValueError(f"unexpected distribution or version in {wheel.name}")
    profile, platform = ("server", target) if project == SERVER else SEMANTIC_TARGETS[target]
    errors = validate_wheel(wheel, profile, platform, contract)
    if errors:
        raise ValueError(f"{wheel.name}: {', '.join(errors)}")
    with zipfile.ZipFile(wheel) as archive:
        metadata = Parser().parsestr(archive.read(f"{module}-{version}.dist-info/METADATA").decode("utf-8"))
        if metadata.get_all("Version") != [version]:
            raise ValueError("wheel metadata version mismatch")
        for notice in ("THIRD_PARTY_LICENSES.txt", "THIRD_PARTY_NOTICES.txt"):
            if not archive.read(f"{module}/{notice}").strip():
                raise ValueError(f"empty notice {notice}")
        if project == SERVER:
            if not archive.read("dcc_mcp_server/__init__.py").strip():
                raise ValueError("missing Server locator")
        elif target.startswith("linux-"):
            runtimes = [
                name
                for name in archive.namelist()
                if name.startswith(f"{module}.libs/libonnxruntime-") and name.endswith(".so.1")
            ]
            if len(runtimes) != 1 or not archive.getinfo(runtimes[0]).file_size:
                raise ValueError("missing bundled ONNX Runtime")
            for notice in ("ONNXRUNTIME-LICENSE.txt", "ONNXRUNTIME-NOTICES.txt"):
                if not archive.read(f"{module}/{notice}").strip():
                    raise ValueError(f"empty notice {notice}")


def verify_preview(root: Path, preview: Path, project: str, version: str, revision: str, run: dict) -> list[Path]:
    """Require an exact, successful, same-repository main preview and a complete platform set."""
    if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", version):
        raise ValueError("expected a stable three-part release version")
    if type(run["id"]) is not int or run["id"] <= 0:
        raise ValueError("unexpected Actions run id")
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("expected a full commit SHA")
    repository = f"dcc-mcp/{project}"
    _require(run["repository"], full_name=repository)
    _require(
        run,
        head_sha=revision,
        head_branch="main",
        event="workflow_dispatch",
        status="completed",
        conclusion="success",
        path=f".github/workflows/{WORKFLOWS[project]}",
    )
    if _read(root / ".release-please-manifest.json").get(".") != version:
        raise ValueError("unexpected release manifest version")
    identity = {
        "repository": repository,
        "workflow_run_id": str(run["id"]),
        "cargo_lock_sha256": _sha256(root / "Cargo.lock"),
    }
    contract = load_contract()
    contract["wheel_profiles"]["server"] = {
        "distribution": SERVER,
        "wheel_tag": "py3-none",
        "expects_extension": False,
        "root_is_purelib": False,
        "platforms": SERVER_PLATFORMS,
    }
    if project == SEMANTIC:
        receipt = _read(preview / "preview-receipt" / "preview-receipt.json")
        _require(
            receipt,
            **identity,
            source_sha=revision,
            schema_version=1,
            package=project,
            publish_mode="non_publishing_preview_only",
        )
        if len(receipt["artifacts"]) != len(SEMANTIC_TARGETS):
            raise ValueError("incomplete or unexpected Semantic receipt")
    else:
        lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
        sources = {
            pkg.get("source", "")
            for pkg in lock["package"]
            if pkg["name"].startswith("dcc-mcp-") and pkg["name"] != SERVER
        }
        pin = re.fullmatch(
            r"git\+https://github\.com/dcc-mcp/dcc-mcp-core\?rev=([a-f0-9]{40})#\1",
            sources.pop() if len(sources) == 1 else "",
        )
        if not pin:
            raise ValueError("expected one locked Core revision")
        identity.update(source_revision=revision, core_dependency_revision=pin.group(1))

    wheels = []
    for target in SERVER_PLATFORMS if project == SERVER else SEMANTIC_TARGETS:
        directory = preview / f"preview-{target}"
        candidates = list(directory.rglob("*.whl"))
        if len(candidates) != 1:
            raise ValueError(f"expected one wheel for {target}")
        wheel = candidates[0]
        _check_wheel(wheel, project, version, target, contract)
        if project == SERVER:
            receipt = _read(directory / "dist" / f"provenance-receipt-{target}.json")
            _require(receipt, **identity)
            _check_server(directory, target, version, receipt, wheel)
        else:
            _verify_record(wheel, receipt, "filename")
        wheels.append(wheel)
    if set(wheels) != set(preview.rglob("*.whl")):
        raise ValueError("unexpected wheel outside the release matrix")
    return wheels


def check_pypi(project: str, version: str, wheels: list[Path], metadata: dict) -> None:
    """Reject version collisions, downgrades, missing inventory and partial-upload risk."""
    _require(metadata["info"], name=project)
    releases = metadata["releases"]
    stable = [tuple(map(int, v.split("."))) for v in releases if re.fullmatch(r"\d+\.\d+\.\d+", v)]
    if not stable or version in releases or tuple(map(int, version.split("."))) <= max(LEGACY_CEILING, *stable):
        raise ValueError(f"{project} requires a new version above legacy and published releases")
    files = {row["filename"]: int(row["size"]) for release in releases.values() for row in release}
    if not files or any(size <= 0 for size in files.values()):
        raise ValueError("missing or invalid PyPI file inventory")
    report = budget.build_report(
        project,
        files,
        [budget.Artifact(w.name, w.stat().st_size) for w in wheels],
        budget.DEFAULT_LIMIT_GB * budget.GIB,
        int(budget.DEFAULT_WARN_HEADROOM_GB * budget.GIB),
    )
    print("\n".join(budget.render_summary(report)))
    if report.already_present or report.over_budget:
        raise ValueError("PyPI filename collision or storage limit exceeded")
    if report.near_budget:
        print("::warning::Less than 1 GiB of projected PyPI project headroom")


def main() -> None:
    """Stage a verified wheel set in a fresh directory without publishing it."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--project", choices=sorted(WORKFLOWS), required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--publishers", type=Path, required=True, help="Current approved Core publisher map")
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--preview", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if _read(args.publishers).get(args.project) != f"dcc-mcp/{args.project}":
        raise ValueError("standalone publishing has not been authorized for this project")
    wheels = verify_preview(Path.cwd(), args.preview, args.project, args.version, args.revision, _read(args.run))
    with urllib.request.urlopen(budget.DEFAULT_JSON_URL.format(package=args.project), timeout=30) as response:
        check_pypi(args.project, args.version, wheels, json.load(response))
    args.out.mkdir()
    for wheel in wheels:
        shutil.copyfile(wheel, args.out / wheel.name)
        print(f"{_sha256(wheel)}  {wheel.name}")


if __name__ == "__main__":
    main()
