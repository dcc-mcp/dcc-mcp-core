"""Regression tests for the strict modeling spec gate and prompt converter (#2263)."""

from __future__ import annotations

import pytest

from dcc_mcp_core import SPEC_GATE_SCHEMA_VERSION
from dcc_mcp_core import convert_freeform_prompt
from dcc_mcp_core import validate_spec_strict

GOOD_SPEC = {
    "checks": ["parts", "materials", "uv_coverage"],
    "required_parts": ["body", "rotor_main", "tail_boom"],
    "min_uv_coverage": 0.9,
    "proportions": {"length_m": 14.0, "rotor_diameter_m": 11.0},
    "materials": {"body": "mat_camo", "rotor_main": "mat_metal", "tail_boom": "mat_camo"},
}


def _replace(**overrides):
    spec = dict(GOOD_SPEC)
    spec.update(overrides)
    return spec


def test_strict_gate_accepts_a_complete_spec() -> None:
    result = validate_spec_strict(GOOD_SPEC)
    assert result.status == "pass"
    assert result.passed is True
    assert result.failures == ()
    assert result.to_dict()["schema_version"] == SPEC_GATE_SCHEMA_VERSION
    assert result.to_dict() == validate_spec_strict(GOOD_SPEC).to_dict()


@pytest.mark.parametrize(
    "bad_spec,expected_failure",
    [
        (_replace(proportions=None), "spec.proportions is required"),
        (_replace(proportions={"length_m": 14.0}), "at least 2 positive measures"),
        (_replace(proportions={"length_m": 0.0, "width_m": 3.0}), "must be positive"),
        (_replace(proportions={"length_m": float("nan"), "width_m": 3.0}), "must be a finite number"),
        (_replace(proportions={"length_m": float("inf"), "width_m": 3.0}), "must be a finite number"),
        (_replace(proportions={"length_m": float("-inf"), "width_m": 3.0}), "must be a finite number"),
        (_replace(proportions={"length_m": 10**400, "width_m": 3.0}), "must be a finite number"),
        (_replace(materials=None), "spec.materials is required"),
        (_replace(materials={"body": "mat_camo", "rotor_main": "mat_metal"}), "spec.materials.tail_boom"),
        (_replace(required_parts=["body"]), "at least 2 named parts"),
        (_replace(required_parts=["x", "y"]), "descriptive part names"),
        (_replace(required_parts=["body", "body", "tail_boom"]), "duplicate names"),
    ],
)
def test_shallow_specs_fail_closed(bad_spec, expected_failure: str) -> None:
    result = validate_spec_strict(bad_spec)
    assert result.status == "fail"
    assert result.passed is False
    assert any(expected_failure in failure for failure in result.failures), result.failures
    checks = {check["name"]: check["passed"] for check in result.checks}
    assert checks["spec_schema"] is True
    assert checks["parts_detail"] == (
        expected_failure not in ("at least 2 named parts", "descriptive part names", "duplicate names")
    )


def test_malformed_spec_is_unknown_not_pass() -> None:
    result = validate_spec_strict({"checks": [], "required_part": ["body"]})
    assert result.status == "unknown"
    assert result.passed is False
    assert result.to_dict()["checks"][0]["name"] == "spec_schema"


def test_freeform_prompt_conversion_marks_unresolved_fields() -> None:
    candidate = convert_freeform_prompt(
        "Model an Apache-style attack helicopter with a fuselage, main rotor and tail boom, "
        "14 m long and 3 m wide, metal and camo materials"
    )
    assert candidate["subject"] == "apache-style attack helicopter"
    assert candidate["parts"] == ["fuselage", "main_rotor", "tail_boom"]
    assert candidate["proportions"]["measure_1_m"] == 14.0
    assert candidate["proportions"]["measure_2_m"] == 3.0
    assert set(candidate["unresolved"]) == {"proportions", "materials", "checks"}
    assert candidate["strict_gate_passed"] is False
    assert candidate == convert_freeform_prompt(candidate["prompt"])


def test_freeform_prompt_without_parts_marks_parts_unresolved() -> None:
    candidate = convert_freeform_prompt("Model a helicopter")
    assert "parts" in candidate["unresolved"]
    assert candidate["parts"] == []
    with pytest.raises(ValueError, match="non-empty"):
        convert_freeform_prompt("")


def test_part_name_trimming_is_linear_on_long_punctuation_runs() -> None:
    candidate = convert_freeform_prompt("Model a vehicle with - " + "-" * 20000 + "tail" + " -")
    assert candidate["parts"] == ["tail"]
