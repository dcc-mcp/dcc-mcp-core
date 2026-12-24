"""Tests for the bundled cross-DCC verification skill (issue #2261)."""

from __future__ import annotations

from contextlib import contextmanager
import importlib.util
import json
from pathlib import Path
import sys

import pytest

_SKILL_DIR = Path(__file__).parent.parent / "python" / "dcc_mcp_core" / "skills" / "verification"
_SCRIPTS = _SKILL_DIR / "scripts"


@contextmanager
def _script_import_context(script_path: Path):
    script_dir = str(script_path.resolve().parent)
    owns_path = script_dir not in sys.path
    if owns_path:
        sys.path.insert(0, script_dir)
    try:
        yield
    finally:
        if owns_path and script_dir in sys.path:
            sys.path.remove(script_dir)


def _load_script(name: str):
    script_path = _SCRIPTS / name
    spec = importlib.util.spec_from_file_location(
        "_verification_{}_under_test".format(name[: -len(".py")]), script_path
    )
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    with _script_import_context(script_path):
        spec.loader.exec_module(module)
    return module


def test_verification_skill_declares_expected_tools():
    from dcc_mcp_core import parse_skill_md

    meta = parse_skill_md(str(_SKILL_DIR))
    assert meta is not None
    assert meta.name == "verification"
    assert {tool.name for tool in meta.tools} == {
        "capture_review_views",
        "image_stats",
        "validate_scene_vs_spec",
        "validate_spec_strict",
        "review_capture",
        "make_comparison_sheet",
    }


def test_verification_skill_discoverable_and_loadable():
    from dcc_mcp_core import SkillCatalog
    from dcc_mcp_core import ToolRegistry

    registry = ToolRegistry()
    catalog = SkillCatalog(registry)
    catalog.discover(extra_paths=[str(_SKILL_DIR.parent)])

    names = [skill.name for skill in catalog.list_skills()]
    assert "verification" in names

    catalog.load_skill("verification")
    action_names = {action["name"] for action in registry.list_actions()}
    assert "verification__image_stats" in action_names
    assert "verification__validate_scene_vs_spec" in action_names
    assert "verification__validate_spec_strict" in action_names
    assert "verification__review_capture" in action_names
    assert "verification__capture_review_views" in action_names
    assert "verification__make_comparison_sheet" in action_names


def test_read_only_tools_are_limited_to_verification_reads():
    from dcc_mcp_core import parse_skill_md

    meta = parse_skill_md(str(_SKILL_DIR))
    assert meta is not None
    read_only = {tool.name for tool in meta.tools if tool.read_only}
    assert read_only == {
        "capture_review_views",
        "image_stats",
        "validate_scene_vs_spec",
        "validate_spec_strict",
        "review_capture",
    }


def test_comparison_sheet_declares_image_stats_readback():
    from dcc_mcp_core import parse_skill_md

    meta = parse_skill_md(str(_SKILL_DIR))
    assert meta is not None
    comparison = next(tool for tool in meta.tools if tool.name == "make_comparison_sheet")
    assert comparison.next_tools["on_success"] == ["verification__image_stats"]


def _write_checkerboard(path: Path, size: int = 8) -> None:
    """Write a non-blank, high-contrast PPM frame that passes hard image gates."""
    path.parent.mkdir(parents=True, exist_ok=True)
    pixels = bytearray()
    for y in range(size):
        for x in range(size):
            level = 240 if (x + y) % 2 == 0 else 15
            pixels.extend((level, level, level))
    path.write_bytes(b"P6\n%d %d\n255\n" % (size, size) + bytes(pixels))


def _write_ppm(path: Path, color, size: int = 8) -> None:
    r, g, b = color
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = b"P6\n%d %d\n255\n" % (size, size) + bytes([r, g, b] * (size * size))
    path.write_bytes(payload)


def test_image_stats_script_flags_white_frame(tmp_path):
    module = _load_script("image_stats.py")
    frame = tmp_path / "white.ppm"
    _write_ppm(frame, (255, 255, 255))

    result = module.main(input_path=str(frame))
    assert result["success"] is True
    assert result["context"]["stats"]["mean_luma"] == pytest.approx(1.0, abs=1e-6)
    assert result["context"]["flags"]["is_white"] is True
    assert result["context"]["flags"]["is_blank"] is True


def test_capture_review_views_emits_plan_and_validates(tmp_path):
    module = _load_script("capture_review_views.py")

    plan_result = module.main(resolution=[640, 480])
    assert plan_result["success"] is True
    assert [view["view"] for view in plan_result["context"]["plan"]] == ["front", "side", "top", "three_quarter"]
    assert plan_result["context"]["plan"][0]["resolution"] == [640, 480]

    good = [
        {"view": "front", "width": 640, "height": 480, "target": "active_viewport"},
        {"view": "side", "width": 640, "height": 480, "target": "active_viewport"},
        {"view": "top", "width": 640, "height": 480, "target": "active_viewport"},
        {"view": "three_quarter", "width": 640, "height": 480, "target": "active_viewport"},
    ]
    ok_result = module.main(resolution=[640, 480], captures=good)
    assert ok_result["context"]["passed"] is True
    assert ok_result["context"]["failures"] == []


def test_capture_review_views_fails_on_hidden_and_blank(tmp_path):
    module = _load_script("capture_review_views.py")

    bad = [
        {"view": "front", "width": 640, "height": 480, "target": "active_viewport", "hidden": True},
        {"view": "side", "width": 640, "height": 480, "target": "active_viewport", "is_blank": True},
        {"view": "top", "width": 640, "height": 480, "target": "active_viewport"},
        {"view": "three_quarter", "width": 640, "height": 480, "target": "active_viewport"},
    ]
    result = module.main(resolution=[640, 480], captures=bad)
    assert result["context"]["passed"] is False
    checks = {failure["view"]: failure["check"] for failure in result["context"]["failures"]}
    assert checks["front"] == "hidden"
    assert checks["side"] == "blank"


def test_validate_scene_vs_spec_script_reports_uv_gap(tmp_path):
    module = _load_script("validate_scene_vs_spec.py")

    scene = {
        "parts": ["body"],
        "meshes": [
            {"name": "body", "uv_sets": 0, "material": None, "is_non_manifold": False},
        ],
    }
    spec = {
        "checks": ["materials", "uv_coverage"],
        "min_uv_coverage": 1.0,
        "required_materials": ["mat"],
    }
    result = module.main(scene=scene, spec=spec)
    assert result["success"] is True
    assert result["context"]["result"]["passed"] is False
    assert result["context"]["result"]["status"] == "fail"
    assert {failure["check"] for failure in result["context"]["result"]["failures"]} == {"uv_coverage", "materials"}


def test_validate_scene_vs_spec_script_rejects_missing_scene(tmp_path):
    module = _load_script("validate_scene_vs_spec.py")
    result = module.main(spec={})
    assert result["success"] is False
    assert result["error"] == "invalid_input"


def test_validate_spec_strict_script_accepts_spec_path_and_reports_tool_errors(tmp_path):
    module = _load_script("validate_spec_strict.py")
    spec = {
        "checks": ["parts", "materials"],
        "required_parts": ["body", "rotor_main"],
        "proportions": {"length_m": 14.0, "width_m": 3.0},
        "materials": {"body": "mat_camo", "rotor_main": "mat_metal"},
    }
    spec_file = tmp_path / "spec.json"
    spec_file.write_text(json.dumps(spec), encoding="utf-8")
    result = module.main(spec_path=str(spec_file))
    assert result["success"] is True
    assert result["context"]["result"]["status"] == "pass"

    invalid_file = tmp_path / "invalid.json"
    invalid_file.write_text("{not json", encoding="utf-8")
    bad_json = module.main(spec_path=str(invalid_file))
    assert bad_json["success"] is False
    assert bad_json["error"] == "invalid_json"

    missing = module.main(spec_path=str(tmp_path / "missing.json"))
    assert missing["success"] is False
    assert missing["error"] == "missing_input"


def test_review_capture_script_uses_spec_path_and_scene_gate(tmp_path):
    module = _load_script("review_capture.py")
    frame = tmp_path / "checker.ppm"
    _write_checkerboard(frame)
    spec = {
        "checks": ["parts"],
        "required_parts": ["body", "rotor_main", "tail_boom"],
    }
    spec_file = tmp_path / "spec.json"
    spec_file.write_text(json.dumps(spec), encoding="utf-8")

    good_scene = {"parts": ["body", "rotor_main", "tail_boom"]}
    ok = module.main(input_path=str(frame), spec_path=str(spec_file), scene=good_scene, similarity=0.6)
    assert ok["success"] is True
    assert ok["context"]["result"]["status"] == "needs_review"
    assert ok["context"]["result"]["spec_passed"] is True
    assert ok["context"]["result"]["questions"]

    missing_part_scene = {"parts": ["body"]}
    rejected = module.main(input_path=str(frame), spec_path=str(spec_file), scene=missing_part_scene, similarity=0.6)
    assert rejected["success"] is True
    assert rejected["context"]["result"]["status"] == "hard_reject"
    assert rejected["context"]["result"]["spec_passed"] is False
    assert rejected["context"]["result"]["questions"] == []


def test_review_capture_script_reports_structured_tool_errors(tmp_path):
    module = _load_script("review_capture.py")
    frame = tmp_path / "checker.ppm"
    _write_checkerboard(frame)
    missing_input = module.main(input_path=str(tmp_path / "missing.ppm"), spec={"required_parts": ["body"]})
    assert missing_input["success"] is False
    assert missing_input["error"] == "missing_input"

    invalid_spec = tmp_path / "invalid.json"
    invalid_spec.write_text("[1, 2]", encoding="utf-8")
    bad_spec = module.main(input_path=str(frame), spec_path=str(invalid_spec))
    assert bad_spec["success"] is False
    assert bad_spec["error"] == "invalid_input"

    shallow = module.main(input_path=str(frame), spec={"parts": ["body"]})
    assert shallow["success"] is False
    assert shallow["error"] == "invalid_input"

    empty_parts = module.main(
        input_path=str(frame), spec={"checks": ["parts"], "required_parts": []}, scene={}, similarity=0.6
    )
    assert empty_parts["success"] is False
    assert empty_parts["error"] == "invalid_input"

    right_wing = module.main(
        input_path=str(frame),
        spec={"checks": ["parts"], "required_parts": ["body", "right_wing"]},
        scene={"parts": ["body", "right_wing"]},
        similarity=0.6,
    )
    assert right_wing["success"] is True
    assert right_wing["context"]["result"]["status"] == "needs_review"
    assert right_wing["context"]["result"]["questions"]

    for param in ("similarity", "similarity_threshold"):
        boolean_value = module.main(
            input_path=str(frame),
            spec={"checks": ["parts"], "required_parts": ["body"]},
            **{param: False},
        )
        assert boolean_value["success"] is False
        assert boolean_value["error"] == "invalid_input"


def test_verification_scripts_return_structured_error_for_unreadable_files(tmp_path, monkeypatch):
    strict = _load_script("validate_spec_strict.py")
    capture = _load_script("review_capture.py")
    frame = tmp_path / "checker.ppm"
    _write_checkerboard(frame)
    unreadable = tmp_path / "unreadable.json"
    unreadable.write_text("{}", encoding="utf-8")

    original_read_bytes = Path.read_bytes
    original_read_text = Path.read_text

    def deny_read(self, *args, **kwargs):
        if self == unreadable:
            raise PermissionError("Permission denied")
        if kwargs:
            return original_read_text(self, *args, **kwargs)
        return original_read_bytes(self, *args, **kwargs)

    monkeypatch.setattr(Path, "read_bytes", deny_read)
    monkeypatch.setattr(Path, "read_text", deny_read)

    for module, params in (
        (strict, {"spec_path": str(unreadable)}),
        (capture, {"input_path": str(frame), "spec_path": str(unreadable)}),
        (capture, {"input_path": str(unreadable), "spec": {"required_parts": ["body"]}}),
    ):
        result = module.main(**params)
        assert result["success"] is False
        assert result["error"] == "file_read_failed"


def test_review_capture_tools_yaml_allows_spec_path_only():
    from dcc_mcp_core import parse_skill_md

    meta = parse_skill_md(str(_SKILL_DIR))
    assert meta is not None
    review = next(tool for tool in meta.tools if tool.name == "review_capture")
    schema = json.loads(review.input_schema)
    assert schema["required"] == ["input_path"]
    assert "spec_path" in schema["properties"]


def test_model_spec_v2_schema_is_published_and_v1_is_immutable():
    schemas = _SKILL_DIR.parent.parent / "schemas"
    v1 = json.loads((schemas / "model-spec-v1.schema.json").read_text(encoding="utf-8"))
    v2 = json.loads((schemas / "model-spec-v2.schema.json").read_text(encoding="utf-8"))
    assert "proportions" not in v1["properties"]
    assert "materials" not in v1["properties"]
    assert v2["$id"] != v1["$id"]
    assert set(v2["properties"]) == set(v1["properties"]) | {"proportions", "materials"}


def test_make_comparison_sheet_builds_ffmpeg_command(tmp_path):
    module = _load_script("make_comparison_sheet.py")

    reference = tmp_path / "ref.ppm"
    render = tmp_path / "render.ppm"
    _write_ppm(reference, (255, 0, 0))
    _write_ppm(render, (0, 255, 0))
    output = tmp_path / "sheet.png"

    command = module._build_command([reference, render], output, "horizontal", False)
    assert command[0] == "ffmpeg"
    assert "-filter_complex" in command
    assert "hstack=inputs=2" in command
    assert command[-2:] == ["-n", str(output)]
