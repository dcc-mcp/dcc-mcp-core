"""Bevel the edges of the current Maya selection.

This script belongs to the ``modeling`` tool group and is published as an
example entry point; a real deployment runs it inside a Maya process through
the DeferredExecutor bridge.
"""

from __future__ import annotations

import argparse
import json
import sys


def main() -> None:
    """Bevel selected polygon edges with the requested offset and segments."""
    parser = argparse.ArgumentParser(description="Bevel selected Maya polygon edges.")
    parser.add_argument("--offset", type=float, default=0.1)
    parser.add_argument("--segments", type=int, default=1)
    args = parser.parse_args()

    try:
        import maya.cmds as mc  # type: ignore[import-not-found]
    except ImportError:
        print(
            json.dumps(
                {
                    "success": False,
                    "message": "Maya is not available. Run from a mayapy / Maya session.",
                }
            )
        )
        sys.exit(1)

    try:
        result = mc.polyBevel3(
            offset=args.offset,
            segments=args.segments,
            constructionHistory=True,
        )
    except Exception as exc:
        print(json.dumps({"success": False, "message": f"polyBevel3 failed: {exc}"}))
        sys.exit(1)

    print(
        json.dumps(
            {
                "success": True,
                "message": f"Beveled {len(result or [])} edge(s)",
                "context": {"offset": args.offset, "segments": args.segments},
            }
        )
    )


if __name__ == "__main__":
    main()
