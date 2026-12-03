"""Extract evenly spaced frames from a video file using ffmpeg."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys


def main() -> None:
    """Extract video frames into an output directory at a given rate."""
    parser = argparse.ArgumentParser(description="Extract video frames using ffmpeg.")
    parser.add_argument("--input", required=True, dest="input_file")
    parser.add_argument("--output-dir", required=True, dest="output_dir")
    parser.add_argument("--fps", type=float, default=1.0)
    args = parser.parse_args()

    pattern = f"{args.output_dir}/frame_%04d.png"

    cmd = [
        "ffmpeg",
        "-y",
        "-i",
        args.input_file,
        "-vf",
        f"fps={args.fps}",
        pattern,
    ]

    try:
        result = subprocess.run(cmd, capture_output=True, timeout=300, encoding="utf-8")
        if result.returncode != 0:
            print(
                json.dumps(
                    {
                        "success": False,
                        "message": f"Frame extraction failed: {result.stderr[-200:]}",
                    }
                )
            )
            sys.exit(1)

        print(
            json.dumps(
                {
                    "success": True,
                    "message": f"Extracted frames from {args.input_file} to {args.output_dir}",
                    "context": {
                        "input": args.input_file,
                        "output_dir": args.output_dir,
                        "fps": args.fps,
                    },
                }
            )
        )

    except FileNotFoundError:
        print(json.dumps({"success": False, "message": "ffmpeg not found."}))
        sys.exit(1)


if __name__ == "__main__":
    main()
