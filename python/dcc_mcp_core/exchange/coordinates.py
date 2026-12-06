"""Canonical cross-DCC coordinate profiles, transforms, and orbit camera math.

Canonical Space (``canonical``):
    - Unit: ``1.0 = 1 meter`` (``unit_scale_m = 1.0``)
    - Up: ``+Y`` ``(0, 1, 0)``
    - Forward: ``+Z`` ``(0, 0, 1)``
    - Handedness: Right-Handed (``+X x +Y = +Z``)

Supported DCC profiles:
    - ``blender``   : ``+Z Up``, ``-Y Forward``, Right-Handed, ``1.0 m`` (meters)
    - ``maya``      : ``+Y Up``, ``+Z Forward``, Right-Handed, ``0.01 m`` (centimeters)
    - ``houdini``   : ``+Y Up``, ``+Z Forward``, Right-Handed, ``1.0 m`` (meters)
    - ``unreal``    : ``+Z Up``, ``+X Forward``, Left-Handed,  ``0.01 m`` (centimeters)
    - ``3dsmax``    : ``+Z Up``, ``-Y Forward``, Right-Handed, ``0.01 m`` (centimeters)
    - ``zbrush``    : ``+Y Up``, ``+Z Forward``, Right-Handed, ``1.0 m`` (optimal 2-unit sculpt scale)
    - ``speedtree`` : ``+Z Up``, ``-Y Forward``, Right-Handed, ``0.3048 m`` (feet)

Zero external dependencies (Python 3.7+ stdlib only) so this module can be
imported directly inside Blender, Maya, Houdini, Unreal Engine, 3ds Max,
ZBrush bridges, SpeedTree tools, or external orchestrator scripts.
"""

from __future__ import annotations

import dataclasses
import math
from typing import Any
from typing import Dict
from typing import Sequence
from typing import Tuple
from typing import Union

from dcc_mcp_core.spatial import SpatialConvention

Vec3 = Tuple[float, float, float]
Mat3 = Tuple[Vec3, Vec3, Vec3]

_AXIS_VECTORS: Dict[str, Vec3] = {
    "+X": (1.0, 0.0, 0.0),
    "-X": (-1.0, 0.0, 0.0),
    "+Y": (0.0, 1.0, 0.0),
    "-Y": (0.0, -1.0, 0.0),
    "+Z": (0.0, 0.0, 1.0),
    "-Z": (0.0, 0.0, -1.0),
}

_VECTOR_TO_AXIS: Dict[Tuple[int, int, int], str] = {
    (1, 0, 0): "+X",
    (-1, 0, 0): "-X",
    (0, 1, 0): "+Y",
    (0, -1, 0): "-Y",
    (0, 0, 1): "+Z",
    (0, 0, -1): "-Z",
}

__all__ = [
    "CANONICAL_PROFILE",
    "DCC_PROFILES",
    "SUPPORTED_DCCS",
    "DccCoordinateProfile",
    "Mat3",
    "Vec3",
    "canonical_abc_actor_yaw",
    "canonical_orbit_camera",
    "canonical_to_dcc",
    "convert_point",
    "convert_vector",
    "dcc_to_canonical",
    "get_profile",
    "scale_factor",
]


def _normalize_axis(value: str) -> str:
    if not isinstance(value, str):
        raise TypeError("axis values must be strings")
    axis = value.strip().upper().replace("\u2212", "-")
    if axis in ("X", "Y", "Z"):
        axis = "+" + axis
    if axis not in _AXIS_VECTORS:
        raise ValueError(f"invalid signed axis {value!r}; expected one of {sorted(_AXIS_VECTORS)}")
    return axis


def _cross(a: Vec3, b: Vec3) -> Vec3:
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def _sub(a: Vec3, b: Vec3) -> Vec3:
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def _norm(v: Vec3) -> float:
    return math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])


def _normalize(v: Vec3) -> Vec3:
    length = _norm(v)
    if length <= 1e-12:
        raise ValueError("Cannot normalize zero-length vector")
    return (v[0] / length, v[1] / length, v[2] / length)


def _mat3_mul_vec(m: Mat3, v: Vec3) -> Vec3:
    return (
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    )


def _mat3_transpose(m: Mat3) -> Mat3:
    return (
        (m[0][0], m[1][0], m[2][0]),
        (m[0][1], m[1][1], m[2][1]),
        (m[0][2], m[1][2], m[2][2]),
    )


@dataclasses.dataclass(frozen=True)
class DccCoordinateProfile:
    """Native coordinate, axis, handedness, and unit definition for a DCC."""

    name: str
    up_axis: str
    forward_axis: str
    right_handed: bool
    unit_scale_m: float

    def __post_init__(self) -> None:
        up = _normalize_axis(self.up_axis)
        forward = _normalize_axis(self.forward_axis)
        if up[-1] == forward[-1]:
            raise ValueError(f"up_axis ({up!r}) and forward_axis ({forward!r}) must be orthogonal")
        if isinstance(self.unit_scale_m, bool):
            raise TypeError("unit_scale_m must be a positive finite number")
        unit_scale = float(self.unit_scale_m)
        if not math.isfinite(unit_scale) or unit_scale <= 0.0:
            raise ValueError("unit_scale_m must be a positive finite number")
        object.__setattr__(self, "up_axis", up)
        object.__setattr__(self, "forward_axis", forward)
        object.__setattr__(self, "right_handed", bool(self.right_handed))
        object.__setattr__(self, "unit_scale_m", unit_scale)

    @property
    def up_vec(self) -> Vec3:
        """Unit vector along this DCC's native up axis."""
        return _AXIS_VECTORS[self.up_axis]

    @property
    def forward_vec(self) -> Vec3:
        """Unit vector along this DCC's native forward axis."""
        return _AXIS_VECTORS[self.forward_axis]

    @property
    def lateral_vec(self) -> Vec3:
        """Image of Canonical ``+X`` in this DCC's native axis space.

        In Canonical RH space (``+Y Up``, ``+Z Forward``), ``+Y x +Z = +X``.
        Multiplying ``up x forward`` by ``+1`` (RH) or ``-1`` (LH) guarantees an
        exact orthogonal basis whose determinant equals ``+1`` for RH and ``-1``
        for LH.
        """
        cx, cy, cz = _cross(self.up_vec, self.forward_vec)
        sign = 1.0 if self.right_handed else -1.0
        return (sign * cx, sign * cy, sign * cz)

    @property
    def lateral_axis(self) -> str:
        """Signed axis label corresponding to :attr:`lateral_vec`."""
        vx, vy, vz = self.lateral_vec
        return _VECTOR_TO_AXIS[(round(vx), round(vy), round(vz))]

    @property
    def canonical_to_native_matrix(self) -> Mat3:
        """3x3 orthogonal matrix mapping Canonical basis vectors into native axes."""
        ex = self.lateral_vec
        ey = self.up_vec
        ez = self.forward_vec
        return (
            (ex[0], ey[0], ez[0]),
            (ex[1], ey[1], ez[1]),
            (ex[2], ey[2], ez[2]),
        )

    @property
    def native_to_canonical_matrix(self) -> Mat3:
        """Exact inverse (transpose) mapping native axes back to Canonical axes."""
        return _mat3_transpose(self.canonical_to_native_matrix)

    @property
    def handedness(self) -> str:
        """Return ``'RH'`` for right-handed or ``'LH'`` for left-handed."""
        return "RH" if self.right_handed else "LH"

    def to_spatial_convention(self) -> SpatialConvention:
        """Convert this profile into a :class:`~dcc_mcp_core.spatial.SpatialConvention`."""
        return SpatialConvention(
            right=self.lateral_axis,
            up=self.up_axis,
            forward=self.forward_axis,
            meters_per_unit=self.unit_scale_m,
            name=self.name,
        )

    def to_dict(self) -> Dict[str, Any]:
        """Serialize this coordinate profile to a JSON-compatible dictionary."""
        return {
            "name": self.name,
            "up_axis": self.up_axis,
            "forward_axis": self.forward_axis,
            "right_handed": self.right_handed,
            "handedness": self.handedness,
            "unit_scale_m": self.unit_scale_m,
        }


CANONICAL_PROFILE = DccCoordinateProfile(
    name="canonical",
    up_axis="+Y",
    forward_axis="+Z",
    right_handed=True,
    unit_scale_m=1.0,
)

DCC_PROFILES: Dict[str, DccCoordinateProfile] = {
    "canonical": CANONICAL_PROFILE,
    "blender": DccCoordinateProfile(
        name="blender",
        up_axis="+Z",
        forward_axis="-Y",
        right_handed=True,
        unit_scale_m=1.0,
    ),
    "maya": DccCoordinateProfile(
        name="maya",
        up_axis="+Y",
        forward_axis="+Z",
        right_handed=True,
        unit_scale_m=0.01,
    ),
    "houdini": DccCoordinateProfile(
        name="houdini",
        up_axis="+Y",
        forward_axis="+Z",
        right_handed=True,
        unit_scale_m=1.0,
    ),
    "unreal": DccCoordinateProfile(
        name="unreal",
        up_axis="+Z",
        forward_axis="+X",
        right_handed=False,
        unit_scale_m=0.01,
    ),
    "3dsmax": DccCoordinateProfile(
        name="3dsmax",
        up_axis="+Z",
        forward_axis="-Y",
        right_handed=True,
        unit_scale_m=0.01,
    ),
    "zbrush": DccCoordinateProfile(
        name="zbrush",
        up_axis="+Y",
        forward_axis="+Z",
        right_handed=True,
        unit_scale_m=1.0,
    ),
    "speedtree": DccCoordinateProfile(
        name="speedtree",
        up_axis="+Z",
        forward_axis="-Y",
        right_handed=True,
        unit_scale_m=0.3048,
    ),
}

SUPPORTED_DCCS: Tuple[str, ...] = (
    "blender",
    "maya",
    "houdini",
    "unreal",
    "3dsmax",
    "zbrush",
    "speedtree",
)

_DCC_ALIASES: Dict[str, str] = {
    "ue": "unreal",
    "ue5": "unreal",
    "unreal_engine": "unreal",
    "unreal-engine": "unreal",
    "max": "3dsmax",
    "3ds_max": "3dsmax",
    "3ds-max": "3dsmax",
    "hou": "houdini",
    "bpy": "blender",
    "zb": "zbrush",
    "z_brush": "zbrush",
    "z-brush": "zbrush",
    "st": "speedtree",
    "speed_tree": "speedtree",
    "speed-tree": "speedtree",
}


def get_profile(dcc: Union[str, DccCoordinateProfile]) -> DccCoordinateProfile:
    """Resolve a DCC name (or alias) to its :class:`DccCoordinateProfile`."""
    if isinstance(dcc, DccCoordinateProfile):
        return dcc
    key = str(dcc).strip().lower()
    key = _DCC_ALIASES.get(key, key)
    if key not in DCC_PROFILES:
        valid = ", ".join(sorted(k for k in DCC_PROFILES if k != "canonical"))
        raise KeyError(f"Unknown DCC profile {dcc!r}. Expected one of: {valid}")
    return DCC_PROFILES[key]


def scale_factor(
    src_dcc: Union[str, DccCoordinateProfile],
    dst_dcc: Union[str, DccCoordinateProfile],
) -> float:
    """Return the exact linear scale multiplier from ``src_dcc`` to ``dst_dcc``.

    Example: ``scale_factor("blender", "maya") == 100.0`` (1 m -> 100 cm).
    """
    src = get_profile(src_dcc)
    dst = get_profile(dst_dcc)
    return src.unit_scale_m / dst.unit_scale_m


def dcc_to_canonical(
    pt: Sequence[float],
    src_dcc: Union[str, DccCoordinateProfile],
) -> Vec3:
    """Convert a 3D point from ``src_dcc`` native space into Canonical space (meters)."""
    src = get_profile(src_dcc)
    p = (
        float(pt[0]) * src.unit_scale_m,
        float(pt[1]) * src.unit_scale_m,
        float(pt[2]) * src.unit_scale_m,
    )
    return _mat3_mul_vec(src.native_to_canonical_matrix, p)


def canonical_to_dcc(
    pt: Sequence[float],
    dst_dcc: Union[str, DccCoordinateProfile],
) -> Vec3:
    """Convert a 3D point from Canonical space (meters) into ``dst_dcc`` native space."""
    dst = get_profile(dst_dcc)
    p_c = (float(pt[0]), float(pt[1]), float(pt[2]))
    rot = _mat3_mul_vec(dst.canonical_to_native_matrix, p_c)
    inv_scale = 1.0 / dst.unit_scale_m
    return (rot[0] * inv_scale, rot[1] * inv_scale, rot[2] * inv_scale)


def convert_point(
    pt: Sequence[float],
    src_dcc: Union[str, DccCoordinateProfile],
    dst_dcc: Union[str, DccCoordinateProfile],
) -> Vec3:
    """Convert a 3D point directly from ``src_dcc`` native coordinates to ``dst_dcc``."""
    return canonical_to_dcc(dcc_to_canonical(pt, src_dcc), dst_dcc)


def convert_vector(
    vec: Sequence[float],
    src_dcc: Union[str, DccCoordinateProfile],
    dst_dcc: Union[str, DccCoordinateProfile],
) -> Vec3:
    """Convert a unitless 3D direction vector from ``src_dcc`` axes to ``dst_dcc`` axes."""
    src = get_profile(src_dcc)
    dst = get_profile(dst_dcc)
    v_c = _mat3_mul_vec(src.native_to_canonical_matrix, (float(vec[0]), float(vec[1]), float(vec[2])))
    return _mat3_mul_vec(dst.canonical_to_native_matrix, v_c)


def canonical_orbit_camera(
    dcc: Union[str, DccCoordinateProfile],
    target_m: Sequence[float] = (0.0, 1.4, 0.0),
    distance_m: float = 8.6,
    azimuth_deg: float = 38.0,
    elevation_deg: float = 22.0,
    fov_deg: float = 45.0,
    aspect: float = 16.0 / 9.0,
    sensor_width_mm: float = 36.0,
) -> Dict[str, Any]:
    """Compute native camera position and rotation for ``dcc`` matching Canonical orbit framing.

    In Canonical space (``+Y Up``, ``+Z Forward``, meters):
      - ``azimuth_deg = 0, elevation_deg = 0`` places the camera at ``+Z * distance_m``
        looking back toward ``target_m`` (facing the front of a ``+Z``-facing hero).
      - Increasing ``azimuth_deg`` orbits around ``+Y`` from ``+Z`` toward ``+X``.
      - Increasing ``elevation_deg`` raises the camera above the horizontal plane.

    Returns a dictionary containing native ``location``, ``target``, ``rotation_deg``,
    ``rotation_rad``, ``fov_deg`` (vertical), ``horizontal_fov_deg``, ``lens_mm``,
    and DCC-specific rotation keys (``pitch_deg``, ``yaw_deg``, ``roll_deg`` for Unreal).
    """
    profile = get_profile(dcc)
    tx, ty, tz = float(target_m[0]), float(target_m[1]), float(target_m[2])
    az = math.radians(float(azimuth_deg))
    el = math.radians(float(elevation_deg))
    d = float(distance_m)

    horiz = d * math.cos(el)
    pos_c: Vec3 = (
        tx + horiz * math.sin(az),
        ty + d * math.sin(el),
        tz + horiz * math.cos(az),
    )
    tgt_c: Vec3 = (tx, ty, tz)

    pos_n = canonical_to_dcc(pos_c, profile)
    tgt_n = canonical_to_dcc(tgt_c, profile)
    fwd_n = _normalize(_sub(tgt_n, pos_n))

    # Build consistent camera basis (right, up) from Canonical camera basis so
    # all DCCs — including Left-Handed Unreal — preserve identical screen-left/right.
    fwd_c = _normalize(_sub(tgt_c, pos_c))
    right_c = _normalize(_cross(fwd_c, (0.0, 1.0, 0.0)))
    up_c = _normalize(_cross(right_c, fwd_c))

    right_n = _normalize(_mat3_mul_vec(profile.canonical_to_native_matrix, right_c))
    up_n = _normalize(_mat3_mul_vec(profile.canonical_to_native_matrix, up_c))

    vfov_rad = math.radians(float(fov_deg))
    hfov_rad = 2.0 * math.atan(math.tan(vfov_rad * 0.5) * float(aspect))
    hfov_deg = math.degrees(hfov_rad)
    lens_mm = sensor_width_mm / (2.0 * math.tan(hfov_rad * 0.5))

    dx, dy, dz = fwd_n
    name = profile.name

    if name in ("maya", "houdini", "zbrush", "canonical"):
        # Default camera looks along -Z, Up = +Y, XYZ Euler (R_z @ R_y @ R_x).
        rx_deg = math.degrees(math.asin(max(-1.0, min(1.0, dy))))
        ry_deg = math.degrees(math.atan2(-dx, -dz))
        rz_deg = 0.0
        rot_deg: Vec3 = (rx_deg, ry_deg, rz_deg)
        rot_order = "XYZ"
    elif name in ("blender", "3dsmax", "speedtree"):
        # Default camera looks along -Z, Up = +Y, XYZ Euler (R_z @ R_y @ R_x).
        # At rx=90 deg, camera looks horizontally along +Y with Up = +Z.
        rx_deg = math.degrees(math.acos(max(-1.0, min(1.0, -dz))))
        ry_deg = 0.0
        rz_deg = math.degrees(math.atan2(-dx, dy))
        rot_deg = (rx_deg, ry_deg, rz_deg)
        rot_order = "XYZ"
    elif name == "unreal":
        # Default UE camera looks along +X, Up = +Z, Right = +Y (LH).
        # FRotator: Pitch up = +Z, Yaw positive rotates +X toward +Y.
        pitch_deg = math.degrees(math.asin(max(-1.0, min(1.0, dz))))
        yaw_deg = math.degrees(math.atan2(dy, dx))
        roll_deg = 0.0
        # Tuple order matches unreal.Rotator(roll, pitch, yaw) positional signature.
        rot_deg = (roll_deg, pitch_deg, yaw_deg)
        rot_order = "FRotator(roll,pitch,yaw)"
    else:
        raise ValueError(f"Unsupported camera convention for profile {name!r}")

    out: Dict[str, Any] = {
        "dcc": name,
        "profile": profile.to_dict(),
        "location": pos_n,
        "target": tgt_n,
        "rotation_deg": rot_deg,
        "rotation_rad": tuple(math.radians(a) for a in rot_deg),
        "rotation_order": rot_order,
        "fov_deg": float(fov_deg),
        "horizontal_fov_deg": hfov_deg,
        "lens_mm": lens_mm,
        "forward": fwd_n,
        "right": right_n,
        "up": up_n,
    }
    if name == "unreal":
        out["roll_deg"] = rot_deg[0]
        out["pitch_deg"] = rot_deg[1]
        out["yaw_deg"] = rot_deg[2]
    return out


def canonical_abc_actor_yaw(az_deg: float = 38.0) -> float:
    """Return Unreal Engine actor Yaw (degrees) compensating Maya-preset Alembic import.

    ``AbcConversionPreset.MAYA`` maps Houdini/Maya RH (``+X`` Right, ``+Y`` Up,
    ``+Z`` Forward) to Unreal LH (``+X``, ``+Z``, ``+Y``). Relative to a canonical
    3/4 orbit camera at ``az_deg`` (e.g., ``38.0`` degrees, polar angle ``-52.0``
    degrees in UE XY), the imported Alembic hero faces polar angle ``+(90 - az_deg)``
    degrees, so rotating the spawned GeometryCache actor by
    ``-(180.0 - 2.0 * az_deg)`` (``-104.0`` deg at ``az_deg = 38.0``) aligns the
    Unreal silhouette identically with Blender, Houdini, and Maya.
    """
    return round(-(180.0 - 2.0 * float(az_deg)), 2)
