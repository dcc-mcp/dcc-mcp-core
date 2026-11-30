"""Serve a read-only Skill from inside the isolated Blender test process."""

import json
from pathlib import Path
import sys
import time

import bpy


def _main():
    workspace, core_path = map(Path, sys.argv[sys.argv.index("--") + 1 :])
    sys.path.insert(0, str(core_path))
    sys.dont_write_bytecode = True

    import dcc_mcp_core
    from dcc_mcp_core.host import BlockingDispatcher
    from dcc_mcp_core.server import DccServerOptions
    from dcc_mcp_core.server import HostExecutionBridge
    from dcc_mcp_core.server_base import DccServerBase

    package_root = Path(dcc_mcp_core.__file__).resolve().parents[1]
    if package_root != core_path.resolve():
        raise RuntimeError("Blender did not import Core from the requested build")
    native = dcc_mcp_core.verify_native_core()
    if not native["success"]:
        raise RuntimeError(native)
    dispatcher = BlockingDispatcher()
    skills_dir = workspace / "skills"
    options = DccServerOptions.from_env(
        "blender",
        skills_dir,
        gateway_port=0,
        registry_dir=str(workspace / "registry"),
        execution_bridge=HostExecutionBridge(host_dispatcher=dispatcher),
        bare_tool_names=False,
        enable_file_logging=False,
        enable_telemetry=False,
        enable_job_persistence=False,
        enable_checkpoint_persistence=False,
        enable_checkpoint_tools=False,
    )
    server = DccServerBase(options)
    with server:
        server.register_builtin_actions(include_bundled=False, extra_skill_paths=[str(skills_dir)])
        ready = workspace / "ready.tmp"
        ready.write_text(
            json.dumps(
                {
                    "endpoint": server.mcp_url,
                    "blender": bpy.app.version_string,
                    "core": native["native_version"],
                }
            ),
            encoding="utf-8",
        )
        ready.replace(workspace / "ready.json")
        while not (workspace / "stop").exists():
            dispatcher.tick(64)
            time.sleep(0.01)


_main()
