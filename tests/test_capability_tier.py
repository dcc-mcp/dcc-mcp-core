"""Unit tests for the tool-level capability tier contract."""

from __future__ import annotations

import json

import pytest

import dcc_mcp_core
from dcc_mcp_core.host import capability_tier as host_capability_tier
from dcc_mcp_core.host.capability_tier import CAPABILITY_TIER_ERROR_CODE
from dcc_mcp_core.host.capability_tier import CapabilityAssessment
from dcc_mcp_core.host.capability_tier import CapabilityTier
from dcc_mcp_core.host.capability_tier import HostContext
from dcc_mcp_core.host.capability_tier import ToolCapabilityRegistry
from dcc_mcp_core.host.capability_tier import ToolCapabilityRule
from dcc_mcp_core.host.capability_tier import build_host_limited_error
from dcc_mcp_core.host.capability_tier import parse_capability_tier
from dcc_mcp_core.result_envelope import ToolResultEnvelope


def _registry() -> ToolCapabilityRegistry:
    return ToolCapabilityRegistry(
        [
            ToolCapabilityRule(
                tool="create_mesh",
                tier=CapabilityTier.VERIFIED,
                host="blender",
                host_version="4.*",
                platform="windows",
            ),
            ToolCapabilityRule(
                tool="render_frame",
                tier=CapabilityTier.PARTIAL,
                host="blender",
                host_version="4.2",
                limitation="GPU preview only; headless render is unavailable.",
                alternative_tool="render_frame_cpu",
            ),
            ToolCapabilityRule(
                tool="bake_simulation",
                tier=CapabilityTier.HOST_LIMITED,
                host="blender",
                host_version="4.*",
                limitation="Host API does not expose solver state.",
                alternative_tool="bake_simulation_external",
            ),
            ToolCapabilityRule(
                tool="legacy_import",
                tier=CapabilityTier.VERIFIED,
                host="maya",
            ),
        ]
    )


def test_module_exposes_four_tiers_and_canonical_codes() -> None:
    assert {tier.value for tier in CapabilityTier} == {
        "verified",
        "partial",
        "host_limited",
        "untested",
    }
    assert CAPABILITY_TIER_ERROR_CODE == "host_limited"
    assert host_capability_tier.__all__


def test_all_four_tiers_are_deterministically_assessed() -> None:
    registry = _registry()
    ctx = HostContext("blender", "4.2", "windows")

    assert registry.assess("create_mesh", ctx).tier is CapabilityTier.VERIFIED
    assert registry.assess("render_frame", ctx).tier is CapabilityTier.PARTIAL
    assert registry.assess("bake_simulation", ctx).tier is CapabilityTier.HOST_LIMITED
    assert registry.assess("create_mesh", HostContext("maya", "2024", "linux")).tier is CapabilityTier.UNTESTED


@pytest.mark.parametrize(
    "value,expected",
    [
        (CapabilityTier.VERIFIED, CapabilityTier.VERIFIED),
        ("verified", CapabilityTier.VERIFIED),
        ("HOST-LIMITED", CapabilityTier.HOST_LIMITED),
        (" partial ", CapabilityTier.PARTIAL),
        ("untested", CapabilityTier.UNTESTED),
    ],
)
def test_parse_capability_tier_accepts_known_values(value: object, expected: CapabilityTier) -> None:
    assert parse_capability_tier(value) == expected  # type: ignore[arg-type]


@pytest.mark.parametrize("value", ["", "ok", "broken", "verified_extra", None, 42, object()])
def test_invalid_tier_values_are_rejected(value: object) -> None:
    with pytest.raises(ValueError, match="unknown capability tier"):
        parse_capability_tier(value)  # type: ignore[arg-type]

    with pytest.raises(ValueError, match="unknown capability tier"):
        ToolCapabilityRule(tool="some_tool", tier=value)  # type: ignore[arg-type]

    with pytest.raises(ValueError, match="unknown capability tier"):
        CapabilityAssessment(tool="some_tool", host="blender", tier=value)  # type: ignore[arg-type]


def test_unknown_tool_and_non_matching_rules_default_to_untested() -> None:
    registry = _registry()
    for tool in ("unknown_tool", "render_frame", "legacy_import"):
        result = registry.assess(tool, HostContext("houdini", "20.5", "linux"))
        assert result.tier is CapabilityTier.UNTESTED
        assert result.is_unverified
        assert result.limitation is None
        assert result.alternative_tool is None

    assert ToolCapabilityRegistry().grade("anything", "blender", "4.2").tier is CapabilityTier.UNTESTED


def test_exact_and_wildcard_host_version_match_boundaries() -> None:
    registry = _registry()

    assert registry.grade("create_mesh", "blender", "4.2", "windows").tier is CapabilityTier.VERIFIED
    assert registry.grade("create_mesh", "BLENDER", "4.3.1", "WINDOWS").tier is CapabilityTier.VERIFIED
    assert registry.grade("create_mesh", "blender", "5.0", "windows").tier is CapabilityTier.UNTESTED
    assert registry.grade("create_mesh", "blender", "4", "windows").tier is CapabilityTier.UNTESTED
    assert registry.grade("create_mesh", "blender", "4.2", "linux").tier is CapabilityTier.UNTESTED

    # Exact version "4.2" must not behave like "4.*".
    assert registry.grade("render_frame", "blender", "4.2").tier is CapabilityTier.PARTIAL
    assert registry.grade("render_frame", "blender", "4.2.1").tier is CapabilityTier.UNTESTED
    assert registry.grade("render_frame", "blender", "4.3").tier is CapabilityTier.UNTESTED

    # Blank / "*" version and platform patterns match any value.
    wildcard = ToolCapabilityRegistry([ToolCapabilityRule(tool="ping", tier=CapabilityTier.VERIFIED, host_version="*")])
    assert wildcard.grade("ping", "blender", "9.9", "darwin").tier is CapabilityTier.VERIFIED
    assert wildcard.grade("ping", "maya", "2025", "windows").tier is CapabilityTier.VERIFIED
    assert wildcard.grade("missing", "maya", "2025", "windows").tier is CapabilityTier.UNTESTED


def test_first_matching_rule_wins_and_declarations_are_machine_readable() -> None:
    registry = ToolCapabilityRegistry(
        [
            ToolCapabilityRule(tool="export", tier=CapabilityTier.VERIFIED, host="blender"),
            ToolCapabilityRule(
                tool="export", tier=CapabilityTier.PARTIAL, host="blender", host_version="4.2", limitation="Slow"
            ),
        ]
    )
    ctx = HostContext("blender", "4.2", "linux")
    assert registry.assess("export", ctx).tier is CapabilityTier.VERIFIED

    declarations = _registry().declarations(HostContext("blender", "4.2", "windows"))
    assert declarations["host"] == "blender"
    assert set(declarations["tools"]) == {"create_mesh", "render_frame", "bake_simulation"}
    assert declarations["tools"]["render_frame"]["tier"] == "partial"
    assert declarations["tools"]["render_frame"]["alternative_tool"] == "render_frame_cpu"
    json.dumps(declarations)


def test_host_limited_error_payload_is_stable_and_honest() -> None:
    payload = build_host_limited_error(
        "bake_simulation",
        "blender",
        limitation="Host API does not expose solver state.",
        alternative_tool="bake_simulation_external",
        host_version="4.2",
        platform="windows",
    )
    assert payload["success"] is False
    assert payload["error"] == CAPABILITY_TIER_ERROR_CODE == "host_limited"
    assert "bake_simulation" in payload["message"]
    assert payload["context"]["capability_tier"] == "host_limited"
    assert payload["context"]["tool"] == "bake_simulation"
    assert payload["context"]["host"] == "blender"
    assert payload["context"]["host_version"] == "4.2"
    assert payload["context"]["platform"] == "windows"
    assert payload["context"]["limitation"] == "Host API does not expose solver state."
    assert payload["context"]["alternative_tool"] == "bake_simulation_external"
    assert "bake_simulation_external" in payload["prompt"]
    json.dumps(payload)

    # No alternative tool is legal; default explanation must still be honest.
    minimal = build_host_limited_error("solve", "maya")
    assert minimal["success"] is False
    assert minimal["error"] == "host_limited"
    assert minimal["context"]["limitation"]
    assert "alternative_tool" not in minimal["context"]
    assert "prompt" in minimal


def test_assessment_error_payload_delegates_to_canonical_helper() -> None:
    assessment = _registry().grade("bake_simulation", "blender", "4.2", "windows")
    assert assessment.tier is CapabilityTier.HOST_LIMITED
    payload = assessment.error_payload(message="Baking is unavailable in this Blender build.")
    assert payload == build_host_limited_error(
        "bake_simulation",
        "blender",
        limitation="Host API does not expose solver state.",
        alternative_tool="bake_simulation_external",
        host_version="4.2",
        platform="windows",
        message="Baking is unavailable in this Blender build.",
    )
    assert payload["message"] == "Baking is unavailable in this Blender build."
    assert assessment.to_dict()["tier"] == "host_limited"


def test_invalid_rule_and_context_inputs_are_rejected() -> None:
    with pytest.raises(ValueError, match="non-empty"):
        ToolCapabilityRule(tool="", tier=CapabilityTier.VERIFIED)
    with pytest.raises(ValueError, match="limitation"):
        ToolCapabilityRule(tool="render", tier=CapabilityTier.PARTIAL)
    with pytest.raises(ValueError, match="limitation"):
        ToolCapabilityRule(tool="bake", tier=CapabilityTier.HOST_LIMITED, host="blender")
    with pytest.raises(ValueError, match="must declare a specific host"):
        ToolCapabilityRule(tool="bake", tier=CapabilityTier.HOST_LIMITED, limitation="No API")
    with pytest.raises(TypeError):
        ToolCapabilityRule(tool="render", tier=CapabilityTier.PARTIAL, limitation=123)  # type: ignore[arg-type]

    with pytest.raises(ValueError, match="non-empty"):
        HostContext("")
    with pytest.raises(TypeError):
        HostContext("blender", version=42)  # type: ignore[arg-type]
    with pytest.raises(ValueError, match="non-empty"):
        _registry().assess(" ", HostContext("blender"))
    with pytest.raises(TypeError):
        _registry().assess("create_mesh", "blender")  # type: ignore[arg-type]
    with pytest.raises(ValueError, match="non-empty"):
        build_host_limited_error("", "blender")


@pytest.mark.parametrize("tier", [CapabilityTier.VERIFIED, CapabilityTier.PARTIAL, CapabilityTier.UNTESTED])
def test_error_payload_rejects_non_host_limited_assessments(tier: CapabilityTier) -> None:
    assessment = CapabilityAssessment(tool="render", host="blender", tier=tier)
    with pytest.raises(ValueError, match="only valid for host_limited"):
        assessment.error_payload()


def test_whitespace_only_fields_and_tool_normalization() -> None:
    with pytest.raises(ValueError, match="limitation"):
        ToolCapabilityRule(tool="render", tier=CapabilityTier.PARTIAL, limitation="   ")
    with pytest.raises(ValueError, match="limitation"):
        ToolCapabilityRule(tool="bake", tier=CapabilityTier.HOST_LIMITED, host="blender", limitation="  \t ")
    with pytest.raises(ValueError, match="specific host"):
        ToolCapabilityRule(tool="bake", tier=CapabilityTier.HOST_LIMITED, host="*", limitation="No API")
    with pytest.raises(ValueError, match="non-empty"):
        ToolCapabilityRule(tool="   ", tier=CapabilityTier.VERIFIED)

    rule = ToolCapabilityRule(tool=" render ", tier=CapabilityTier.VERIFIED, host=" Blender ", host_version=" 4.2 ")
    assert rule.tool == "render"
    assert rule.matches("render", HostContext("blender", "4.2"))
    assert rule.matches(" render ", HostContext("blender", "4.2"))
    assert not rule.matches("other", HostContext("blender", "4.2"))

    assert HostContext(" blender ", " 4.2 ", " windows ").normalized_host == "blender"
    assert _registry().grade(" create_mesh ", " blender ", " 4.2 ", " windows ").tool == "create_mesh"

    payload = build_host_limited_error(
        " bake ",
        " blender ",
        limitation="   ",
        alternative_tool="  ",
        message="  ",
    )
    assert payload["context"]["tool"] == "bake"
    assert payload["context"]["host"] == "blender"
    assert (
        payload["context"]["limitation"] == "This tool is not available on this host because of host API limitations."
    )
    assert "alternative_tool" not in payload["context"]
    assert "prompt" in payload
    assert payload["message"].startswith("bake is host_limited on blender:")


def test_top_level_lazy_exports_and_envelope_compatibility() -> None:
    for name in host_capability_tier.__all__:
        assert getattr(dcc_mcp_core, name) is getattr(host_capability_tier, name)
        assert name in dcc_mcp_core.__all__

    payload = _registry().grade("bake_simulation", "blender", "4.2", "windows").error_payload()
    envelope = ToolResultEnvelope.from_dict(payload, strict=True)
    assert envelope.success is False
    assert envelope.error == CAPABILITY_TIER_ERROR_CODE
    assert envelope.context["capability_tier"] == "host_limited"
    assert envelope.context["alternative_tool"] == "bake_simulation_external"
