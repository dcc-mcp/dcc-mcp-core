"""Canonical cross-DCC interchange subpackage.

Provides zero-dependency (Python 3.7+ stdlib) building blocks for multi-DCC
asset pipelines across Blender, Maya, Houdini, Unreal Engine, 3ds Max, ZBrush,
and SpeedTree:

- :mod:`dcc_mcp_core.exchange.coordinates`: Coordinate profiles, exact unit
  scaling, point/vector transforms, canonical orbit camera framing, and
  Unreal Engine Alembic orientation compensation.
- :mod:`dcc_mcp_core.exchange.manifest`: Sidecar ``.dcc-exchange.json``
  OpenPBR material & handoff manifest serialization.
- :mod:`dcc_mcp_core.exchange.snippets`: Host-side 3D-to-screen bounding-box
  projection snippets and Unreal Engine zero-throttle realtime viewport setup.
"""

from __future__ import annotations

from dcc_mcp_core.exchange.coordinates import CANONICAL_PROFILE
from dcc_mcp_core.exchange.coordinates import DCC_PROFILES
from dcc_mcp_core.exchange.coordinates import SUPPORTED_DCCS
from dcc_mcp_core.exchange.coordinates import DccCoordinateProfile
from dcc_mcp_core.exchange.coordinates import Mat3
from dcc_mcp_core.exchange.coordinates import Vec3
from dcc_mcp_core.exchange.coordinates import canonical_abc_actor_yaw
from dcc_mcp_core.exchange.coordinates import canonical_orbit_camera
from dcc_mcp_core.exchange.coordinates import canonical_to_dcc
from dcc_mcp_core.exchange.coordinates import convert_point
from dcc_mcp_core.exchange.coordinates import convert_vector
from dcc_mcp_core.exchange.coordinates import dcc_to_canonical
from dcc_mcp_core.exchange.coordinates import get_profile
from dcc_mcp_core.exchange.coordinates import scale_factor
from dcc_mcp_core.exchange.manifest import EXCHANGE_SCHEMA_VERSION
from dcc_mcp_core.exchange.manifest import ExchangeManifest
from dcc_mcp_core.exchange.manifest import MaterialSpec
from dcc_mcp_core.exchange.manifest import load_manifest
from dcc_mcp_core.exchange.manifest import manifest_path_for
from dcc_mcp_core.exchange.manifest import save_manifest
from dcc_mcp_core.exchange.snippets import blender_project_bbox_code
from dcc_mcp_core.exchange.snippets import houdini_project_bbox_code
from dcc_mcp_core.exchange.snippets import maya_project_bbox_code
from dcc_mcp_core.exchange.snippets import ue_ensure_realtime_code
from dcc_mcp_core.exchange.snippets import ue_project_bbox_code

__all__ = [
    "CANONICAL_PROFILE",
    "DCC_PROFILES",
    "EXCHANGE_SCHEMA_VERSION",
    "SUPPORTED_DCCS",
    "DccCoordinateProfile",
    "ExchangeManifest",
    "Mat3",
    "MaterialSpec",
    "Vec3",
    "blender_project_bbox_code",
    "canonical_abc_actor_yaw",
    "canonical_orbit_camera",
    "canonical_to_dcc",
    "convert_point",
    "convert_vector",
    "dcc_to_canonical",
    "get_profile",
    "houdini_project_bbox_code",
    "load_manifest",
    "manifest_path_for",
    "maya_project_bbox_code",
    "save_manifest",
    "scale_factor",
    "ue_ensure_realtime_code",
    "ue_project_bbox_code",
]
