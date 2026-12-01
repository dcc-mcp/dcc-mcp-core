#!/usr/bin/env python3
"""Build a reviewable adapter catalog update from verified stable releases.

The script compiles release evidence, verifies PEP 740 publisher identity, patches
only reviewed auto-pin entries, and runs the existing catalog publisher preflight.
It never commits, opens a pull request, signs an install catalog, or installs an
adapter.
"""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

try:
    from . import prepare_install_catalog as publisher
    from . import prepare_release_candidates as candidates
except ImportError:  # pragma: no cover - direct script execution
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import prepare_install_catalog as publisher
    import prepare_release_candidates as candidates


Error = publisher.CatalogPreparationError
ROOT = Path(__file__).resolve().parents[2]
_TOP_LEVEL = re.compile(r"^  - name:\s*(?:\"([^\"]+)\"|'([^']+)'|([^\s#]+))\s*(?:#.*)?$")
_INSTALL_FIELDS = frozenset(("url", "sha256", "entry_point", "instructions_url", "sop_version", "sop_schema_digest"))
_TOP_LEVEL_FIELDS = frozenset(("version", "min_core_version", "core_requirement"))


def _sha256(value):
    data = value.encode("utf-8") if isinstance(value, str) else value
    return hashlib.sha256(data).hexdigest()


def _entry_ranges(lines):
    starts = []
    for index, line in enumerate(lines):
        match = _TOP_LEVEL.match(line.rstrip("\r\n"))
        if match:
            starts.append((index, next(value for value in match.groups() if value is not None)))
    ranges = {}
    for position, (start, name) in enumerate(starts):
        end = starts[position + 1][0] if position + 1 < len(starts) else len(lines)
        ranges[name] = (start, end)
    return ranges


def _nested_end(lines, start, end, indent):
    for index in range(start + 1, end):
        body = lines[index].rstrip("\r\n")
        if body.strip() and not body.lstrip().startswith("#") and len(body) - len(body.lstrip(" ")) <= indent:
            return index
    return end


def _newline(line):
    return "\r\n" if line.endswith("\r\n") else "\n"


def _yaml_scalar(value):
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    raise Error("automatic catalog update contains an unsupported YAML scalar")


def _replace_field(lines, start, end, indent, key, desired, present):
    pattern = re.compile(r"^" + (" " * indent) + re.escape(key) + r":(?:\s|$)")
    found = next((index for index in range(start, end) if pattern.match(lines[index])), None)
    if not present:
        if found is not None:
            del lines[found]
        return
    rendered = (" " * indent) + key + ": " + _yaml_scalar(desired)
    if found is not None:
        lines[found] = rendered + _newline(lines[found])
        return
    insertion = start + 1
    for index in range(start + 1, end):
        body = lines[index].rstrip("\r\n")
        if body.strip() and not body.lstrip().startswith("#") and len(body) - len(body.lstrip(" ")) == indent:
            insertion = index
            break
    lines.insert(insertion, rendered + _newline(lines[start]))


def patch_catalog_text(text, before, after, names):
    """Patch only reviewed entry fields and prove the resulting YAML is exact."""
    lines = text.splitlines(keepends=True)
    before_entries = {entry["name"]: entry for entry in before.get("entries", [])}
    after_entries = {entry["name"]: entry for entry in after.get("entries", [])}
    for name in names:
        old = before_entries.get(name)
        new = after_entries.get(name)
        if not isinstance(old, dict) or not isinstance(new, dict):
            raise Error("catalog entry disappeared during automatic update")
        ranges = _entry_ranges(lines)
        if name not in ranges:
            raise Error("catalog YAML could not locate auto-pin entry")
        start, end = ranges[name]
        for key in _TOP_LEVEL_FIELDS:
            if old.get(key) != new.get(key):
                _replace_field(lines, start, end, 4, key, new.get(key), key in new)
                start, end = _entry_ranges(lines)[name]
        install_start = next(
            (index for index in range(start, end) if re.match(r"^    install:(?:\s|$)", lines[index].rstrip("\r\n"))),
            None,
        )
        if install_start is None:
            raise Error("auto-pin catalog entry has no install mapping")
        install_end = _nested_end(lines, install_start, end, 4)
        old_install = old.get("install", {})
        new_install = new.get("install", {})
        for key in _INSTALL_FIELDS:
            if old_install.get(key) != new_install.get(key):
                _replace_field(
                    lines,
                    install_start,
                    install_end,
                    6,
                    key,
                    new_install.get(key),
                    key in new_install,
                )
                install_end = _nested_end(lines, install_start, _entry_ranges(lines)[name][1], 4)
    patched = "".join(lines)
    if publisher._load_document(patched) != after:
        raise Error("catalog YAML patch did not reproduce the verified catalog document")
    return patched


def patch_compatibility_matrix(text, before, after, names, repositories):
    """Update version/Core cells and invalidate smoke date when a pin moves."""
    lines = text.splitlines(keepends=True)
    before_entries = {entry["name"]: entry for entry in before.get("entries", [])}
    after_entries = {entry["name"]: entry for entry in after.get("entries", [])}
    for name in names:
        old = before_entries[name]
        new = after_entries[name]
        if old.get("version") == new.get("version") and old.get("core_requirement") == new.get("core_requirement"):
            continue
        core_requirement = new.get("core_requirement")
        if not isinstance(core_requirement, str) or not core_requirement:
            raise Error("automatic pin requires an exact Core compatibility bound")
        marker = f"[{name}](https://github.com/{repositories[name]})"
        matches = [index for index, line in enumerate(lines) if marker in line]
        if len(matches) != 1:
            raise Error("compatibility matrix must contain exactly one row for each auto-pin entry")
        index = matches[0]
        columns = lines[index].rstrip("\r\n").split("|")
        if len(columns) != 9:
            raise Error("compatibility matrix row has an unexpected shape")
        columns[3] = " " + new["version"] + " "
        columns[4] = " " + core_requirement + " "
        columns[7] = " — "
        lines[index] = "|".join(columns) + _newline(lines[index])
    return "".join(lines)


def prepare_update(
    index,
    catalog_text,
    matrix_text,
    source_revision,
    now,
    transport,
    provenance_verifier,
    max_workers=6,
    discovery_timeout_seconds=1200,
):
    """Return a verified full catalog, matrix text and review receipt."""
    catalog = publisher._load_document(catalog_text)
    catalog_before_sha256 = _sha256(catalog_text)
    matrix_before_sha256 = _sha256(matrix_text)
    report = candidates.prepare_candidates(
        index,
        catalog,
        {},
        now,
        transport,
        automatic_only=True,
        provenance_verifier=provenance_verifier,
        allow_source_failures=True,
        max_workers=max_workers,
        discovery_timeout_seconds=discovery_timeout_seconds,
    )
    unchanged_receipt = {
        "catalog_before_sha256": catalog_before_sha256,
        "catalog_after_sha256": catalog_before_sha256,
        "compatibility_matrix_before_sha256": matrix_before_sha256,
        "compatibility_matrix_after_sha256": matrix_before_sha256,
        "catalog_changed": False,
    }
    try:
        eligible = candidates.automatic_export_candidates(report, require_eligible=False)
        if eligible:
            updated = candidates.export_automatic_catalog(report, catalog)
            names = [item["name"] for item in eligible]
            catalog_output = patch_catalog_text(catalog_text, catalog, updated, names)
            repositories = {item["name"]: item["repository"] for item in eligible}
            matrix_output = patch_compatibility_matrix(matrix_text, catalog, updated, names, repositories)
    except (Error, KeyError, TypeError, AttributeError) as error:
        report.update(
            {
                **unchanged_receipt,
                "publisher_preflight": "failed",
                "publisher_preflight_reason": str(error),
            }
        )
        return report, None, None
    if not eligible:
        report.update(
            {
                **unchanged_receipt,
                "publisher_preflight": "not_run",
                "publisher_preflight_reason": "no fully verified candidate was available",
            }
        )
        return report, None, None

    # The existing publisher remains the only preflight for artifact identity,
    # archive safety, pinned runbooks and exact bytes the signer will consume.
    receipt = {
        "catalog_before_sha256": catalog_before_sha256,
        "catalog_after_sha256": _sha256(catalog_output),
        "compatibility_matrix_before_sha256": matrix_before_sha256,
        "compatibility_matrix_after_sha256": _sha256(matrix_output),
        "catalog_changed": catalog_output != catalog_text,
    }
    try:
        prepared = publisher.prepare_catalog(
            copy.deepcopy(updated), source_revision, now, transport, quarantine_invalid=True
        )
        expected_entries = {entry["name"]: entry for entry in updated["entries"]}
        prepared_entries = {entry["name"]: entry for entry in prepared["entries"]}
        for name in names:
            prepared_entry = prepared_entries.get(name, {})
            if (
                "install" not in prepared_entry
                or prepared_entry.get("policy", {}).get("installation") == "not_available"
            ):
                raise Error(f"{name} failed the publisher's exact-release preflight")
            expected_instructions = expected_entries[name]["install"].get("instructions_url")
            if prepared_entry["install"].get("instructions_url") != expected_instructions:
                raise Error(f"{name} preflight changed the verified instructions pin")
    except (Error, KeyError, TypeError, AttributeError) as error:
        report.update(
            {
                **receipt,
                "publisher_preflight": "failed",
                "publisher_preflight_reason": str(error),
            }
        )
        return report, None, None
    report.update(
        {
            **receipt,
            "publisher_preflight": "passed",
        }
    )
    return report, catalog_output, matrix_output


def _write_text_atomic(path, text):
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            dir=str(path.parent), delete=False, mode="w", encoding="utf-8", newline=""
        ) as stream:
            temporary = Path(stream.name)
            stream.write(text)
            stream.flush()
            os.fsync(stream.fileno())
        temporary.replace(path)
    finally:
        if temporary is not None and temporary.exists():
            temporary.unlink()


def main(argv=None):
    """Run the review-only automatic catalog refresh CLI."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--index", type=Path, default=ROOT / "compatibility/adapter-release-index.json")
    parser.add_argument("--catalog", type=Path, default=ROOT / "dcc-mcp-catalog.yml")
    parser.add_argument("--matrix", type=Path, default=ROOT / "docs/guide/adapter-compatibility-matrix.md")
    parser.add_argument("--report-output", type=Path, required=True)
    parser.add_argument("--catalog-output", type=Path, required=True)
    parser.add_argument("--matrix-output", type=Path, required=True)
    parser.add_argument("--source-revision", required=True)
    parser.add_argument("--now", type=int)
    parser.add_argument("--max-workers", type=int, default=6, help="Bounded concurrent release discovery workers")
    parser.add_argument(
        "--discovery-timeout-seconds",
        type=float,
        default=1200,
        help="Elapsed-wall discovery deadline; unfinished sources remain blocked",
    )
    args = parser.parse_args(argv)
    try:
        outputs = [args.report_output, args.catalog_output, args.matrix_output]
        protected = {args.index.resolve(), args.catalog.resolve(), args.matrix.resolve()}
        if len({path.resolve() for path in outputs}) != len(outputs) or any(
            path.resolve() in protected for path in outputs
        ):
            raise Error("output paths must be distinct and must not overwrite input files")
        now = int(time.time()) if args.now is None else args.now
        transport = publisher.HttpTransport(os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN"))
        report, catalog_output, matrix_output = prepare_update(
            publisher._load_document(args.index.read_bytes().decode("utf-8")),
            args.catalog.read_bytes().decode("utf-8"),
            args.matrix.read_bytes().decode("utf-8"),
            args.source_revision,
            now,
            transport,
            candidates.verify_pypi_provenance,
            max_workers=args.max_workers,
            discovery_timeout_seconds=args.discovery_timeout_seconds,
        )
        publisher.write_payload(report, args.report_output)
        if catalog_output is None or matrix_output is None:
            reason = report.get("publisher_preflight_reason", "verification did not produce publishable outputs")
            print(
                f"Adapter catalog refresh blocked: {reason}; receipt written, catalog unchanged.",
                file=sys.stderr,
            )
            return 1
        _write_text_atomic(args.catalog_output, catalog_output)
        _write_text_atomic(args.matrix_output, matrix_output)
    except (Error, OSError, UnicodeError) as error:
        print(f"Adapter catalog refresh failed: {error}", file=sys.stderr)
        return 1
    changed = "updated" if report["catalog_changed"] else "unchanged"
    eligible = candidates.automatic_export_candidates(report)
    blocked = len(report.get("blocked_sources", [])) + sum(bool(item["blockers"]) for item in report["candidates"])
    print(
        f"Verified {len(eligible)} automatic adapter release pins; {blocked} sources blocked; "
        f"{len(report['automation_exclusions'])} outside PyPI-wheel automation; catalog {changed}."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
