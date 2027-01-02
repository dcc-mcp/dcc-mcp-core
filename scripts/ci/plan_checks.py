"""Plan CI from the checked-out merge result or the entire push, using only the standard library."""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
DCC = {"blender", "openscad", "godot", "cross"}
INTEGRATIONS = DCC | {"media", "cli", "interop"}
PYTHON = {"python", "wheel", "suite", "py37", "eval"}
# These leaf modules are covered by the Python suites without launching external hosts.
LOCAL_PYTHON = {
    "docs_resources.py",
    "usd_resources.py",
    "semantic_skill_index.py",
    "vector_embedder.py",
    "vector_skill_index.py",
}
# Root agent instruction entry points and obsolete Markdown copies checked by
# tests/test_agent_instruction_files.py. Non-Markdown dot-rules (.cursorrules,
# .clinerules, .windsurfrules) already fall back to FULL via plan().
AGENT_INSTRUCTION_FILES = {
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    "COPILOT.md",
    "CODEBUDDY.md",
    "CURSOR.md",
    "ANTHROPIC.md",
    "OPENAI.md",
    "AI_AGENT_GUIDE.md",
}
# Root catalog data bundled into `dcc-mcp-catalog` tests and `dcc-mcp-gateway`
# feedback routing via `include_str!`. Keep it in its own narrow Linux lane so
# catalog-only pin syncs do not fan out through `Cargo.lock` reverse edges into
# full cross-OS builds, wheels, and integration suites.
# Keep this list exact. The catalog lane runs the entire Rust catalog crate
# and test_public_adapter_catalog.py, which reads the game engine fixture.
CATALOG_INPUTS = {
    "dcc-mcp-catalog.yml",
    "crates/dcc-mcp-catalog/tests/catalog_core_requirement.rs",
    "tests/fixtures/discovery-decision/game-engines.json",
}
FULL = (
    PYTHON
    | INTEGRATIONS
    | {
        "full",
        "site",
        "rust",
        "bundle",
        "admin",
        "catalog",
        "docs",
        "agent_docs",
        "server",
        "node",
        "semantic",
        "http",
        "fixtures",
        "sidecar",
        "features",
        "stubs",
    }
)
# Unlike the package names, these are feature combinations that cannot be inferred from Cargo.lock.
FEATURES = (
    ("gateway", "admin-persist-sqlite"),
    ("gateway", "admin"),
    ("gateway-admin", "persist-sqlite"),
    ("db", "gateway-admin-sqlite"),
)


def git(*args):
    """Return raw Git output so paths with whitespace remain intact."""
    return subprocess.check_output(["git", *args], cwd=ROOT, timeout=60)


def changed_paths(event_name, event, sha):
    """Use the tested tree, including both sides of moves. Never trust a truncated file list."""
    if git("rev-parse", "HEAD").decode().strip() != sha:
        raise ValueError("checkout does not match event")
    if event_name == "pull_request":
        pr = event["pull_request"]
        if pr["head"]["ref"].startswith("release-please--"):
            return []
        base = pr["base"]["sha"]
        # A depth-two checkout has both parents of GitHub's synthetic merge commit.
        for parent, expected in (("^1", base), ("^2", pr["head"]["sha"])):
            if git("rev-parse", sha + parent).decode().strip() != expected:
                raise ValueError("unexpected merge parent")
    elif event_name == "push":
        base = event["before"]
        if not re.fullmatch("[0-9a-f]{40}", base) or base == "0" * 40 or event["after"] != sha:
            return []
        try:
            git("cat-file", "-e", base + "^{commit}")
        except subprocess.CalledProcessError:
            git("fetch", "--no-tags", "--depth=1", "origin", base)
    else:
        return []
    raw = git("diff", "--no-renames", "--name-only", "-z", base, sha, "--")
    return [p.decode() for p in raw.split(b"\0") if p]


def is_document(path):
    """Recognize prose and site assets without treating shipped skill definitions as prose."""
    # SKILL.md, embedded gateway resources and fixtures outside the site are executable inputs.
    return (
        path.startswith("docs/")
        or path in {"llms.txt", "llms-full.txt"}
        or (path.startswith("benchmarks/skills/") and path.endswith(".md"))
        or ("/" not in path and path.endswith(".md"))
        or (path.endswith("/README.md") and path.startswith(("crates/", "examples/", "compatibility/")))
    )


def affected_packages(changed):
    """Follow local reverse edges, including optional, dev and target-specific dependencies."""
    import tomllib

    with (ROOT / "Cargo.lock").open("rb") as stream:
        packages = tomllib.load(stream)["package"]
    graph = {p["name"]: {dep.split()[0] for dep in p.get("dependencies", [])} for p in packages if "source" not in p}
    if not all(re.fullmatch(r"[a-zA-Z0-9_-]+", name) for name in graph):
        raise ValueError("unexpected package name")
    if not changed <= graph.keys() or "dcc-mcp-core" not in graph:
        raise ValueError("unrecognized workspace package")
    result = set(changed)
    while True:
        consumers = {name for name, deps in graph.items() if deps & result}
        if consumers <= result:
            return result
        result.update(consumers)


def make_plan(lanes, packages=(), tests=()):
    """Add producer jobs and emit the inputs needed by downstream matrices."""
    full = "full" in lanes
    if full:
        lanes = FULL
    if lanes & INTEGRATIONS:
        lanes = lanes | {"wheel"}
    if lanes & {"wheel", "server"}:
        lanes = lanes | {"bundle"}
    features = [
        {"label": name + " " + feature, "package": "dcc-mcp-" + name, "features": feature}
        for name, feature in FEATURES
        if full or "dcc-mcp-" + name in packages
    ]
    if features:
        lanes = lanes | {"features", "bundle"}
    return {
        "checks": dict.fromkeys(sorted(lanes), True),
        "packages": sorted(packages),
        "features": features,
        "tests": sorted(tests) if "suite" not in lanes else [],
    }


def plan(paths):
    """Union checks for all inputs, falling back to a complete run for unknown inputs."""
    if not paths:
        return make_plan(FULL)
    lanes, crates, tests = set(), set(), set()
    for path in paths:
        if is_document(path):
            lanes.add("docs")
            if path.startswith(("docs/.vitepress/", "docs/package")):
                lanes.add("site")
            if path == "docs/guide/adapter-compatibility-matrix.md":
                lanes.add("catalog")
            if path == "AGENTS.md":
                crates.add("dcc-mcp-gateway")
            if path in AGENT_INSTRUCTION_FILES:
                lanes.add("agent_docs")
        elif path in CATALOG_INPUTS:
            lanes.add("catalog")
        elif path.startswith("admin-ui/"):
            lanes.add("admin")
            if not path.startswith("admin-ui/tests/"):
                crates.add("dcc-mcp-gateway-admin")
            if path == "admin-ui/src/styles/studio.css":
                lanes.add("docs")
        elif path.startswith("packages/dcc-mcp-node/"):
            crates.add("dcc-mcp-node")
        elif path.startswith("src/") and path.endswith(".rs"):
            crates.add("dcc-mcp-core")
        elif re.fullmatch(r"crates/(dcc-mcp-[a-z0-9-]+)/(?:src|tests|benches|examples)/.+\.rs", path):
            crates.add(path.split("/")[1])
        elif path.startswith("python/dcc_mcp_core/") and path.endswith((".py", ".pyi")):
            lanes.update(PYTHON)
            module = path[len("python/dcc_mcp_core/") :]
            if module == "_core.pyi":
                crates.add("dcc-mcp-core")
            elif module == "host/qt_dispatcher.py":
                crates.add("dcc-mcp-host-rpc")
            if module not in LOCAL_PYTHON and not module.startswith("skill_index/"):
                lanes.update(INTEGRATIONS)
        elif re.fullmatch(r"tests/test_[a-zA-Z0-9_]+\.py", path) and (ROOT / path).is_file():
            lanes.update({"python", "wheel"})
            tests.add(path)
            for host in DCC:
                if path == f"tests/test_integration_dcc_{host}.py":
                    lanes.add(host)
            if path.startswith("tests/test_media"):
                lanes.add("media")
            if path.startswith("tests/test_mcp"):
                lanes.add("interop")
            if path.startswith(("tests/test_standalone_cli", "tests/test_agent_plugin")):
                lanes.add("cli")
            if re.search("test_ci_|windows|macos|py37|python37|_lock_|workflow|release|schema|sentry", path):
                return make_plan(FULL)
        else:
            # Includes build/CI inputs, shared fixtures, locks and deleted test modules.
            return make_plan(FULL)

    packages = affected_packages(crates) if crates else set()
    if packages:
        lanes.add("rust")
        for name, lane in (
            ("http", "http"),
            ("server", "server"),
            ("sidecar", "sidecar"),
            ("node", "node"),
            ("semantic", "semantic"),
            ("test-utils", "fixtures"),
        ):
            if "dcc-mcp-" + name in packages:
                lanes.add(lane)
        if "dcc-mcp-client" in packages:
            lanes.add("cli")
        if "dcc-mcp-core" in packages:
            lanes.update(PYTHON | INTEGRATIONS | {"stubs"})
        if "dcc-mcp-gateway-admin" in packages:
            lanes.add("admin")
    return make_plan(lanes, packages, tests)


def main():
    """Write a compact plan to GitHub Actions and a readable copy to the job log."""
    try:
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        paths = changed_paths(os.environ["GITHUB_EVENT_NAME"], event, os.environ["GITHUB_SHA"])
        result = plan(paths)
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError) as exc:
        print(f"::warning::Cannot determine CI scope ({type(exc).__name__}). Running full checks.")
        result = make_plan(FULL)
    print(json.dumps(result, indent=2))
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        docs_only = result["checks"].keys() <= {"docs", "site"}
        print("docs-only=" + json.dumps(docs_only), file=output)
        for name, value in result.items():
            print(name + "=" + json.dumps(value, separators=(",", ":")), file=output)


if __name__ == "__main__":
    main()
