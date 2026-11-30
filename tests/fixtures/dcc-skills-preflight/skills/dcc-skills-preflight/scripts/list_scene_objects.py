"""Read a real Blender scene through the host's main-thread dispatcher."""

import threading

import bpy

from dcc_mcp_core.skills_helper import skill_success


def main():
    """Return the sorted names of objects in Blender's active scene."""
    if threading.current_thread() is not threading.main_thread():
        raise RuntimeError("Scene query must run on Blender's main thread")
    return skill_success("Read Blender scene", objects=sorted(obj.name for obj in bpy.context.scene.objects))
