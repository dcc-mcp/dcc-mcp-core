"""Show recent commit history for a Git repository."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys


def main() -> None:
    """Print recent commits in the requested format."""
    parser = argparse.ArgumentParser(description="Show recent Git commit history.")
    parser.add_argument("--repo", default=".")
    parser.add_argument("--limit", type=int, default=20)
    parser.add_argument("--format", default="oneline", choices=["oneline", "short", "full"])
    args = parser.parse_args()

    fmt = {"oneline": "%h %s", "short": "%h %ad %s", "full": "%H%n%an%n%ad%n%s"}[args.format]
    cmd = ["git", "log", f"--max-count={args.limit}", f"--pretty=format:{fmt}"]

    try:
        result = subprocess.run(cmd, capture_output=True, timeout=30, cwd=args.repo, encoding="utf-8")
        if result.returncode != 0:
            print(json.dumps({"success": False, "message": f"git log failed: {result.stderr.strip()}"}))
            sys.exit(1)

        commits = result.stdout.strip().splitlines() if result.stdout.strip() else []
        print(
            json.dumps(
                {
                    "success": True,
                    "message": f"Read {len(commits)} commits from {args.repo}",
                    "context": {"commits": commits, "count": len(commits), "format": args.format},
                }
            )
        )

    except FileNotFoundError:
        print(json.dumps({"success": False, "message": "git not found."}))
        sys.exit(1)


if __name__ == "__main__":
    main()
