#!/usr/bin/env python3
"""Capture trusted official PyPI evidence for the lockfile version gate.

Runs in the version-consistency CI job (never inside the Python test matrix),
queries official PyPI JSON for the ``pkg/`` distributions pinned in
``uv.lock``, and writes the provenance-checked evidence artifact consumed by
``scripts/ci/check_lock_versions.py --registry-evidence``.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

# Import local modules
sys.path.insert(0, str(Path(__file__).resolve().parent))
from check_lock_versions import RegistryEvidenceError
from check_lock_versions import fetch_pypi_registry_evidence


def main(argv: list[str] | None = None) -> int:
    """Write a provenance-checked PyPI evidence snapshot for the lock gate."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path.cwd())
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    try:
        evidence = fetch_pypi_registry_evidence(args.root)
    except RegistryEvidenceError as exc:
        print(f"::error::{exc}", file=sys.stderr)
        return 1

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"Wrote verified PyPI registry evidence to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
