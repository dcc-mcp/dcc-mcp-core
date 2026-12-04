"""Build the py37-lite ``py3-none-any`` wheel without maturin or ``_core``."""

from __future__ import annotations

from email.message import EmailMessage
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PYTHON_ROOT = ROOT / "python"
PACKAGE_DIR = PYTHON_ROOT / "dcc_mcp_core"
DIST = ROOT / "dist"
_NATIVE_SUFFIXES = frozenset({".dll", ".dylib", ".pdb", ".pyd", ".so"})
_DIST_INFO_LICENSE_FILES = ("LICENSE", "NOTICE")


def _ensure_wheel() -> None:
    try:
        import wheel.wheelfile  # noqa: F401
    except ImportError:
        subprocess.check_call([sys.executable, "-m", "pip", "install", "wheel"])


def _read_version() -> str:
    text = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    match = re.search(r'^version = "([^"]+)"', text, re.MULTILINE)
    if not match:
        raise RuntimeError("could not read project version from pyproject.toml")
    return match.group(1)


def _read_minimum_python_spec() -> str:
    contract_path = ROOT / "compatibility" / "python.json"
    contract = json.loads(contract_path.read_text(encoding="utf-8"))
    return ">={}".format(contract["support"]["minimum_python"])


def _read_runtime_requirements() -> list[str]:
    """Project base dependencies must be identical in native and lite wheels."""
    text = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    match = re.search(r"(?ms)^dependencies\s*=\s*\[(.*?)\]\s*(?=^\[)", text)
    if not match:
        raise RuntimeError("could not read project dependencies from pyproject.toml")
    return re.findall(r'"([^"]+)"', match.group(1))


def _read_console_scripts() -> dict[str, str]:
    """Read ``project.scripts`` so lite and native wheels expose the same CLIs."""
    text = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    match = re.search(r"(?ms)^\[project\.scripts\]\s*(.*?)(?=^\[)", text)
    if not match:
        return {}
    return dict(re.findall(r'^([^\s=]+)\s*=\s*"([^"]+)"\s*$', match.group(1), re.MULTILINE))


def _is_lite_payload_file(path: Path) -> bool:
    """Exclude development/native build residue from the pure-Python wheel."""
    return path.is_file() and "__pycache__" not in path.parts and path.suffix.lower() not in _NATIVE_SUFFIXES


def _write_dist_info_licenses(wf, dist_info: str, root: Path = ROOT) -> None:
    """Bundle repository LICENSE and NOTICE into ``.dist-info/licenses/``."""
    for name in _DIST_INFO_LICENSE_FILES:
        source = root / name
        if not source.is_file():
            raise FileNotFoundError(f"required wheel license file not found: {source}")
        wf.write(str(source), f"{dist_info}/licenses/{name}")


def build_wheel(out_dir: Path | None = None, root: Path = ROOT) -> Path:
    """Assemble a pure-Python wheel from ``python/dcc_mcp_core`` and return its path."""
    _ensure_wheel()
    from wheel.wheelfile import WheelFile

    version = _read_version()
    dist_name = "dcc_mcp_core"
    dist_info = f"{dist_name}-{version}.dist-info"
    wheel_name = f"{dist_name}-{version}-py3-none-any.whl"
    target_dir = DIST if out_dir is None else out_dir
    target_dir.mkdir(parents=True, exist_ok=True)
    wheel_path = target_dir / wheel_name

    metadata = EmailMessage()
    metadata["Metadata-Version"] = "2.1"
    metadata["Name"] = "dcc-mcp-core"
    metadata["Version"] = version
    metadata["Requires-Python"] = _read_minimum_python_spec()
    metadata["License"] = "MIT"
    metadata["Summary"] = "Foundational library for the DCC Model Context Protocol (MCP) ecosystem"
    for requirement in _read_runtime_requirements():
        metadata["Requires-Dist"] = requirement

    wheel_meta = "Wheel-Version: 1.0\nGenerator: build_py37_pure_wheel\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
    console_scripts = _read_console_scripts()
    entry_points = "[console_scripts]\n{}".format(
        "".join(f"{name} = {target}\n" for name, target in sorted(console_scripts.items()))
    )

    python_root = root / "python"
    package_dir = python_root / "dcc_mcp_core"
    with WheelFile(str(wheel_path), "w") as wf:
        for file_path in sorted(package_dir.rglob("*")):
            if not _is_lite_payload_file(file_path):
                continue
            arcname = file_path.relative_to(python_root).as_posix()
            wf.write(str(file_path), arcname)

        wf.writestr(f"{dist_info}/METADATA", metadata.as_string())
        wf.writestr(f"{dist_info}/WHEEL", wheel_meta)
        if console_scripts:
            wf.writestr(f"{dist_info}/entry_points.txt", entry_points)
        _write_dist_info_licenses(wf, dist_info, root=root)

    return wheel_path


def main() -> int:
    """Assemble a pure-Python wheel from ``python/dcc_mcp_core``."""
    wheel_path = build_wheel()
    print(f"Built wheel: {wheel_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
