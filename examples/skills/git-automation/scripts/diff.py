"""Show changes between two Git commits, branches, or the working tree."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys


def main() -> None:
    """Print a Git diff between the requested refs."""
    parser = argparse.ArgumentParser(description="Show a Git diff.")
    parser.add_argument("--repo", default=".")
    parser.add_argument("--from-ref", default="HEAD", dest="from_ref")
    parser.add_argument("--to-ref", default=None, dest="to_ref")
    args = parser.parse_args()

    cmd = ["git", "diff", args.from_ref]
    if args.to_ref:
        cmd.append(args.to_ref)

    try:
        result = subprocess.run(cmd, capture_output=True, timeout=30, cwd=args.repo, encoding="utf-8")
        if result.returncode != 0:
            print(json.dumps({"success": False, "message": f"git diff failed: {result.stderr.strip()}"}))
            sys.exit(1)

        diff = result.stdout
        changed_files = [
            line[3:]
            for line in diff.splitlines()
            if line.startswith("+++ b/")
        ]
        print(
            json.dumps(
                {
                    "success": True,
                    "message": f"Diff between {args.from_ref} and {args.to_ref or 'working tree'}",
                    "context": {
                        "from": args.from_ref,
                        "to": args.to_ref,
                        "changed_files": changed_files,
                        "diff": diff,
                    },
                }
            )
        )

    except FileNotFoundError:
        print(json.dumps({"success": False, "message": "git not found."}))
        sys.exit(1)


if __name__ == "__main__":
    main()
