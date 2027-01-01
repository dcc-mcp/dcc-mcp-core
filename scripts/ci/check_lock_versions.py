#!/usr/bin/env python3
"""Fail when committed lockfiles drift from the versions declared in the repo.

Two independent invariants are enforced, one per lockfile.

``Cargo.lock``
    Every workspace member crate must be pinned to the version its
    ``Cargo.toml`` resolves to. Crates inherit the workspace version through
    ``version.workspace = true``, so release-please bumps the declaration and
    the lock together; any difference means one of the two was regenerated or
    hand-edited alone.

``uv.lock``
    ``pkg/*/pyproject.toml`` builds PyPI distributions that the root project
    consumes as ordinary registry dependencies (``dcc-mcp-server`` and
    ``dcc-mcp-core-semantic``). Those wheels only exist once a release is
    published, so ``uv.lock`` can never pin the version an open release-please
    PR is declaring: resolution reads the index, not this checkout. The
    enforceable invariant is therefore that the lock must not fall behind the
    newest *already released* version.

    By default, that floor is read from ``CHANGELOG.md`` with the in-flight
    version excluded (allowing one release of distance for a release-please
    bump window). Without verified registry evidence the changelog alone cannot
    prove that a named release exists on PyPI, so a pin below the floor is
    reported as a diagnostic warning; no genuine stale-drift verdict is
    fabricated from changelog text alone.

    Trusted integration CI emits a provenance-checked PyPI snapshot with
    ``scripts/ci/emit_lock_registry_evidence.py`` and passes it via
    ``DCC_MCP_LOCK_REGISTRY_EVIDENCE`` or ``--registry-evidence``. In that
    mode every locked pin must exist in verified PyPI releases and each
    distribution is compared against the highest version actually available at
    or below the changelog floor. That separates an incomplete/partial GitHub
    release (where a tag exists before PyPI publication completes) from a
    genuine stale lock or a manufactured pin, without broadly relaxing the
    gate.

Both checks are read-only and never rewrite a lockfile, so they cannot narrow
``requires-python`` or drop Python 3.7 markers.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import sys
from typing import Callable
from urllib.error import URLError
from urllib.request import Request
from urllib.request import urlopen

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - exercised by the Python 3.7 CI lane
    import tomli as tomllib

_RELEASE_HEADING_RE = re.compile(r"^## \[([^\]]+)\]", re.MULTILINE)
REGISTRY_EVIDENCE_SCHEMA_VERSION = 1
REGISTRY_EVIDENCE_SOURCE = "pypi-json"
REGISTRY_EVIDENCE_ENV = "DCC_MCP_LOCK_REGISTRY_EVIDENCE"
PYPI_JSON_URL_PREFIX = "https://pypi.org/pypi/"
PYPI_JSON_URL_SUFFIX = "/json"


class RegistryEvidenceError(ValueError):
    """Raised when registry provenance evidence is missing or invalid."""


def _load_toml(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def _version_key(value: str) -> tuple:
    """Return a comparable numeric key for a PEP 440 / semver-ish version."""
    key = []
    for part in re.split(r"[.\-+]", value.strip()):
        match = re.match(r"^(\d+)", part)
        if match is None:
            break
        key.append(int(match.group(1)))
    return tuple(key) or (0,)


def _newest_released_except(released: list[str], excluded: str, *also_excluded: str) -> str | None:
    """Return the newest released version that is not one of the excluded ones."""
    skip = {excluded, *also_excluded}
    candidates = [version for version in released if version not in skip and _version_key(version)]
    if not candidates:
        return None
    return max(candidates, key=_version_key)


def _locked_versions(lock: dict) -> dict:
    """Map package name -> list of versions pinned in a Cargo/uv lockfile."""
    versions: dict = {}
    packages = lock.get("package")
    if not isinstance(packages, list):
        return versions
    for package in packages:
        if not isinstance(package, dict):
            continue
        name = package.get("name")
        version = package.get("version")
        if isinstance(name, str) and isinstance(version, str):
            versions.setdefault(name, []).append(version)
    return versions


def _iter_locked_uv_packages(root: Path, locked: dict) -> list[tuple[Path, str, str, list[str]]]:
    """Return ``(pyproject_path, name, declared, locked_versions)`` tuples."""
    pkg_dir = root / "pkg"
    if not pkg_dir.is_dir():
        return []
    items = []
    for pyproject_path in sorted(pkg_dir.glob("*/pyproject.toml")):
        project = _load_toml(pyproject_path).get("project")
        if not isinstance(project, dict):
            continue
        name = project.get("name")
        declared = project.get("version")
        if not isinstance(name, str) or not isinstance(declared, str):
            continue
        versions = locked.get(name)
        if not versions:
            continue
        items.append((pyproject_path, name, declared, versions))
    return items


def _expected_pypi_url(name: str) -> str:
    return f"{PYPI_JSON_URL_PREFIX}{name}{PYPI_JSON_URL_SUFFIX}"


def _non_yanked_versions(releases: object) -> list[str]:
    """Extract versions from PyPI JSON ``releases`` that have a non-yanked file."""
    if not isinstance(releases, dict):
        return []
    available = []
    for version, files in releases.items():
        if not isinstance(version, str) or not isinstance(files, list) or not files:
            continue
        if any(isinstance(entry, dict) and not entry.get("yanked", False) for entry in files):
            available.append(version)
    return sorted(available, key=_version_key)


def load_registry_evidence(path: Path) -> dict:
    """Load a pinned JSON registry evidence snapshot from disk."""
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise RegistryEvidenceError(f"cannot read registry evidence file {path}: {exc}") from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise RegistryEvidenceError(f"invalid JSON in registry evidence file {path}: {exc}") from exc
    if not isinstance(data, dict):
        raise RegistryEvidenceError(f"registry evidence file {path} must contain a JSON object")
    return data


def fetch_pypi_registry_evidence(
    root: Path,
    *,
    timeout: float = 10.0,
    opener: Callable | None = None,
) -> dict:
    """Fetch read-only official PyPI JSON evidence for locked ``pkg/`` packages."""
    lock_path = root / "uv.lock"
    if not lock_path.exists():
        return {
            "schema_version": REGISTRY_EVIDENCE_SCHEMA_VERSION,
            "source": REGISTRY_EVIDENCE_SOURCE,
            "packages": {},
        }
    locked = _locked_versions(_load_toml(lock_path))
    http_open = opener if opener is not None else urlopen

    packages: dict = {}
    for _, name, declared, _ in _iter_locked_uv_packages(root, locked):
        url = _expected_pypi_url(name)
        request = Request(url, headers={"Accept": "application/json", "User-Agent": "dcc-mcp-core-lock-check"})
        try:
            with http_open(request, timeout=timeout) as response:
                payload = json.loads(response.read().decode("utf-8"))
        except (OSError, URLError, ValueError, json.JSONDecodeError) as exc:
            raise RegistryEvidenceError(
                f"failed to fetch PyPI registry evidence for {name!r} from {url}: {exc}"
            ) from exc

        if not isinstance(payload, dict):
            raise RegistryEvidenceError(f"PyPI response for {name!r} at {url} must be a JSON object")
        info = payload.get("info")
        latest = info.get("version") if isinstance(info, dict) else None
        available = _non_yanked_versions(payload.get("releases"))
        if not isinstance(latest, str) or not latest:
            raise RegistryEvidenceError(f"PyPI response for {name!r} at {url} is missing info.version")
        if not available or latest not in available:
            raise RegistryEvidenceError(
                f"PyPI response for {name!r} at {url} has inconsistent available_versions (latest={latest!r})"
            )
        packages[name] = {
            "registry_url": url,
            "latest_version": latest,
            "available_versions": available,
            "declared_version": declared,
        }

    return {
        "schema_version": REGISTRY_EVIDENCE_SCHEMA_VERSION,
        "source": REGISTRY_EVIDENCE_SOURCE,
        "packages": packages,
    }


def _validate_package_evidence(
    registry_evidence: dict | None,
    name: str,
    declared: str,
) -> tuple[dict | None, str | None]:
    """Validate provenance and exact candidate match for one distribution."""
    if not isinstance(registry_evidence, dict):
        return None, f"registry evidence for {name!r} is unavailable or not an object"
    if registry_evidence.get("schema_version") != REGISTRY_EVIDENCE_SCHEMA_VERSION:
        return None, (
            f"registry evidence schema_version must be {REGISTRY_EVIDENCE_SCHEMA_VERSION}, "
            f"got {registry_evidence.get('schema_version')!r}"
        )
    if registry_evidence.get("source") != REGISTRY_EVIDENCE_SOURCE:
        return None, (
            f"registry evidence source must be {REGISTRY_EVIDENCE_SOURCE!r}, got {registry_evidence.get('source')!r}"
        )
    packages = registry_evidence.get("packages")
    if not isinstance(packages, dict) or not isinstance(packages.get(name), dict):
        return None, f"registry evidence is missing verified entry for {name!r}"

    entry = packages[name]
    registry_url = entry.get("registry_url")
    expected_url = _expected_pypi_url(name)
    if registry_url != expected_url:
        return None, (
            f"registry evidence for {name!r} has unexpected provenance URL {registry_url!r} (expected {expected_url!r})"
        )

    evidence_declared = entry.get("declared_version")
    if not isinstance(evidence_declared, str) or not evidence_declared:
        return None, (
            f"registry evidence for {name!r} must include a non-empty declared_version "
            f"matching candidate pyproject.toml version {declared!r}"
        )
    if evidence_declared != declared:
        return None, (
            f"registry evidence for {name!r} targets declared version {evidence_declared!r}, "
            f"which does not match candidate pyproject.toml version {declared!r}"
        )

    available = entry.get("available_versions")
    if not isinstance(available, list) or not available or not all(isinstance(v, str) and v for v in available):
        return None, f"registry evidence for {name!r} must include a non-empty available_versions list"

    latest = entry.get("latest_version")
    if not isinstance(latest, str) or not latest or latest not in available:
        return None, (
            f"registry evidence for {name!r} has invalid latest_version {latest!r} "
            f"(must be listed in available_versions)"
        )

    return entry, None


def check_cargo_lock_versions(root: Path) -> list[str]:
    """Return errors for workspace crates whose ``Cargo.lock`` pin drifted."""
    cargo_toml_path = root / "Cargo.toml"
    cargo_lock_path = root / "Cargo.lock"
    if not cargo_toml_path.exists() or not cargo_lock_path.exists():
        return []

    workspace = _load_toml(cargo_toml_path).get("workspace")
    if not isinstance(workspace, dict):
        return ["Cargo.toml must declare a [workspace] table"]
    workspace_version = workspace.get("package", {}).get("version")
    members = workspace.get("members")
    if not isinstance(workspace_version, str) or not isinstance(members, list):
        return ["Cargo.toml must declare workspace.package.version and workspace.members"]

    locked = _locked_versions(_load_toml(cargo_lock_path))

    errors = []
    for member in members:
        if not isinstance(member, str):
            continue
        member_toml_path = root / member / "Cargo.toml"
        if not member_toml_path.exists():
            errors.append(f"Cargo.toml member {member!r} has no Cargo.toml")
            continue
        package = _load_toml(member_toml_path).get("package")
        if not isinstance(package, dict):
            continue
        name = package.get("name")
        declared = package.get("version")
        if isinstance(declared, dict):
            # ``version.workspace = true`` inherits the workspace version; any
            # other table form is an inheritance we do not model, so skip it
            # rather than reporting a false drift.
            if declared.get("workspace") is True:
                declared = workspace_version
            else:
                continue
        if not isinstance(name, str) or not isinstance(declared, str):
            continue

        versions = locked.get(name)
        if not versions:
            errors.append(f"Cargo.lock is missing workspace member {name!r}")
        elif declared not in versions:
            errors.append(f"Cargo.lock {name} version {versions[0]!r} != declared {declared!r} ({member}/Cargo.toml)")
    return errors


def check_uv_lock_published_versions(
    root: Path,
    *,
    notices: list | None = None,
    registry_evidence: dict | None = None,
    require_registry_evidence: bool = False,
) -> list[str]:
    """Return errors for ``pkg/`` distributions pinned behind the last release.

    Without ``registry_evidence``, the floor is derived from ``CHANGELOG.md``
    (tolerating a single release of distance for the release-please bump
    window). When ``registry_evidence`` is provided or required, provenance,
    candidate version match, and pin existence are checked fail-closed per
    distribution against official PyPI availability.
    """
    lock_path = root / "uv.lock"
    if not lock_path.exists():
        return []

    locked = _locked_versions(_load_toml(lock_path))
    items = _iter_locked_uv_packages(root, locked)
    if not items:
        return []

    changelog_path = root / "CHANGELOG.md"
    released = (
        _RELEASE_HEADING_RE.findall(changelog_path.read_text(encoding="utf-8")) if changelog_path.exists() else []
    )
    use_registry = registry_evidence is not None or require_registry_evidence

    errors = []
    for pyproject_path, name, declared, versions in items:
        newest = max(versions, key=_version_key)
        floor = _newest_released_except(released, declared)

        if use_registry:
            entry, evidence_error = _validate_package_evidence(registry_evidence, name, declared)
            if evidence_error is not None:
                errors.append(evidence_error)
                continue
            assert entry is not None
            available = entry["available_versions"]
            latest = entry["latest_version"]
            registry_url = entry["registry_url"]

            unavailable = sorted((v for v in versions if v not in available), key=_version_key)
            if unavailable:
                for version in unavailable:
                    errors.append(
                        f"uv.lock {name} version {version!r} is not present in verified PyPI releases at "
                        f"{registry_url} (latest={latest!r}); refusing unverified or manufactured pin"
                    )
                continue

            if floor is None or _version_key(newest) >= _version_key(floor):
                continue

            available_up_to_floor = [
                version for version in available if version != declared and _version_key(version) <= _version_key(floor)
            ]
            if not available_up_to_floor:
                errors.append(
                    f"registry evidence for {name!r} at {registry_url} has no published version at or below "
                    f"changelog floor {floor!r} (latest={latest!r})"
                )
                continue

            verified_floor = max(available_up_to_floor, key=_version_key)
            if floor not in available:
                if notices is not None:
                    notices.append(
                        f"uv.lock {name} version {newest!r}: changelog floor {floor!r} is not published on "
                        f"PyPI ({registry_url}, latest={latest!r}); enforcing verified available floor "
                        f"{verified_floor!r}."
                    )
                if _version_key(newest) < _version_key(verified_floor):
                    errors.append(
                        f"uv.lock {name} version {newest!r} is behind the verified PyPI release "
                        f"{verified_floor!r} at {registry_url} (changelog floor {floor!r} unavailable; "
                        f"{pyproject_path} declares {declared!r}); refresh it with "
                        f"`uv lock --upgrade-package {name}`"
                    )
                continue

            if _version_key(newest) >= _version_key(verified_floor):
                continue

            previous_floor = _newest_released_except(released, declared, floor)
            if (
                previous_floor is not None
                and previous_floor in available
                and _version_key(newest) >= _version_key(previous_floor)
            ):
                if notices is not None:
                    notices.append(
                        f"uv.lock {name} version {newest!r} sits one release behind the last released "
                        f"version {floor!r}: {pyproject_path} declares {declared!r}, which release-please "
                        f"bumped ahead of the published wheels, so the pins cannot resolve it yet. "
                        f"Refresh it with `uv lock --upgrade-package {name}`; the scheduled refresh "
                        f"moves it on its own."
                    )
                continue

            errors.append(
                f"uv.lock {name} version {newest!r} is behind the verified PyPI release "
                f"{verified_floor!r} at {registry_url} ({pyproject_path} declares {declared!r}); "
                f"refresh it with `uv lock --upgrade-package {name}`"
            )
            continue

        if floor is None or _version_key(newest) >= _version_key(floor):
            continue

        previous_floor = _newest_released_except(released, declared, floor)
        if previous_floor is not None and _version_key(newest) >= _version_key(previous_floor):
            # Without registry evidence a changelog heading can name a release
            # whose PyPI wheels do not exist yet (a partial GitHub release).
            # A pin on the preceding published version is the expected bump
            # window; verified PyPI availability is checked in CI.
            if notices is not None:
                notices.append(
                    f"uv.lock {name} version {newest!r} sits one release behind the last released "
                    f"version {floor!r}: {pyproject_path} declares {declared!r}, which release-please "
                    f"bumped ahead of the published wheels, so the pins cannot resolve it yet. "
                    f"Refresh it with `uv lock --upgrade-package {name}`; the scheduled refresh "
                    f"moves it on its own."
                )
            continue

        # Without registry evidence a floor can name an unpublished release,
        # so report a warning with the actual observed floor and pin for the
        # integration CI to adjudicate with official PyPI evidence.
        if notices is not None:
            notices.append(
                f"uv.lock {name} version {newest!r} is behind changelog floor {floor!r} without verified "
                f"PyPI evidence ({pyproject_path} declares {declared!r}); compare against "
                f"registry evidence in the version-consistency gate."
            )
        continue
    return errors


def _parse_args(argv: list[str]) -> tuple[Path, Path | None, bool]:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=Path.cwd())
    parser.add_argument("--registry-evidence", type=Path, default=None)
    parser.add_argument("--query-pypi", action="store_true")
    args = parser.parse_args(argv)
    if args.registry_evidence is not None and args.query_pypi:
        raise RegistryEvidenceError("--registry-evidence and --query-pypi are mutually exclusive")
    env_evidence = os.environ.get(REGISTRY_EVIDENCE_ENV)
    if args.query_pypi and env_evidence:
        raise RegistryEvidenceError(f"{REGISTRY_EVIDENCE_ENV} and --query-pypi are mutually exclusive")
    if env_evidence and args.registry_evidence is not None:
        raise RegistryEvidenceError(f"{REGISTRY_EVIDENCE_ENV} and --registry-evidence are mutually exclusive")
    return args.root, args.registry_evidence, args.query_pypi


def main(argv: list[str] | None = None) -> int:
    """Run every lockfile version check against the repository root."""
    args = list(sys.argv[1:] if argv is None else argv)
    registry_evidence: dict | None = None
    require_registry_evidence = False
    try:
        root, evidence_path, query_pypi = _parse_args(args)
        if evidence_path is None and os.environ.get(REGISTRY_EVIDENCE_ENV):
            evidence_path = Path(os.environ[REGISTRY_EVIDENCE_ENV])
        if evidence_path is not None:
            require_registry_evidence = True
            registry_evidence = load_registry_evidence(evidence_path)
        elif query_pypi:
            require_registry_evidence = True
            registry_evidence = fetch_pypi_registry_evidence(root)
    except (RegistryEvidenceError, argparse.ArgumentError) as exc:
        print(f"::error::{exc}", file=sys.stderr)
        return 1

    notices: list = []
    errors = check_cargo_lock_versions(root) + check_uv_lock_published_versions(
        root,
        notices=notices,
        registry_evidence=registry_evidence,
        require_registry_evidence=require_registry_evidence,
    )
    for notice in notices:
        print(f"::warning::{notice}", file=sys.stderr)
    if errors:
        for error in errors:
            print(f"::error::{error}", file=sys.stderr)
        print(
            "::error::Lockfile versions drifted from the declared versions. "
            "See the diff lines above for each offending package.",
            file=sys.stderr,
        )
        return 1
    print("Lockfile versions match the declared versions.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
