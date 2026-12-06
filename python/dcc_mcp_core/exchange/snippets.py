"""Reusable host-side Python snippet builders for 3D-to-screen projection & UE realtime."""

from __future__ import annotations

from typing import Iterable
from typing import Optional
from typing import Sequence

__all__ = [
    "blender_project_bbox_code",
    "houdini_project_bbox_code",
    "maya_project_bbox_code",
    "ue_ensure_realtime_code",
    "ue_project_bbox_code",
]


def blender_project_bbox_code(
    object_names: Optional[Iterable[str]] = None,
    *,
    padding_px: int = 12,
    window_rect: Optional[Sequence[float]] = None,
) -> str:
    """Return a self-contained Blender Python snippet projecting 3D mesh bounds to screen 2D.

    Executing the returned code inside Blender populates ``RESULT`` with a
    ``screen_physical`` bounding-box dictionary (``x``, ``y``, ``width``, ``height``,
    ``coord_space``, ``anchor``, ``projected``, ``object_count``).
    """
    names_lit = repr(list(object_names)) if object_names is not None else "None"
    wrect_lit = repr([float(v) for v in window_rect]) if window_rect is not None else "None"
    return f"""
import bpy
from bpy_extras.view3d_utils import location_3d_to_region_2d
from mathutils import Vector

_target_names = {names_lit}
_padding = {int(padding_px)}
_win_rect = {wrect_lit}

def _blender_project_bbox():
    win = bpy.context.window
    area = next((a for a in bpy.context.screen.areas if a.type == "VIEW_3D"), None)
    if area is None:
        return {{
            "x": 200.0,
            "y": 160.0,
            "width": 400.0,
            "height": 300.0,
            "coord_space": "screen_physical",
            "anchor": "viewport_fallback",
            "projected": False,
            "object_count": 0,
        }}
    region = next((r for r in area.regions if r.type == "WINDOW"), None)
    rv3d = area.spaces.active.region_3d if area.spaces.active else None
    if region is None or rv3d is None:
        return {{
            "x": 200.0,
            "y": 160.0,
            "width": 400.0,
            "height": 300.0,
            "coord_space": "screen_physical",
            "anchor": "viewport_fallback",
            "projected": False,
            "object_count": 0,
        }}

    if _win_rect is not None and len(_win_rect) == 4:
        wx, wy, ww, wh = _win_rect
        client_left = wx
        client_top = wy + max(0.0, wh - float(win.height))
    else:
        client_left = float(win.x)
        client_top = float(win.y)
        try:
            import ctypes
            import ctypes.wintypes as wt
            hwnd = ctypes.windll.user32.GetForegroundWindow()
            pt = wt.POINT(0, 0)
            if hwnd and ctypes.windll.user32.ClientToScreen(hwnd, ctypes.byref(pt)):
                client_left = float(pt.x)
                client_top = float(pt.y)
        except Exception:
            pass

    vp_x = client_left + float(region.x)
    vp_y = client_top + float(win.height - (region.y + region.height))
    vp_w = float(region.width)
    vp_h = float(region.height)

    if _target_names:
        objs = [bpy.data.objects[n] for n in _target_names if n in bpy.data.objects]
    else:
        objs = [
            o for o in bpy.context.selected_objects
            if o.type in ("MESH", "CURVE", "SURFACE", "META", "FONT", "ARMATURE")
        ]
        if not objs:
            objs = [o for o in bpy.context.visible_objects if o.type == "MESH"]

    xs, ys = [], []
    for obj in objs:
        mw = obj.matrix_world
        for corner in obj.bound_box:
            co2d = location_3d_to_region_2d(region, rv3d, mw @ Vector(corner))
            if co2d is not None:
                sx = vp_x + float(co2d.x)
                sy = vp_y + float(region.height - co2d.y)
                xs.append(sx)
                ys.append(sy)

    if xs and ys:
        x0 = max(vp_x, min(xs) - _padding)
        y0 = max(vp_y, min(ys) - _padding)
        x1 = min(vp_x + vp_w, max(xs) + _padding)
        y1 = min(vp_y + vp_h, max(ys) + _padding)
        if x1 - x0 >= 16.0 and y1 - y0 >= 16.0:
            return {{
                "x": round(x0, 1),
                "y": round(y0, 1),
                "width": round(x1 - x0, 1),
                "height": round(y1 - y0, 1),
                "coord_space": "screen_physical",
                "anchor": "mesh_bbox",
                "projected": True,
                "object_count": len(objs),
            }}

    return {{
        "x": round(vp_x + vp_w * 0.24, 1),
        "y": round(vp_y + vp_h * 0.16, 1),
        "width": round(vp_w * 0.52, 1),
        "height": round(vp_h * 0.68, 1),
        "coord_space": "screen_physical",
        "anchor": "viewport_fallback",
        "projected": False,
        "object_count": len(objs),
    }}

RESULT = _blender_project_bbox()
""".strip()


def maya_project_bbox_code(
    object_names: Optional[Iterable[str]] = None,
    *,
    padding_px: int = 12,
) -> str:
    """Return a self-contained Maya Python snippet projecting 3D bounds via ``M3dView.worldToView``.

    Executing the returned code inside Maya populates ``RESULT`` with a
    ``screen_physical`` 2D bounding-box dictionary.
    """
    names_lit = repr(list(object_names)) if object_names is not None else "None"
    return f"""
import maya.cmds as cmds
import maya.OpenMaya as om
import maya.OpenMayaUI as omui

try:
    from PySide6 import QtCore, QtWidgets
    from shiboken6 import wrapInstance
except ImportError:
    from PySide2 import QtCore, QtWidgets
    from shiboken2 import wrapInstance

_target_names = {names_lit}
_padding = {int(padding_px)}

def _maya_project_bbox():
    view = omui.M3dView.active3dView()
    widget_ptr = int(view.widget())
    widget = wrapInstance(widget_ptr, QtWidgets.QWidget)
    dpr = float(widget.devicePixelRatioF()) if hasattr(widget, "devicePixelRatioF") else 1.0
    tl = widget.mapToGlobal(QtCore.QPoint(0, 0))
    vp_x = float(tl.x()) * dpr
    vp_y = float(tl.y()) * dpr
    vp_w = float(view.portWidth())
    vp_h = float(view.portHeight())

    if _target_names:
        nodes = [n for n in _target_names if cmds.objExists(n)]
    else:
        nodes = cmds.ls(selection=True, long=True) or []
        if not nodes:
            shapes = cmds.ls(type="mesh", visible=True, long=True) or []
            nodes = list(dict.fromkeys(cmds.listRelatives(shapes, parent=True, fullPath=True) or []))

    xs, ys = [], []
    if nodes:
        bb = cmds.exactWorldBoundingBox(*nodes)
        x_min, y_min, z_min, x_max, y_max, z_max = bb
        x_util = om.MScriptUtil()
        y_util = om.MScriptUtil()
        x_ptr = x_util.asShortPtr()
        y_ptr = y_util.asShortPtr()
        for cx in (x_min, x_max):
            for cy in (y_min, y_max):
                for cz in (z_min, z_max):
                    ok = view.worldToView(om.MPoint(cx, cy, cz), x_ptr, y_ptr)
                    if ok:
                        px = float(x_util.getShort(x_ptr))
                        py = float(y_util.getShort(y_ptr))
                        xs.append(vp_x + px)
                        ys.append(vp_y + (vp_h - py))

    if xs and ys:
        x0 = max(vp_x, min(xs) - _padding)
        y0 = max(vp_y, min(ys) - _padding)
        x1 = min(vp_x + vp_w, max(xs) + _padding)
        y1 = min(vp_y + vp_h, max(ys) + _padding)
        if x1 - x0 >= 16.0 and y1 - y0 >= 16.0:
            return {{
                "x": round(x0, 1),
                "y": round(y0, 1),
                "width": round(x1 - x0, 1),
                "height": round(y1 - y0, 1),
                "coord_space": "screen_physical",
                "anchor": "mesh_bbox",
                "projected": True,
                "object_count": len(nodes),
            }}

    return {{
        "x": round(vp_x + vp_w * 0.24, 1),
        "y": round(vp_y + vp_h * 0.16, 1),
        "width": round(vp_w * 0.52, 1),
        "height": round(vp_h * 0.68, 1),
        "coord_space": "screen_physical",
        "anchor": "viewport_fallback",
        "projected": False,
        "object_count": len(nodes),
    }}

RESULT = _maya_project_bbox()
""".strip()


def houdini_project_bbox_code(
    node_paths: Optional[Iterable[str]] = None,
    *,
    padding_px: int = 12,
) -> str:
    """Return a self-contained Houdini Python snippet projecting bounds via ``viewport.mapToScreen``.

    Executing the returned code inside Houdini populates ``RESULT`` with a
    ``screen_physical`` 2D bounding-box dictionary.
    """
    paths_lit = repr(list(node_paths)) if node_paths is not None else "None"
    return f"""
import hou

_node_paths = {paths_lit}
_padding = {int(padding_px)}

def _houdini_project_bbox():
    viewer = hou.ui.paneTabOfType(hou.paneTabType.SceneViewer)
    if viewer is None:
        return {{
            "x": 200.0,
            "y": 160.0,
            "width": 400.0,
            "height": 300.0,
            "coord_space": "screen_physical",
            "anchor": "viewport_fallback",
            "projected": False,
            "object_count": 0,
        }}
    vp = viewer.curViewport()
    vx, vy, vw, vh = vp.size()

    vp_x, vp_y = 0.0, 0.0
    try:
        mw = hou.qt.mainWindow()
        dpr = float(mw.devicePixelRatioF()) if hasattr(mw, "devicePixelRatioF") else 1.0
        geo_rect = mw.geometry()
        vp_x = float(geo_rect.x()) * dpr + float(vx)
        vp_y = float(geo_rect.y()) * dpr + float(vy)
    except Exception:
        vp_x = float(vx)
        vp_y = float(vy)
    vp_w = float(vw)
    vp_h = float(vh)

    nodes = []
    if _node_paths:
        for p in _node_paths:
            n = hou.node(p)
            if n is not None:
                nodes.append(n)
    else:
        obj_root = hou.node("/obj")
        if obj_root is not None:
            for child in obj_root.children():
                if child.type().name() == "geo" and child.isDisplayFlagSet():
                    disp = child.displayNode()
                    if disp is not None:
                        nodes.append(disp)

    xs, ys = [], []
    for n in nodes:
        geo = n.geometry() if hasattr(n, "geometry") else None
        if geo is None:
            continue
        bb = geo.boundingBox()
        mn, mx = bb.minvec(), bb.maxvec()
        parent_xform = (
            n.parent().worldTransform()
            if n.parent() and hasattr(n.parent(), "worldTransform")
            else hou.Matrix4(1.0)
        )
        for cx in (mn[0], mx[0]):
            for cy in (mn[1], mx[1]):
                for cz in (mn[2], mx[2]):
                    wpt = hou.Vector3(cx, cy, cz) * parent_xform
                    spt = vp.mapToScreen(wpt)
                    xs.append(vp_x + float(spt[0]))
                    ys.append(vp_y + (vp_h - float(spt[1])))

    if xs and ys:
        x0 = max(vp_x, min(xs) - _padding)
        y0 = max(vp_y, min(ys) - _padding)
        x1 = min(vp_x + vp_w, max(xs) + _padding)
        y1 = min(vp_y + vp_h, max(ys) + _padding)
        if x1 - x0 >= 16.0 and y1 - y0 >= 16.0:
            return {{
                "x": round(x0, 1),
                "y": round(y0, 1),
                "width": round(x1 - x0, 1),
                "height": round(y1 - y0, 1),
                "coord_space": "screen_physical",
                "anchor": "mesh_bbox",
                "projected": True,
                "object_count": len(nodes),
            }}

    return {{
        "x": round(vp_x + vp_w * 0.24, 1),
        "y": round(vp_y + vp_h * 0.16, 1),
        "width": round(vp_w * 0.52, 1),
        "height": round(vp_h * 0.68, 1),
        "coord_space": "screen_physical",
        "anchor": "viewport_fallback",
        "projected": False,
        "object_count": len(nodes),
    }}

RESULT = _houdini_project_bbox()
""".strip()


def ue_project_bbox_code(
    actor_labels: Optional[Iterable[str]] = None,
    *,
    padding_px: int = 12,
    window_rect: Optional[Sequence[float]] = None,
    fov_deg: float = 90.0,
) -> str:
    """Return a self-contained Unreal Engine Editor Python snippet projecting 3D actor bounds.

    Executing the returned code on Unreal's Slate main thread populates ``RESULT``
    with a ``screen_physical`` 2D bounding-box dictionary.
    """
    labels_lit = repr(list(actor_labels)) if actor_labels is not None else "None"
    wrect_lit = repr([float(v) for v in window_rect]) if window_rect is not None else "None"
    return f"""
import math
import unreal

_actor_labels = {labels_lit}
_padding = {int(padding_px)}
_win_rect = {wrect_lit}
_hfov_deg = {float(fov_deg)}

def _ue_project_bbox():
    if _win_rect is not None and len(_win_rect) == 4:
        wx, wy, ww, wh = _win_rect
    else:
        wx, wy, ww, wh = 0.0, 0.0, 1920.0, 1080.0
        try:
            import ctypes
            import ctypes.wintypes as wt
            hwnd = ctypes.windll.user32.GetForegroundWindow()
            r = wt.RECT()
            if hwnd and ctypes.windll.user32.GetWindowRect(hwnd, ctypes.byref(r)):
                wx, wy = float(r.left), float(r.top)
                ww, wh = float(r.right - r.left), float(r.bottom - r.top)
        except Exception:
            pass

    # Approximate inner level viewport rect inside UE Editor frame
    vp_x = wx + ww * 0.06
    vp_y = wy + wh * 0.13
    vp_w = ww * 0.70
    vp_h = wh * 0.70

    actor_sub = unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    editor_sub = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem)

    if _actor_labels:
        want = set(_actor_labels)
        actors = [a for a in actor_sub.get_all_level_actors() if a.get_actor_label() in want]
    else:
        actors = list(actor_sub.get_selected_level_actors())
        if not actors:
            actors = [
                a for a in actor_sub.get_all_level_actors()
                if a.get_class().get_name() in ("StaticMeshActor", "GeometryCacheActor", "SkeletalMeshActor")
            ]

    cam_info = editor_sub.get_level_viewport_camera_info()
    if cam_info is None or not actors:
        return {{
            "x": round(vp_x + vp_w * 0.24, 1),
            "y": round(vp_y + vp_h * 0.16, 1),
            "width": round(vp_w * 0.52, 1),
            "height": round(vp_h * 0.68, 1),
            "coord_space": "screen_physical",
            "anchor": "viewport_fallback",
            "projected": False,
            "object_count": len(actors),
        }}

    cam_loc, cam_rot = cam_info
    fwd = cam_rot.get_forward_vector()
    right = cam_rot.get_right_vector()
    up = cam_rot.get_up_vector()

    aspect = vp_w / max(1.0, vp_h)
    tan_h = math.tan(math.radians(_hfov_deg) * 0.5)
    tan_v = tan_h / aspect

    xs, ys = [], []
    for actor in actors:
        origin, extent = actor.get_actor_bounds(False)
        for sx in (-1.0, 1.0):
            for sy in (-1.0, 1.0):
                for sz in (-1.0, 1.0):
                    dx = (origin.x + sx * extent.x) - cam_loc.x
                    dy = (origin.y + sy * extent.y) - cam_loc.y
                    dz = (origin.z + sz * extent.z) - cam_loc.z
                    depth = dx * fwd.x + dy * fwd.y + dz * fwd.z
                    if depth <= 1.0:
                        continue
                    rx = dx * right.x + dy * right.y + dz * right.z
                    uz = dx * up.x + dy * up.y + dz * up.z
                    ndc_x = (rx / depth) / tan_h
                    ndc_y = (uz / depth) / tan_v
                    px = vp_x + (ndc_x * 0.5 + 0.5) * vp_w
                    py = vp_y + (0.5 - ndc_y * 0.5) * vp_h
                    xs.append(px)
                    ys.append(py)

    if xs and ys:
        x0 = max(vp_x, min(xs) - _padding)
        y0 = max(vp_y, min(ys) - _padding)
        x1 = min(vp_x + vp_w, max(xs) + _padding)
        y1 = min(vp_y + vp_h, max(ys) + _padding)
        if x1 - x0 >= 16.0 and y1 - y0 >= 16.0:
            return {{
                "x": round(x0, 1),
                "y": round(y0, 1),
                "width": round(x1 - x0, 1),
                "height": round(y1 - y0, 1),
                "coord_space": "screen_physical",
                "anchor": "mesh_bbox",
                "projected": True,
                "object_count": len(actors),
            }}

    return {{
        "x": round(vp_x + vp_w * 0.24, 1),
        "y": round(vp_y + vp_h * 0.16, 1),
        "width": round(vp_w * 0.52, 1),
        "height": round(vp_h * 0.68, 1),
        "coord_space": "screen_physical",
        "anchor": "viewport_fallback",
        "projected": False,
        "object_count": len(actors),
    }}

RESULT = _ue_project_bbox()
""".strip()


def ue_ensure_realtime_code(
    *,
    disable_vsync: bool = True,
    extra_cvars: Optional[Iterable[str]] = None,
) -> str:
    """Return an Unreal Engine Editor Python snippet disabling background throttling & forcing realtime.

    Disables ``UEditorPerformanceSettings::bThrottleCPUWhenNotForeground`` (which
    otherwise drops unfocused UE viewports to ~4 FPS), disables Slate/engine
    background throttling CVars, enables realtime rendering across every Level
    Viewport configuration key, and invalidates viewports so headless/remote
    orchestration renders smoothly even while unfocused.
    """
    cvars = [
        "Slate.bAllowThrottling 0",
        "t.IdleWhenNotForeground 0",
        "r.DontLimitOnBattery 1",
    ]
    if disable_vsync:
        cvars.append("r.VSyncEditor 0")
    if extra_cvars is not None:
        cvars.extend(str(c) for c in extra_cvars)
    cvars_lit = repr(tuple(cvars))
    return f"""
import unreal

_cvars = {cvars_lit}

def _ue_ensure_realtime():
    ues = unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem)
    lvs = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    w = ues.get_editor_world()

    # 1. Disable UEditorPerformanceSettings::bThrottleCPUWhenNotForeground (4 FPS background throttle)
    perf_disabled = False
    try:
        cls = unreal.load_class(None, "/Script/UnrealEd.EditorPerformanceSettings")
        if cls:
            cdo = unreal.get_default_object(cls)
            cdo.set_editor_property("bThrottleCPUWhenNotForeground", False)
            perf_disabled = cdo.get_editor_property("bThrottleCPUWhenNotForeground") is False
    except Exception:
        perf_disabled = False

    # 2. Disable Slate & engine background throttling CVars
    for cmd in _cvars:
        unreal.SystemLibrary.execute_console_command(w, cmd)

    # 3. Enable realtime across default + every viewport config key (FourPanes2x2 Viewport0..3 etc.)
    keys = [str(k) for k in lvs.get_viewport_config_keys()]
    lvs.editor_set_viewport_realtime(True)
    for k in keys:
        try:
            lvs.editor_set_viewport_realtime(True, k)
        except Exception:
            pass
    lvs.editor_invalidate_viewports()

    return {{
        "perf_throttle_disabled": perf_disabled,
        "slate_allow_throttling": unreal.SystemLibrary.get_console_variable_int_value("Slate.bAllowThrottling"),
        "idle_when_not_foreground": unreal.SystemLibrary.get_console_variable_int_value("t.IdleWhenNotForeground"),
        "active_viewport_key": str(lvs.get_active_viewport_config_key()),
        "viewport_keys": keys,
        "frame_count": unreal.SystemLibrary.get_frame_count(),
    }}

RESULT = _ue_ensure_realtime()
""".strip()
