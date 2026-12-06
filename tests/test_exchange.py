"""Comprehensive tests for :mod:`dcc_mcp_core.exchange`."""

from __future__ import annotations

import ast
import math
import os
from pathlib import Path
import subprocess
import sys
from typing import Any

import pytest

import dcc_mcp_core
from dcc_mcp_core import exchange
from dcc_mcp_core.exchange import CANONICAL_PROFILE
from dcc_mcp_core.exchange import DCC_PROFILES
from dcc_mcp_core.exchange import EXCHANGE_SCHEMA_VERSION
from dcc_mcp_core.exchange import SUPPORTED_DCCS
from dcc_mcp_core.exchange import DccCoordinateProfile
from dcc_mcp_core.exchange import ExchangeManifest
from dcc_mcp_core.exchange import Mat3
from dcc_mcp_core.exchange import MaterialSpec
from dcc_mcp_core.exchange import Vec3
from dcc_mcp_core.exchange import blender_project_bbox_code
from dcc_mcp_core.exchange import canonical_abc_actor_yaw
from dcc_mcp_core.exchange import canonical_orbit_camera
from dcc_mcp_core.exchange import canonical_to_dcc
from dcc_mcp_core.exchange import convert_point
from dcc_mcp_core.exchange import convert_vector
from dcc_mcp_core.exchange import dcc_to_canonical
from dcc_mcp_core.exchange import get_profile
from dcc_mcp_core.exchange import houdini_project_bbox_code
from dcc_mcp_core.exchange import load_manifest
from dcc_mcp_core.exchange import manifest_path_for
from dcc_mcp_core.exchange import maya_project_bbox_code
from dcc_mcp_core.exchange import save_manifest
from dcc_mcp_core.exchange import scale_factor
from dcc_mcp_core.exchange import ue_ensure_realtime_code
from dcc_mcp_core.exchange import ue_project_bbox_code
from dcc_mcp_core.spatial import plan_spatial_conversion

ALL_SEVEN_DCCS = ("blender", "maya", "houdini", "unreal", "3dsmax", "zbrush", "speedtree")


def _dot(a: Vec3, b: Vec3) -> float:
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _sub(a: Vec3, b: Vec3) -> Vec3:
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def _mat3_det(m: Mat3) -> float:
    return (
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    )


def _mat3_mul(a: Mat3, b: Mat3) -> Mat3:
    return (
        (
            a[0][0] * b[0][0] + a[0][1] * b[1][0] + a[0][2] * b[2][0],
            a[0][0] * b[0][1] + a[0][1] * b[1][1] + a[0][2] * b[2][1],
            a[0][0] * b[0][2] + a[0][1] * b[1][2] + a[0][2] * b[2][2],
        ),
        (
            a[1][0] * b[0][0] + a[1][1] * b[1][0] + a[1][2] * b[2][0],
            a[1][0] * b[0][1] + a[1][1] * b[1][1] + a[1][2] * b[2][1],
            a[1][0] * b[0][2] + a[1][1] * b[1][2] + a[1][2] * b[2][2],
        ),
        (
            a[2][0] * b[0][0] + a[2][1] * b[1][0] + a[2][2] * b[2][0],
            a[2][0] * b[0][1] + a[2][1] * b[1][1] + a[2][2] * b[2][1],
            a[2][0] * b[0][2] + a[2][1] * b[1][2] + a[2][2] * b[2][2],
        ),
    )


def _mat3_mul_vec(m: Mat3, v: Vec3) -> Vec3:
    return (
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    )


def _rot_x(deg: float) -> Mat3:
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return ((1.0, 0.0, 0.0), (0.0, c, -s), (0.0, s, c))


def _rot_y(deg: float) -> Mat3:
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return ((c, 0.0, s), (0.0, 1.0, 0.0), (-s, 0.0, c))


def _rot_z(deg: float) -> Mat3:
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return ((c, -s, 0.0), (s, c, 0.0), (0.0, 0.0, 1.0))


def _reconstruct_native_camera_basis(cam: dict[str, Any]) -> tuple[Vec3, Vec3, Vec3]:
    """Reconstruct native ``(right, up, forward)`` purely from a DCC's native rotation angles."""
    dcc = cam["dcc"]
    if dcc in ("maya", "houdini", "zbrush", "canonical", "blender", "3dsmax", "speedtree"):
        rx, ry, rz = cam["rotation_deg"]
        m = _mat3_mul(_rot_z(rz), _mat3_mul(_rot_y(ry), _rot_x(rx)))
        right = _mat3_mul_vec(m, (1.0, 0.0, 0.0))
        up = _mat3_mul_vec(m, (0.0, 1.0, 0.0))
        fwd = _mat3_mul_vec(m, (0.0, 0.0, -1.0))
        return right, up, fwd
    if dcc == "unreal":
        pitch = math.radians(cam["pitch_deg"])
        yaw = math.radians(cam["yaw_deg"])
        cp, sp = math.cos(pitch), math.sin(pitch)
        cy, sy = math.cos(yaw), math.sin(yaw)
        fwd = (cp * cy, cp * sy, sp)
        right = (-sy, cy, 0.0)
        up = (-sp * cy, -sp * sy, cp)
        return right, up, fwd
    raise ValueError(f"Unknown dcc: {dcc}")


# ---------------------------------------------------------------------------
# 1. Profile registry, aliases, validation & orthogonality
# ---------------------------------------------------------------------------


def test_all_seven_dcc_profiles_registered() -> None:
    assert SUPPORTED_DCCS == ALL_SEVEN_DCCS
    assert "canonical" in DCC_PROFILES
    assert DCC_PROFILES["canonical"] == CANONICAL_PROFILE
    for name in ALL_SEVEN_DCCS:
        prof = get_profile(name)
        assert prof.name == name
        assert get_profile(prof) is prof
        d = prof.to_dict()
        assert d["name"] == name
        assert d["handedness"] in ("RH", "LH")


@pytest.mark.parametrize(
    ("alias", "expected"),
    [
        ("UE", "unreal"),
        ("ue5", "unreal"),
        ("unreal_engine", "unreal"),
        ("unreal-engine", "unreal"),
        ("max", "3dsmax"),
        ("3ds_max", "3dsmax"),
        ("3ds-max", "3dsmax"),
        ("hou", "houdini"),
        ("bpy", "blender"),
        ("zb", "zbrush"),
        ("z_brush", "zbrush"),
        ("z-brush", "zbrush"),
        ("st", "speedtree"),
        ("speed_tree", "speedtree"),
        ("speed-tree", "speedtree"),
        ("  Blender  ", "blender"),
    ],
)
def test_profile_aliases(alias: str, expected: str) -> None:
    assert get_profile(alias).name == expected


def test_unknown_profile_raises_key_error() -> None:
    with pytest.raises(KeyError, match="Unknown DCC profile"):
        get_profile("nonexistent_dcc")


def test_profile_validation_rejects_invalid_definitions() -> None:
    with pytest.raises(ValueError, match="orthogonal"):
        DccCoordinateProfile("bad", "+Y", "-Y", True, 1.0)
    with pytest.raises(ValueError, match="invalid signed axis"):
        DccCoordinateProfile("bad", "+W", "+Z", True, 1.0)
    with pytest.raises(TypeError, match="positive finite"):
        DccCoordinateProfile("bad", "+Y", "+Z", True, True)  # type: ignore[arg-type]
    with pytest.raises(ValueError, match="positive finite"):
        DccCoordinateProfile("bad", "+Y", "+Z", True, 0.0)
    with pytest.raises(ValueError, match="positive finite"):
        DccCoordinateProfile("bad", "+Y", "+Z", True, float("nan"))


@pytest.mark.parametrize("name", ("canonical", *ALL_SEVEN_DCCS))
def test_profile_matrices_orthogonal_and_determinant_matches_handedness(name: str) -> None:
    prof = get_profile(name)
    c2n = prof.canonical_to_native_matrix
    n2c = prof.native_to_canonical_matrix

    expected_det = 1.0 if prof.right_handed else -1.0
    assert abs(_mat3_det(c2n) - expected_det) < 1e-9
    assert abs(_mat3_det(n2c) - expected_det) < 1e-9

    prod = _mat3_mul(n2c, c2n)
    for r in range(3):
        for c in range(3):
            expected = 1.0 if r == c else 0.0
            assert abs(prod[r][c] - expected) < 1e-9


# ---------------------------------------------------------------------------
# 2. Scale factors, point/vector conversions & SpatialConvention interop
# ---------------------------------------------------------------------------


def test_scale_factors_and_reciprocity() -> None:
    assert scale_factor("blender", "maya") == pytest.approx(100.0)
    assert scale_factor("maya", "blender") == pytest.approx(0.01)
    assert scale_factor("blender", "houdini") == pytest.approx(1.0)
    assert scale_factor("houdini", "unreal") == pytest.approx(100.0)
    assert scale_factor("maya", "3dsmax") == pytest.approx(1.0)
    assert scale_factor("zbrush", "blender") == pytest.approx(1.0)
    assert scale_factor("zbrush", "maya") == pytest.approx(100.0)
    assert scale_factor("speedtree", "blender") == pytest.approx(0.3048)
    assert scale_factor("speedtree", "unreal") == pytest.approx(30.48)
    assert scale_factor("blender", "speedtree") == pytest.approx(1.0 / 0.3048)

    for a in ALL_SEVEN_DCCS:
        for b in ALL_SEVEN_DCCS:
            assert scale_factor(a, b) * scale_factor(b, a) == pytest.approx(1.0, rel=1e-12)


def test_point_and_vector_roundtrips_all_49_pairs() -> None:
    sample_pt = (1.25, 2.5, -0.75)
    sample_vec = (0.3, -0.7, 0.6480740698)
    for src in ALL_SEVEN_DCCS:
        for dst in ALL_SEVEN_DCCS:
            mapped_pt = convert_point(sample_pt, src, dst)
            back_pt = convert_point(mapped_pt, dst, src)
            assert back_pt == pytest.approx(sample_pt, abs=1e-9)

            mapped_vec = convert_vector(sample_vec, src, dst)
            back_vec = convert_vector(mapped_vec, dst, src)
            assert back_vec == pytest.approx(sample_vec, abs=1e-9)

            # Verify canonical intermediate matches direct point conversion
            via_canon = canonical_to_dcc(dcc_to_canonical(sample_pt, src), dst)
            assert mapped_pt == pytest.approx(via_canon, abs=1e-9)


def test_canonical_landmark_mappings_all_seven_dccs() -> None:
    # Canonical: +Y Up (0,1,0), +Z Forward (0,0,1), +X Lateral (1,0,0), meters
    assert convert_point((0, 1, 0), "canonical", "blender") == pytest.approx((0.0, 0.0, 1.0))
    assert convert_point((0, 0, 1), "canonical", "blender") == pytest.approx((0.0, -1.0, 0.0))

    assert convert_point((0, 1, 0), "canonical", "maya") == pytest.approx((0.0, 100.0, 0.0))
    assert convert_point((0, 0, 1), "canonical", "maya") == pytest.approx((0.0, 0.0, 100.0))

    assert convert_point((0, 1, 0), "canonical", "houdini") == pytest.approx((0.0, 1.0, 0.0))
    assert convert_point((0, 0, 1), "canonical", "houdini") == pytest.approx((0.0, 0.0, 1.0))

    assert convert_point((0, 1, 0), "canonical", "unreal") == pytest.approx((0.0, 0.0, 100.0))
    assert convert_point((0, 0, 1), "canonical", "unreal") == pytest.approx((100.0, 0.0, 0.0))
    assert convert_point((1, 0, 0), "canonical", "unreal") == pytest.approx((0.0, -100.0, 0.0))

    assert convert_point((0, 1, 0), "canonical", "3dsmax") == pytest.approx((0.0, 0.0, 100.0))
    assert convert_point((0, 0, 1), "canonical", "3dsmax") == pytest.approx((0.0, -100.0, 0.0))

    assert convert_point((0, 1, 0), "canonical", "zbrush") == pytest.approx((0.0, 1.0, 0.0))
    assert convert_point((0, 0, 1), "canonical", "zbrush") == pytest.approx((0.0, 0.0, 1.0))

    inv_ft = 1.0 / 0.3048
    assert convert_point((0, 1, 0), "canonical", "speedtree") == pytest.approx((0.0, 0.0, inv_ft))
    assert convert_point((0, 0, 1), "canonical", "speedtree") == pytest.approx((0.0, -inv_ft, 0.0))


def test_spatial_convention_interop_all_49_pairs() -> None:
    pt = (1.5, -2.25, 0.75)
    for src in ALL_SEVEN_DCCS:
        src_conv = get_profile(src).to_spatial_convention()
        for dst in ALL_SEVEN_DCCS:
            dst_conv = get_profile(dst).to_spatial_convention()
            plan = plan_spatial_conversion(src_conv, dst_conv, pt)
            expected = convert_point(pt, src, dst)
            assert plan["position_scale"] == pytest.approx(scale_factor(src, dst), rel=1e-12)
            assert tuple(plan["converted_sample_point"]) == pytest.approx(expected, abs=1e-9)
            expect_flip = get_profile(src).right_handed != get_profile(dst).right_handed
            assert plan["orientation_reversing"] is expect_flip


# ---------------------------------------------------------------------------
# 3. Canonical orbit camera equivalence across all 7 DCCs & UE Alembic yaw
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("azimuth_deg", "elevation_deg", "fov_deg"),
    [
        (38.0, 22.0, 45.0),
        (0.0, 0.0, 50.0),
        (-65.0, 35.0, 35.0),
        (145.0, -12.0, 60.0),
    ],
)
def test_canonical_orbit_camera_framing_equivalence_all_seven_dccs(
    azimuth_deg: float,
    elevation_deg: float,
    fov_deg: float,
) -> None:
    target = (0.0, 1.4, 0.0)
    probe_points_canonical = [
        target,
        (0.0, 2.4, 0.0),
        (0.8, 1.4, 0.2),
        (-0.6, 0.6, -0.4),
    ]
    ref_ndcs: list[tuple[float, float]] | None = None

    for name in ("canonical", *ALL_SEVEN_DCCS):
        cam = canonical_orbit_camera(
            name,
            target_m=target,
            distance_m=8.6,
            azimuth_deg=azimuth_deg,
            elevation_deg=elevation_deg,
            fov_deg=fov_deg,
        )
        assert cam["dcc"] == name
        assert len(cam["rotation_rad"]) == 3
        if name == "unreal":
            assert cam["rotation_order"] == "FRotator(roll,pitch,yaw)"
            assert {"roll_deg", "pitch_deg", "yaw_deg"} <= set(cam.keys())
        else:
            assert cam["rotation_order"] == "XYZ"

        right_n, up_n, fwd_n = _reconstruct_native_camera_basis(cam)
        tan_v = math.tan(math.radians(cam["fov_deg"]) * 0.5)
        tan_h = math.tan(math.radians(cam["horizontal_fov_deg"]) * 0.5)

        ndcs: list[tuple[float, float]] = []
        for p_c in probe_points_canonical:
            p_n = canonical_to_dcc(p_c, name)
            rel = _sub(p_n, cam["location"])
            depth = _dot(rel, fwd_n)
            assert depth > 0.0, f"{name}: probe behind camera"
            u = (_dot(rel, right_n) / depth) / tan_h
            v = (_dot(rel, up_n) / depth) / tan_v
            ndcs.append((u, v))

        assert ndcs[0] == pytest.approx((0.0, 0.0), abs=1e-6)
        if ref_ndcs is None:
            ref_ndcs = ndcs
        else:
            for (u0, v0), (u1, v1) in zip(ref_ndcs, ndcs):
                assert (u1, v1) == pytest.approx((u0, v0), abs=1e-6)


@pytest.mark.parametrize(
    ("az_deg", "expected_yaw"),
    [
        (38.0, -104.0),
        (0.0, -180.0),
        (45.0, -90.0),
        (90.0, 0.0),
        (22.5, -135.0),
    ],
)
def test_canonical_abc_actor_yaw_math(az_deg: float, expected_yaw: float) -> None:
    assert canonical_abc_actor_yaw(az_deg) == pytest.approx(expected_yaw)


def test_canonical_abc_actor_yaw_default_matches_38_deg() -> None:
    assert canonical_abc_actor_yaw() == -104.0


# ---------------------------------------------------------------------------
# 4. OpenPBR .dcc-exchange.json Manifest serde
# ---------------------------------------------------------------------------


def test_material_spec_defaults_and_roundtrip() -> None:
    mat = MaterialSpec(name="M_Default")
    restored = MaterialSpec.from_dict(mat.to_dict())
    assert restored == mat

    rich = MaterialSpec(
        name="M_Copper_Core",
        base_color=(0.86, 0.52, 0.24),
        metallic=0.95,
        roughness=0.22,
        coat_weight=0.35,
        emissive_color=(1.0, 0.45, 0.12),
        emissive_strength=1.8,
        wetness=0.25,
    )
    assert MaterialSpec.from_dict(rich.to_dict()) == rich


def test_exchange_manifest_serde_and_scale_for_target(tmp_path: Path) -> None:
    manifest = ExchangeManifest(
        source_dcc="bpy",  # alias normalizes to "blender"
        asset_path="mecha_core.fbx",
        frame_range=(1, 60),
        fps=24.0,
        materials=[
            MaterialSpec(
                name="M_Copper_Core",
                base_color=(0.86, 0.52, 0.24),
                metallic=0.95,
                roughness=0.22,
                coat_weight=0.35,
                emissive_color=(1.0, 0.45, 0.12),
                emissive_strength=1.8,
                wetness=0.1,
            ),
            MaterialSpec(
                name="M_Titanium_Ring",
                base_color=(0.18, 0.72, 0.88),
                metallic=0.85,
                roughness=0.28,
            ),
        ],
        metadata={"hero_target_m": [0.0, 1.4, 0.0]},
    )
    assert manifest.source_dcc == "blender"
    assert manifest.schema_version == EXCHANGE_SCHEMA_VERSION
    assert manifest.unit_scale_m == pytest.approx(1.0)
    assert manifest.scale_for_target("maya") == pytest.approx(100.0)
    assert manifest.scale_for_target("houdini") == pytest.approx(1.0)
    assert manifest.scale_for_target("unreal") == pytest.approx(100.0)
    assert manifest.scale_for_target("3dsmax") == pytest.approx(100.0)
    assert manifest.scale_for_target("zbrush") == pytest.approx(1.0)
    assert manifest.scale_for_target("speedtree") == pytest.approx(1.0 / 0.3048)

    out_path = manifest_path_for(tmp_path / "nested" / "mecha_core.fbx")
    assert out_path.name == "mecha_core.dcc-exchange.json"
    saved = save_manifest(manifest, out_path)
    assert saved == out_path
    assert out_path.is_file()

    loaded = load_manifest(out_path)
    assert loaded.to_dict() == manifest.to_dict()


def test_exchange_manifest_custom_unit_scale_override() -> None:
    # SpeedTree asset explicitly exported in meters instead of default feet
    manifest = ExchangeManifest(
        source_dcc="speedtree",
        asset_path="oak_hero.obj",
        unit_scale_m=1.0,
    )
    assert manifest.scale_for_target("blender") == pytest.approx(1.0)
    assert manifest.scale_for_target("unreal") == pytest.approx(100.0)


def test_load_manifest_rejects_non_object_json(tmp_path: Path) -> None:
    bad = tmp_path / "bad.dcc-exchange.json"
    bad.write_text("[1, 2, 3]\n", encoding="utf-8")
    with pytest.raises(ValueError, match="Invalid manifest JSON object"):
        load_manifest(bad)


# ---------------------------------------------------------------------------
# 5. Host-side 3D-to-screen BBox projection & UE realtime snippets
# ---------------------------------------------------------------------------


def test_host_snippets_valid_python_and_contract() -> None:
    snippets = [
        ("blender_default", blender_project_bbox_code()),
        ("blender_custom", blender_project_bbox_code(["MechaCore"], padding_px=20, window_rect=(0, 0, 1920, 1080))),
        ("maya_default", maya_project_bbox_code()),
        ("maya_custom", maya_project_bbox_code(["mecha_core_grp"], padding_px=8)),
        ("houdini_default", houdini_project_bbox_code()),
        ("houdini_custom", houdini_project_bbox_code(["/obj/mecha_rbd/OUT_SHATTER"], padding_px=16)),
        ("ue_default", ue_project_bbox_code()),
        ("ue_custom", ue_project_bbox_code(["MechaRBD"], window_rect=(0, 0, 1920, 1080), fov_deg=60.0)),
        ("ue_realtime_default", ue_ensure_realtime_code()),
        (
            "ue_realtime_custom",
            ue_ensure_realtime_code(disable_vsync=False, extra_cvars=["t.MaxFPS 60"]),
        ),
    ]
    for label, code in snippets:
        ast.parse(code, filename=f"<{label}>")
        assert "RESULT =" in code, f"{label} missing RESULT assignment"

    rt_default = ue_ensure_realtime_code()
    assert "bThrottleCPUWhenNotForeground" in rt_default
    assert "Slate.bAllowThrottling 0" in rt_default
    assert "r.VSyncEditor 0" in rt_default

    rt_vsync_kept = ue_ensure_realtime_code(disable_vsync=False, extra_cvars=["t.MaxFPS 60"])
    assert "r.VSyncEditor 0" not in rt_vsync_kept
    assert "t.MaxFPS 60" in rt_vsync_kept


# ---------------------------------------------------------------------------
# 6. Public lazy exports without eagerly loading native _core
# ---------------------------------------------------------------------------


def test_top_level_lazy_exports_match_subpackage() -> None:
    expected_exports = [
        "CANONICAL_PROFILE",
        "DCC_PROFILES",
        "EXCHANGE_SCHEMA_VERSION",
        "SUPPORTED_DCCS",
        "DccCoordinateProfile",
        "ExchangeManifest",
        "MaterialSpec",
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
    for symbol in expected_exports:
        assert symbol in exchange.__all__
        assert symbol in dcc_mcp_core.__all__
        assert getattr(dcc_mcp_core, symbol) is getattr(exchange, symbol)


def test_exchange_lazy_import_does_not_load_native_core() -> None:
    env = dict(os.environ)
    env["PYTHONPATH"] = str(Path(exchange.__file__).resolve().parents[2])
    code = (
        "import sys; import dcc_mcp_core; "
        "from dcc_mcp_core import canonical_orbit_camera, ExchangeManifest, blender_project_bbox_code; "
        "assert callable(canonical_orbit_camera); "
        "assert ExchangeManifest is not None; "
        "assert callable(blender_project_bbox_code); "
        "assert 'dcc_mcp_core._core' not in sys.modules"
    )
    completed = subprocess.run(
        [sys.executable, "-c", code],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert completed.returncode == 0, completed.stderr
