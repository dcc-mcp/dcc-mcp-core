#!/usr/bin/env python3
"""Compile an opt-in adapter release index into review-only candidate evidence.

Reuse the install-catalog publisher's bounded transport, archive verification,
runbook pinning and atomic output. Never install, import, sign or publish. The
automatic export path requires a stable GitHub release, exact PyPI bytes and a
verified PEP 740 publisher identity; its output remains review-only.
"""

from __future__ import annotations

import argparse
from concurrent.futures import FIRST_COMPLETED
from concurrent.futures import ThreadPoolExecutor
from concurrent.futures import wait
import configparser
import copy
from datetime import datetime
from email.parser import Parser
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from urllib.parse import quote
from urllib.parse import urlsplit

try:
    from . import prepare_install_catalog as publisher
except ImportError:  # pragma: no cover - direct script execution
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import prepare_install_catalog as publisher

Error = publisher.CatalogPreparationError
ROOT = Path(__file__).resolve().parents[2]
_VERSION = re.compile(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\Z")
# Match PyPA-normalized identity before checking syntax or duplicate claims.
# Adjacent direct-reference separators also belong to the Core dependency.
_CORE_NAME = re.compile(r"^dcc[-_.]+mcp[-_.]+core(?=[\s\[(@<>=!~;]|$)", re.IGNORECASE)
_MAX_SOURCES = 128
_SOURCE_FIELDS = frozenset(("name", "repository", "pypi_project", "compatibility_path", "automatic"))


def _core_bounds():
    # Load the existing pure-stdlib policy without importing the native package
    # facade or any adapter. The repository, not installed site-packages, owns it.
    spec = importlib.util.spec_from_file_location(
        "_release_candidate_core_bounds", ROOT / "python/dcc_mcp_core/deployment/core_bounds.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _digest(document):
    data = json.dumps(document, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def _version(value):
    if not isinstance(value, str) or not _VERSION.fullmatch(value):
        raise Error("pilot requires an exact stable major.minor.patch version")
    return value


def _json_with_digest(transport, url):
    """Decode one bounded JSON response and retain the exact response digest."""
    data = publisher._fetch(transport, url, publisher.MAX_JSON_BYTES)
    try:
        document = json.loads(data.decode("utf-8"))
    except (UnicodeError, ValueError) as error:
        raise Error("invalid remote JSON metadata") from error
    if not isinstance(document, dict):
        raise Error("remote metadata must be an object")
    return document, hashlib.sha256(data).hexdigest()


def _stable_release(transport, source, version=None):
    """Return a published GitHub release bound to an exact stable vX.Y.Z tag."""
    repository = source["repository"]
    if version is None:
        url = f"https://api.github.com/repos/{repository}/releases/latest"
        release = publisher._json(transport, url)
        tag = release.get("tag_name")
        if not isinstance(tag, str) or not tag.startswith("v"):
            raise Error("latest GitHub release requires a v-prefixed stable tag")
        version = _version(tag[1:])
    else:
        version = _version(version)
        url = "https://api.github.com/repos/{}/releases/tags/{}".format(repository, quote("v" + version, safe=""))
        release = publisher._json(transport, url)
    expected_tag = "v" + version
    published_at = release.get("published_at")
    try:
        parsed_publish_time = (
            datetime.strptime(published_at, "%Y-%m-%dT%H:%M:%SZ") if isinstance(published_at, str) else None
        )
    except ValueError:
        parsed_publish_time = None
    if (
        release.get("tag_name") != expected_tag
        or release.get("draft") is not False
        or release.get("prerelease") is not False
        or parsed_publish_time is None
    ):
        raise Error("GitHub release must be published, non-draft, non-prerelease, and match the exact version")
    evidence = {
        "id": release.get("id"),
        "tag": expected_tag,
        "url": release.get("html_url"),
        "published_at": published_at,
    }
    if isinstance(evidence["id"], bool) or not isinstance(evidence["id"], int) or evidence["id"] <= 0:
        raise Error("GitHub release id is invalid")
    parsed_url = urlsplit(evidence["url"]) if isinstance(evidence["url"], str) else None
    prefix = f"/{repository.casefold()}/releases/tag/"
    if (
        parsed_url is None
        or parsed_url.scheme != "https"
        or parsed_url.netloc.casefold() != "github.com"
        or parsed_url.query
        or parsed_url.fragment
        or parsed_url.path[: len(prefix)].casefold() != prefix
        or parsed_url.path[len(prefix) :] != expected_tag
    ):
        raise Error("GitHub release URL is invalid")
    return version, evidence


def _sources(index, catalog):
    if (
        not isinstance(index, dict)
        or set(index) != {"schema_version", "sources"}
        or type(index["schema_version"]) is not int
        or index["schema_version"] != 1
    ):
        raise Error("unsupported release index schema")
    sources = index["sources"]
    if not isinstance(sources, list) or not 1 <= len(sources) <= _MAX_SOURCES:
        raise Error("release index requires 1..128 sources")
    if (
        not isinstance(catalog, dict)
        or set(catalog) - {"version", "entries"}
        or catalog.get("version", "1") != "1"
        or not isinstance(catalog.get("entries"), list)
    ):
        raise Error("catalog entries are required")
    entries = {}
    for entry in catalog["entries"]:
        if not isinstance(entry, dict) or not isinstance(entry.get("name"), str) or entry["name"] in entries:
            raise Error("catalog entry identity is invalid or duplicated")
        entries[entry["name"]] = entry
    names = set()
    validated = []
    for source in sources:
        if not isinstance(source, dict) or set(source) - _SOURCE_FIELDS:
            raise Error("invalid release source fields")
        name = source.get("name")
        if not isinstance(name, str) or name in names or name not in entries:
            raise Error("release source must uniquely bind an existing catalog entry")
        names.add(name)
        pypi_project = source.get("pypi_project")
        if not isinstance(pypi_project, str) or not pypi_project:
            raise Error("release source PyPI project must be a nonempty string")
        entry = entries[name]
        if not isinstance(entry.get("url"), str):
            raise Error("approved repository URL must be a string")
        repo = publisher._official_repo(entry)
        install = entry.get("install", {})
        policy = entry.get("policy", {})
        if (
            not isinstance(install, dict)
            or not isinstance(install.get("pip_package"), str)
            or not isinstance(entry.get("description"), str)
            or not entry["description"]
            or not isinstance(policy, dict)
            or set(policy) - {"installation", "reason"}
            or (policy and policy.get("installation") not in ("available", "not_available"))
            or any(not isinstance(value, str) or not value for value in policy.values())
        ):
            raise Error("invalid approved installation metadata or policy")
        if (
            source.get("repository") != repo
            or publisher._project_name(pypi_project) != publisher._project_name(name)
            or not publisher._NAME.fullmatch(name)
            or install.get("type") != "pip"
            or publisher._project_name(install.get("pip_package", "")) != publisher._project_name(name)
        ):
            raise Error("release source repository/package differs from the approved catalog binding")
        path = source.get("compatibility_path")
        if path is not None and (
            not isinstance(path, str)
            or not re.fullmatch(r"[A-Za-z0-9_-]+(?:/[A-Za-z0-9_.-]+)*\.json", path)
            or any(part in (".", "..") for part in path.split("/"))
        ):
            raise Error("compatibility evidence must be a relative JSON member of the verified wheel")
        automatic = source.get("automatic", False)
        if not isinstance(automatic, bool):
            raise Error("release source automatic flag must be boolean")
        validated.append((source, entries[source["name"]], automatic))
    return validated


def _automation_exclusions(catalog, sources):
    """Explain every catalog entry which the PyPI wheel pipeline cannot manage."""
    records = {source["name"]: automatic for source, _, automatic in sources}
    exclusions = []
    for entry in catalog["entries"]:
        name = entry["name"]
        install = entry.get("install")
        if not isinstance(install, dict) or not install:
            reason = "no_installable_artifact"
        elif install.get("type") != "pip":
            reason = "non_pypi_install_type"
        elif name not in records:
            reason = "release_source_binding_missing"
        elif not records[name]:
            reason = "automatic_pin_disabled"
        else:
            continue
        exclusions.append({"name": name, "reason": reason})
    return exclusions


def _core_declaration_syntax(declaration):
    suffix = _CORE_NAME.sub("", declaration, count=1).strip()
    if suffix.startswith("(") and suffix.endswith(")"):
        suffix = suffix[1:-1].strip()
    clause = r"(?:~=|==|!=|<=|>=|<|>)\s*[0-9]+\.[0-9]+\.[0-9]+"
    return re.fullmatch(clause + r"(?:\s*,\s*" + clause + r")*", suffix) is not None


def _wheel_evidence(data, source):
    with publisher._open_archive(data) as archive:
        names = archive.namelist()
        metadata_name = next(name for name in names if name.endswith(".dist-info/METADATA"))
        metadata_bytes = archive.read(metadata_name)
        metadata = Parser().parsestr(metadata_bytes.decode("utf-8"))
        entrypoints = {}
        entrypoints_name = metadata_name.rsplit("/", 1)[0] + "/entry_points.txt"
        if entrypoints_name in names:
            parser = configparser.ConfigParser(interpolation=None)
            parser.optionxform = str
            try:
                parser.read_string(archive.read(entrypoints_name).decode("utf-8"))
                if parser.defaults():
                    raise Error("wheel entry point metadata must not contain DEFAULT options")
                entrypoints = {section: dict(parser.items(section)) for section in parser.sections()}
            except (configparser.Error, UnicodeError) as error:
                raise Error("invalid wheel entry point metadata") from error
        compatibility = None
        path = source.get("compatibility_path")
        if path:
            if path not in names:
                raise Error("indexed compatibility document is missing from the verified wheel")
            raw = archive.read(path)
            if len(raw) > publisher.MAX_JSON_BYTES:
                raise Error("compatibility document exceeds the size limit")
            try:
                document = json.loads(raw.decode("utf-8"))
                json.dumps(document, allow_nan=False)
            except (UnicodeError, ValueError) as error:
                raise Error("invalid packaged compatibility JSON") from error
            if not isinstance(document, dict):
                raise Error("packaged compatibility document must be an object")
            compatibility = {"path": path, "sha256": hashlib.sha256(raw).hexdigest(), "document": document}
        requirements = metadata.get_all("Requires-Dist", [])
        core = [item for item in requirements if _CORE_NAME.match(item)]
        blockers = []
        bounds = None
        if len(core) != 1 or ";" in core[0] or "[" in core[0]:
            blockers.append("core_requirement_missing_ambiguous_or_conditional")
        elif not _core_declaration_syntax(core[0]):
            blockers.append("core_requirement_invalid_syntax")
        else:
            bounds = _core_bounds().evaluate(core[0])
            if not bounds["ok"]:
                blockers.extend("core_" + code for code in bounds["codes"])
            else:
                parsed = _core_bounds().parse_requirement(core[0])
                if parsed.lower[0] == parsed.upper[0] and (parsed.lower[1] or parsed.upper[1]):
                    blockers.append("core_empty_range")
        return {
            "requires_python": metadata["Requires-Python"],
            "wheel_metadata_sha256": hashlib.sha256(metadata_bytes).hexdigest(),
            "requires_dist": requirements,
            "entry_points": entrypoints,
            "core_bounds": bounds,
            "packaged_compatibility": compatibility,
            "host_status": "not_checked",
            "native_extras_status": "not_checked",
        }, blockers


def verify_pypi_provenance(filename, repository, executable=None, timeout=120):
    """Verify one released wheel's PEP 740 publisher identity."""
    if not isinstance(filename, str) or not filename.endswith(".whl"):
        raise Error("provenance requires an exact wheel filename")
    if not isinstance(repository, str) or not re.fullmatch(r"dcc-mcp/[A-Za-z0-9_.-]+", repository):
        raise Error("provenance repository is invalid")
    command = [
        executable or os.environ.get("PYPI_ATTESTATIONS_COMMAND", "pypi-attestations"),
        "verify",
        "pypi",
        "pypi:" + filename,
        "--repository",
        "https://github.com/" + repository,
    ]
    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.SubprocessError) as error:
        raise Error("PyPI provenance verifier could not run") from error
    verifier_output = (completed.stdout + "\n" + completed.stderr).strip()
    if completed.returncode != 0 or not verifier_output.startswith("OK: "):
        raise Error("PyPI provenance verification failed")


def _candidate(source, base, selected, transport, provenance_verifier=None):
    name = source["name"]
    project = quote(source["pypi_project"], safe="")
    version, release = _stable_release(transport, source, selected)
    metadata_url = f"https://pypi.org/pypi/{project}/{version}/json"
    metadata, metadata_sha256 = _json_with_digest(transport, metadata_url)
    filename = publisher._project_name(source["pypi_project"]).replace("-", "_") + f"-{version}-py3-none-any.whl"
    artifacts = metadata.get("urls", [])
    if not isinstance(artifacts, list):
        raise Error("PyPI artifact list is invalid")
    matches = [item for item in artifacts if isinstance(item, dict) and item.get("filename") == filename]
    if len(matches) != 1:
        raise Error(
            "release requires exactly one py3-none-any universal wheel; "
            "source archives and platform- or CPython-ABI-specific artifacts are outside automatic catalog scope"
        )
    artifact = matches[0]
    entry = copy.deepcopy(base)
    entry["version"] = version
    entry["install"]["url"] = artifact.get("url")
    entry["install"]["sha256"] = publisher._checksum(artifact.get("digests", {}).get("sha256"))
    # Install SOP metadata describes the install contract, not one release: the
    # curated sop_version and sop_schema_digest stay stable across adapter
    # releases, and _pin_instructions() revalidates the curated version against
    # the runbook marker. Dropping it here made verified refreshes silently
    # advertise an earlier contract and produced catalog-only regressions.
    _, data = publisher._verify_pip(transport, entry, metadata)
    commit = publisher._release_commit(transport, source["repository"], version)
    publisher._pin_instructions(transport, entry, commit)
    evidence, blockers = _wheel_evidence(data, source)
    provenance = {
        "url": f"https://pypi.org/integrity/{project}/{version}/{filename}/provenance",
        "verification": "not_checked",
    }
    policy = base.get("policy", {})
    if policy.get("installation") == "not_available":
        blockers.append("installation_policy_not_available")
    if policy.get("reason"):
        blockers.append("curated_policy_requires_review")
    if tuple(map(int, version.split("."))) < tuple(map(int, _version(base.get("version")).split("."))):
        blockers.append("candidate_older_than_approved")
    if version == base.get("version"):
        if publisher._checksum(base["install"].get("sha256")) != entry["install"]["sha256"]:
            blockers.append("artifact_changed_for_approved_version")
        previous = base["install"].get("instructions_url", "").split("/")
        if len(previous) > 5 and publisher._SHA.fullmatch(previous[5]) and previous[5].lower() != commit:
            blockers.append("release_commit_changed_for_approved_version")
    if provenance_verifier is not None and not blockers:
        try:
            provenance_verifier(filename, source["repository"])
        except (Error, OSError, subprocess.SubprocessError):
            blockers.append("provenance_verification_failed")
        else:
            provenance = {
                "url": provenance["url"],
                "verification": "verified",
                "repository": source["repository"],
            }
    if evidence["core_bounds"] and evidence["core_bounds"]["ok"]:
        requirement = _core_bounds().parse_requirement(evidence["core_bounds"]["declaration"])
        entry["core_requirement"] = requirement.to_spec()
        entry["min_core_version"] = str(requirement.lower[0])
    changes = {
        key: {"before": before, "after": after}
        for key, before, after in (
            ("version", base.get("version"), version),
            ("artifact_url", base["install"].get("url"), entry["install"]["url"]),
            ("sha256", base["install"].get("sha256"), entry["install"]["sha256"]),
            ("instructions_url", base["install"].get("instructions_url"), entry["install"]["instructions_url"]),
            ("core_requirement", base.get("core_requirement"), entry.get("core_requirement")),
        )
        if before != after
    }
    return {
        "name": name,
        "version": version,
        "selection": "explicit_version" if selected is not None else "observed_stable_release",
        "status": "blocked" if blockers else "review_required",
        "blockers": blockers,
        "approved_entry_sha256": _digest(base),
        "repository": source["repository"],
        "source_commit": commit,
        "metadata_url": metadata_url,
        "metadata_sha256": metadata_sha256,
        "github_release": release,
        "artifact": {
            "url": entry["install"]["url"],
            "sha256": entry["install"]["sha256"],
            "size": len(data),
            "platform_tag": "py3-none-any",
        },
        "compatibility": evidence,
        "provenance": provenance,
        "changes": changes,
        "catalog_entry": None if blockers else entry,
    }


def prepare_candidates(
    index,
    catalog,
    selections,
    now,
    transport,
    automatic_only=False,
    provenance_verifier=None,
    allow_source_failures=False,
    max_workers=1,
    discovery_timeout_seconds=None,
):
    """Return review evidence; a newer version never grants installation authority."""
    if isinstance(now, bool) or not isinstance(now, int) or now < 0:
        raise Error("observation time must be a nonnegative Unix timestamp")
    if isinstance(max_workers, bool) or not isinstance(max_workers, int) or not 1 <= max_workers <= _MAX_SOURCES:
        raise Error("discovery worker count must be between 1 and 128")
    if discovery_timeout_seconds is not None and (
        isinstance(discovery_timeout_seconds, bool)
        or not isinstance(discovery_timeout_seconds, (int, float))
        or discovery_timeout_seconds <= 0
    ):
        raise Error("discovery timeout must be a positive number of seconds")
    validated_sources = _sources(index, catalog)
    names = {source["name"] for source, _, _ in validated_sources}
    if not isinstance(selections, dict) or set(selections) - names:
        raise Error("explicit selections must belong to the release index")
    sources = [item for item in validated_sources if not selections or item[0]["name"] in selections]
    if automatic_only:
        sources = [item for item in sources if item[2]]
    candidate_results = [None] * len(sources)
    blocked_sources = []

    def prepare_one(source, base):
        try:
            return (
                "candidate",
                _candidate(
                    source,
                    base,
                    selections.get(source["name"]),
                    transport,
                    provenance_verifier=provenance_verifier,
                ),
            )
        except (Error, KeyError, TypeError, AttributeError, UnicodeError) as error:
            return "error", error

    deadline = time.monotonic() + discovery_timeout_seconds if discovery_timeout_seconds is not None else None
    if sources and (max_workers > 1 or deadline is not None):
        executor = ThreadPoolExecutor(max_workers=min(max_workers, len(sources)))
        futures = {
            executor.submit(prepare_one, source, base): position for position, (source, base, _) in enumerate(sources)
        }
        pending = set(futures)
        try:
            while pending:
                remaining = None if deadline is None else max(0, deadline - time.monotonic())
                if remaining == 0:
                    break
                done, pending = wait(pending, timeout=remaining, return_when=FIRST_COMPLETED)
                for future in done:
                    candidate_results[futures[future]] = future.result()
        finally:
            timed_out = bool(pending)
            for future, position in futures.items():
                if future in pending:
                    future.cancel()
                    blocked_sources.append(
                        {
                            "name": sources[position][0]["name"],
                            "reason": "discovery deadline reached before source verification completed",
                        }
                    )
            executor.shutdown(wait=not timed_out)
    else:
        for position, (source, base, _) in enumerate(sources):
            candidate_results[position] = prepare_one(source, base)

    candidates = []
    for position, (source, _, _) in enumerate(sources):
        result = candidate_results[position]
        if result is None:
            continue
        result_type, value = result
        if result_type == "candidate":
            candidates.append(value)
        elif allow_source_failures:
            blocked_sources.append({"name": source["name"], "reason": str(value)})
        else:
            raise Error(f"{source['name']}: {value}") from value
    report = {
        "schema_version": 2,
        "authority": "candidate_only",
        "observed_at": now,
        "index_sha256": _digest(index),
        "approved_catalog_sha256": _digest(catalog),
        "automation_exclusions": _automation_exclusions(catalog, validated_sources),
        "candidates": candidates,
    }
    if allow_source_failures or blocked_sources:
        report["blocked_sources"] = blocked_sources
    return report


def export_catalog(report):
    """Export only explicitly selected, unblocked entries for operator review."""
    candidates = report["candidates"]
    if any(item["selection"] != "explicit_version" or item["blockers"] for item in candidates):
        raise Error("catalog export requires explicit versions and no promotion blockers")
    return {"version": "1", "entries": [copy.deepcopy(item["catalog_entry"]) for item in candidates]}


def automatic_export_candidates(report, require_eligible=True):
    """Validate automatic candidates, optionally requiring at least one eligible entry."""
    report_candidates = report.get("candidates") if isinstance(report, dict) else None
    if not isinstance(report_candidates, list):
        raise Error("automatic catalog export requires candidates")
    eligible = []
    for item in report_candidates:
        if item.get("status") == "blocked" or item.get("blockers"):
            if item.get("status") != "blocked" or not item.get("blockers") or item.get("catalog_entry") is not None:
                raise Error("blocked automatic candidate evidence is inconsistent")
            continue
        if (
            item.get("status") != "review_required"
            or item.get("selection") != "observed_stable_release"
            or not isinstance(item.get("catalog_entry"), dict)
            or item.get("provenance", {}).get("verification") != "verified"
        ):
            raise Error("automatic catalog export requires verified stable releases and no blockers")
        eligible.append(item)
    if require_eligible and not eligible:
        raise Error("automatic catalog export requires at least one fully verified candidate")
    return eligible


def export_automatic_catalog(report, approved_catalog):
    """Apply verified stable candidates to a copy of the reviewed full catalog."""
    eligible = automatic_export_candidates(report)
    updated = copy.deepcopy(approved_catalog)
    entries = updated.get("entries") if isinstance(updated, dict) else None
    if not isinstance(entries, list):
        raise Error("approved catalog entries are required")
    indexes = {}
    for index, entry in enumerate(entries):
        if isinstance(entry, dict) and isinstance(entry.get("name"), str):
            indexes[entry["name"]] = index
    for item in eligible:
        if item["name"] not in indexes:
            raise Error("automatic candidate no longer matches the approved catalog")
        entries[indexes[item["name"]]] = copy.deepcopy(item["catalog_entry"])
    return updated


def main(argv=None):
    """Write candidate evidence atomically without changing any published catalog."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--index", type=Path, default=ROOT / "compatibility/adapter-release-index.json")
    parser.add_argument("--catalog", type=Path, default=ROOT / "dcc-mcp-catalog.yml")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--select", action="append", default=[], metavar="NAME==VERSION")
    parser.add_argument("--automatic-only", action="store_true", help="Process only reviewed auto-pin sources")
    parser.add_argument(
        "--verify-provenance",
        action="store_true",
        help="Require PEP 740 verification against each adapter repository",
    )
    parser.add_argument(
        "--catalog-output", type=Path, help="Explicit opt-in unsigned catalog; all entries must be unblocked"
    )
    parser.add_argument("--now", type=int, default=None)
    parser.add_argument("--max-workers", type=int, default=1, help="Bounded concurrent release discovery workers")
    parser.add_argument(
        "--discovery-timeout-seconds",
        type=float,
        default=None,
        help="Elapsed-wall discovery deadline; unfinished sources remain blocked",
    )
    args = parser.parse_args(argv)
    try:
        if args.automatic_only and not args.verify_provenance:
            raise Error("--automatic-only requires --verify-provenance")
        selections = {}
        for value in args.select:
            parts = value.split("==")
            if len(parts) != 2 or parts[0] in selections:
                raise Error("each selection must uniquely specify NAME==VERSION")
            selections[parts[0]] = _version(parts[1])
        outputs = [args.output] + ([args.catalog_output] if args.catalog_output else [])
        protected = {args.index.resolve(), args.catalog.resolve()}
        if len({path.resolve() for path in outputs}) != len(outputs) or any(
            path.resolve() in protected for path in outputs
        ):
            raise Error("output paths must be distinct and must not overwrite input files")
        transport = publisher.HttpTransport(os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN"))
        index_document = publisher._load_document(args.index.read_bytes().decode("utf-8"))
        catalog_document = publisher._load_document(args.catalog.read_bytes().decode("utf-8"))
        report = prepare_candidates(
            index_document,
            catalog_document,
            selections,
            int(time.time()) if args.now is None else args.now,
            transport,
            automatic_only=args.automatic_only,
            provenance_verifier=verify_pypi_provenance if args.verify_provenance else None,
            allow_source_failures=args.automatic_only,
            max_workers=args.max_workers,
            discovery_timeout_seconds=args.discovery_timeout_seconds,
        )
        # Validate export eligibility before replacing either prior output.
        catalog = None
        if args.catalog_output:
            catalog = (
                export_automatic_catalog(report, catalog_document) if args.automatic_only else export_catalog(report)
            )
        publisher.write_payload(report, args.output)
        if catalog is not None:
            publisher.write_payload(catalog, args.catalog_output)
        automatic_candidates = (
            automatic_export_candidates(report, require_eligible=False) if args.automatic_only else None
        )
    except (Error, OSError, UnicodeError) as error:
        print(f"Release candidate preparation failed: {error}", file=sys.stderr)
        return 1
    if args.automatic_only and not automatic_candidates:
        print(
            "Release candidate preparation found no eligible automatic source; receipt written.",
            file=sys.stderr,
        )
        return 1
    blocked = len(report.get("blocked_sources", [])) + sum(bool(item["blockers"]) for item in report["candidates"])
    print(
        f"Prepared {len(report['candidates'])} review-only candidates; {blocked} blocked; "
        f"{len(report['automation_exclusions'])} outside PyPI-wheel automation. "
        "Nothing published or installed."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
