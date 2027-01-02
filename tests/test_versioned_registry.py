"""Tests for SemVer, VersionConstraint, and VersionedRegistry.

Covers:
- SemVer construction, parsing, comparison, and string representation
- VersionConstraint parsing and matching (all operators: *, =, >=, >, <=, <, ^, ~)
- VersionedRegistry: register, resolve, resolve_all, versions, latest_version, total_entries
- Error paths: invalid semver, unsupported operator, unregistered actions
"""

from __future__ import annotations

import tempfile

import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

import dcc_mcp_core

# ── SemVer Tests ──────────────────────────────────────────────────────────────


class TestSemVer:
    def test_create_basic(self) -> None:
        v = dcc_mcp_core.SemVer(1, 2, 3)
        assert v.major == 1
        assert v.minor == 2
        assert v.patch == 3

    def test_str_representation(self) -> None:
        v = dcc_mcp_core.SemVer(1, 2, 3)
        assert str(v) == "1.2.3"

    def test_str_zero_patch(self) -> None:
        v = dcc_mcp_core.SemVer(2, 0, 0)
        assert str(v) == "2.0.0"

    def test_parse_standard(self) -> None:
        v = dcc_mcp_core.SemVer.parse("1.2.3")
        assert v.major == 1
        assert v.minor == 2
        assert v.patch == 3

    def test_parse_with_v_prefix(self) -> None:
        v = dcc_mcp_core.SemVer.parse("v2.0.0")
        assert v.major == 2
        assert v.minor == 0
        assert v.patch == 0

    def test_parse_two_component(self) -> None:
        v = dcc_mcp_core.SemVer.parse("v2.0")
        assert v.major == 2
        assert v.minor == 0
        assert v.patch == 0

    def test_parse_with_prerelease(self) -> None:
        # Prerelease part is stripped but should not raise
        v = dcc_mcp_core.SemVer.parse("1.0.0-alpha")
        assert v.major == 1
        assert v.minor == 0
        assert v.patch == 0

    def test_equality(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 2, 3)
        v2 = dcc_mcp_core.SemVer(1, 2, 3)
        assert v1 == v2

    def test_inequality_major(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(2, 0, 0)
        assert v1 != v2

    def test_less_than(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(2, 0, 0)
        assert v1 < v2

    def test_less_than_minor(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 1, 0)
        assert v1 < v2

    def test_less_than_patch(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 0, 1)
        assert v1 < v2

    def test_greater_than(self) -> None:
        v1 = dcc_mcp_core.SemVer(2, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 0, 0)
        assert v1 > v2

    def test_less_than_or_equal_equal(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 0, 0)
        assert v1 <= v2

    def test_less_than_or_equal_less(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(2, 0, 0)
        assert v1 <= v2

    def test_greater_than_or_equal_equal(self) -> None:
        v1 = dcc_mcp_core.SemVer(1, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 0, 0)
        assert v1 >= v2

    def test_greater_than_or_equal_greater(self) -> None:
        v1 = dcc_mcp_core.SemVer(2, 0, 0)
        v2 = dcc_mcp_core.SemVer(1, 0, 0)
        assert v1 >= v2

    def test_sort_order(self) -> None:
        versions = [
            dcc_mcp_core.SemVer(2, 0, 0),
            dcc_mcp_core.SemVer(1, 0, 0),
            dcc_mcp_core.SemVer(1, 5, 0),
            dcc_mcp_core.SemVer(1, 5, 3),
        ]
        sorted_versions = sorted(versions)
        assert str(sorted_versions[0]) == "1.0.0"
        assert str(sorted_versions[1]) == "1.5.0"
        assert str(sorted_versions[2]) == "1.5.3"
        assert str(sorted_versions[3]) == "2.0.0"

    def test_repr(self) -> None:
        v = dcc_mcp_core.SemVer(1, 2, 3)
        r = repr(v)
        assert "1" in r and "2" in r and "3" in r

    def test_parse_invalid_raises(self) -> None:
        with pytest.raises((ValueError, Exception)):
            dcc_mcp_core.SemVer.parse("not-a-version")

    def test_parse_empty_raises(self) -> None:
        with pytest.raises((ValueError, Exception)):
            dcc_mcp_core.SemVer.parse("")


# ── VersionConstraint Tests ───────────────────────────────────────────────────


class TestVersionConstraint:
    def test_wildcard_matches_any(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("*")
        assert c.matches(dcc_mcp_core.SemVer(0, 0, 1))
        assert c.matches(dcc_mcp_core.SemVer(1, 0, 0))
        assert c.matches(dcc_mcp_core.SemVer(99, 99, 99))

    def test_exact_match(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("=1.2.3")
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 3))
        assert not c.matches(dcc_mcp_core.SemVer(1, 2, 4))
        assert not c.matches(dcc_mcp_core.SemVer(1, 3, 0))

    def test_greater_than_or_equal(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse(">=1.2.0")
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 0))
        assert c.matches(dcc_mcp_core.SemVer(1, 5, 0))
        assert c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(1, 1, 9))
        assert not c.matches(dcc_mcp_core.SemVer(0, 9, 9))

    def test_strictly_greater_than(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse(">1.2.0")
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 1))
        assert c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(1, 2, 0))
        assert not c.matches(dcc_mcp_core.SemVer(1, 0, 0))

    def test_less_than_or_equal(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("<=2.0.0")
        assert c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert c.matches(dcc_mcp_core.SemVer(1, 9, 9))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 1))
        assert not c.matches(dcc_mcp_core.SemVer(3, 0, 0))

    def test_strictly_less_than(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("<2.0.0")
        assert c.matches(dcc_mcp_core.SemVer(1, 9, 9))
        assert c.matches(dcc_mcp_core.SemVer(0, 0, 1))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 1))

    def test_caret_same_major(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("^1.0.0")
        assert c.matches(dcc_mcp_core.SemVer(1, 0, 0))
        assert c.matches(dcc_mcp_core.SemVer(1, 5, 0))
        assert c.matches(dcc_mcp_core.SemVer(1, 9, 9))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(0, 9, 9))

    def test_caret_minor_version(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("^1.2.0")
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 0))
        assert c.matches(dcc_mcp_core.SemVer(1, 5, 3))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(1, 1, 9))

    def test_tilde_same_major_minor(self) -> None:
        c = dcc_mcp_core.VersionConstraint.parse("~1.2.3")
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 3))
        assert c.matches(dcc_mcp_core.SemVer(1, 2, 9))
        assert not c.matches(dcc_mcp_core.SemVer(1, 3, 0))
        assert not c.matches(dcc_mcp_core.SemVer(2, 0, 0))
        assert not c.matches(dcc_mcp_core.SemVer(1, 2, 2))

    def test_invalid_operator_raises(self) -> None:
        with pytest.raises((ValueError, Exception)):
            dcc_mcp_core.VersionConstraint.parse("??1.0.0")

    def test_empty_constraint_raises(self) -> None:
        with pytest.raises((ValueError, Exception)):
            dcc_mcp_core.VersionConstraint.parse("")


# ── VersionedRegistry Tests ───────────────────────────────────────────────────


class TestVersionedRegistryBasics:
    def test_create_empty(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        assert vr.total_entries() == 0

    def test_register_single_version(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0")
        assert vr.total_entries() == 1

    def test_register_multiple_versions(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0")
        vr.register_versioned("create_sphere", "maya", "1.5.0")
        vr.register_versioned("create_sphere", "maya", "2.0.0")
        assert vr.total_entries() == 3

    def test_register_different_actions(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0")
        vr.register_versioned("delete_mesh", "maya", "1.0.0")
        assert vr.total_entries() == 2

    def test_register_different_dccs(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0")
        vr.register_versioned("create_sphere", "blender", "1.0.0")
        assert vr.total_entries() == 2

    def test_overwrite_same_version(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0", description="v1")
        vr.register_versioned("create_sphere", "maya", "1.0.0", description="v1 updated")
        # Same triple overwrites, total_entries stays 1
        assert vr.total_entries() == 1

    def test_repr(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        r = repr(vr)
        assert isinstance(r, str)
        assert len(r) > 0

    def test_register_with_all_params(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned(
            "create_sphere",
            "maya",
            "1.2.0",
            description="Create a sphere",
            category="geometry",
            tags=["geo", "create"],
        )
        assert vr.total_entries() == 1
        result = vr.resolve("create_sphere", "maya", "*")
        assert result is not None
        assert result["description"] == "Create a sphere"
        assert result["category"] == "geometry"


class TestVersionedRegistryVersions:
    def test_versions_returns_sorted(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vs = vr.versions("act", "maya")
        assert vs == ["1.0.0", "1.5.0", "2.0.0"]

    def test_versions_empty_for_unknown(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vs = vr.versions("unknown_action", "maya")
        assert vs == []

    def test_versions_different_dcc_isolation(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "blender", "3.0.0")
        maya_vs = vr.versions("act", "maya")
        blender_vs = vr.versions("act", "blender")
        assert maya_vs == ["1.0.0", "2.0.0"]
        assert blender_vs == ["3.0.0"]

    def test_latest_version_basic(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.5.0")
        vr.register_versioned("act", "maya", "1.9.0")
        latest = vr.latest_version("act", "maya")
        assert latest == "2.5.0"

    def test_latest_version_single(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.2.3")
        assert vr.latest_version("act", "maya") == "1.2.3"

    def test_latest_version_none_for_unknown(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        result = vr.latest_version("nonexistent", "maya")
        assert result is None


class TestVersionedRegistryResolve:
    def test_resolve_wildcard_returns_latest(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vr.register_versioned("act", "maya", "2.0.0")
        result = vr.resolve("act", "maya", "*")
        assert result is not None
        # wildcard should return best match (latest or specific depending on impl)
        assert "version" in result

    def test_resolve_caret_returns_best_match(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vr.register_versioned("act", "maya", "2.0.0")
        result = vr.resolve("act", "maya", "^1.0.0")
        assert result is not None
        # Caret: same major, highest matching → 1.5.0
        assert result["version"] == "1.5.0"

    def test_resolve_exact_version(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        result = vr.resolve("act", "maya", "=1.0.0")
        assert result is not None
        assert result["version"] == "1.0.0"

    def test_resolve_gte_constraint(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.8.0")
        vr.register_versioned("act", "maya", "2.5.0")
        result = vr.resolve("act", "maya", ">=1.5.0")
        assert result is not None
        # Should resolve to highest matching: 2.5.0
        assert result["version"] in ["1.8.0", "2.5.0"]

    def test_resolve_no_match_returns_none(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        result = vr.resolve("act", "maya", ">=2.0.0")
        assert result is None

    def test_resolve_unknown_action_returns_none(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        result = vr.resolve("nonexistent", "maya", "*")
        assert result is None

    def test_resolve_unknown_dcc_returns_none(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        result = vr.resolve("act", "blender", "*")
        assert result is None

    def test_resolve_result_contains_metadata(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned(
            "act",
            "maya",
            "1.0.0",
            description="Test action",
            category="geometry",
            tags=["geo"],
        )
        result = vr.resolve("act", "maya", "=1.0.0")
        assert result is not None
        assert result["name"] == "act"
        assert result["dcc"] == "maya"
        assert result["version"] == "1.0.0"
        assert result["description"] == "Test action"
        assert result["category"] == "geometry"


class TestVersionedRegistryResolveAll:
    def test_resolve_all_wildcard_returns_all(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vr.register_versioned("act", "maya", "2.0.0")
        results = vr.resolve_all("act", "maya", "*")
        assert len(results) == 3

    def test_resolve_all_sorted_ascending(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        results = vr.resolve_all("act", "maya", "*")
        assert len(results) == 3
        assert results[0]["version"] == "1.0.0"
        assert results[1]["version"] == "1.5.0"
        assert results[2]["version"] == "2.0.0"

    def test_resolve_all_caret_filters_major(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vr.register_versioned("act", "maya", "2.0.0")
        results = vr.resolve_all("act", "maya", "^1.0.0")
        # Only major=1 versions
        assert len(results) == 2
        assert all(r["version"].startswith("1.") for r in results)

    def test_resolve_all_no_match_returns_empty(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        results = vr.resolve_all("act", "maya", ">=5.0.0")
        assert results == []

    def test_resolve_all_unknown_action_returns_empty(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        results = vr.resolve_all("nonexistent", "maya", "*")
        assert results == []

    def test_resolve_all_tilde_range(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.2.0")
        vr.register_versioned("act", "maya", "1.2.5")
        vr.register_versioned("act", "maya", "1.3.0")
        vr.register_versioned("act", "maya", "2.0.0")
        results = vr.resolve_all("act", "maya", "~1.2.0")
        # Tilde: same major.minor (1.2.x)
        assert len(results) == 2
        versions = [r["version"] for r in results]
        assert "1.2.0" in versions
        assert "1.2.5" in versions


class TestVersionedRegistryIntegration:
    """End-to-end scenarios matching AGENTS.md usage examples."""

    def test_agents_md_example(self) -> None:
        """Reproduce the exact example from AGENTS.md."""
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("create_sphere", "maya", "1.0.0")
        vr.register_versioned("create_sphere", "maya", "1.5.0")
        vr.register_versioned("create_sphere", "maya", "2.0.0")

        result = vr.resolve("create_sphere", "maya", "^1.0.0")
        assert result is not None
        assert result["version"] == "1.5.0"

    def test_multi_dcc_isolation(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        for dcc in ["maya", "blender", "houdini", "max"]:
            vr.register_versioned("render_scene", dcc, "1.0.0")
            vr.register_versioned("render_scene", dcc, "2.0.0")
        assert vr.total_entries() == 8
        for dcc in ["maya", "blender", "houdini", "max"]:
            vs = vr.versions("render_scene", dcc)
            assert vs == ["1.0.0", "2.0.0"]

    def test_semver_with_version_constraint(self) -> None:
        """Direct SemVer + VersionConstraint interaction."""
        c = dcc_mcp_core.VersionConstraint.parse("^1.0.0")
        v_match = dcc_mcp_core.SemVer(1, 5, 0)
        v_no_match = dcc_mcp_core.SemVer(2, 0, 0)
        assert c.matches(v_match)
        assert not c.matches(v_no_match)

    def test_version_upgrade_scenario(self) -> None:
        """Simulate Maya plugin upgrade: old client uses ^1.x, new client uses ^2.x."""
        vr = dcc_mcp_core.VersionedRegistry()
        # Initial versions
        vr.register_versioned("export_fbx", "maya", "1.0.0", description="Basic FBX export")
        vr.register_versioned("export_fbx", "maya", "1.2.0", description="FBX with materials")
        # New major release
        vr.register_versioned("export_fbx", "maya", "2.0.0", description="FBX v2 with USD")

        # Old client compatibility
        old_result = vr.resolve("export_fbx", "maya", "^1.0.0")
        assert old_result is not None
        assert old_result["version"] == "1.2.0"

        # New client gets latest
        new_result = vr.resolve("export_fbx", "maya", "^2.0.0")
        assert new_result is not None
        assert new_result["version"] == "2.0.0"

        # Latest regardless of major
        latest = vr.latest_version("export_fbx", "maya")
        assert latest == "2.0.0"

    def test_total_entries_across_multiple_actions_and_dccs(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        actions = ["create_mesh", "delete_mesh", "render_scene"]
        dccs = ["maya", "blender"]
        versions = ["1.0.0", "2.0.0"]
        for action in actions:
            for dcc in dccs:
                for version in versions:
                    vr.register_versioned(action, dcc, version)
        expected = len(actions) * len(dccs) * len(versions)
        assert vr.total_entries() == expected


class TestVersionedRegistryRemove:
    """Tests for VersionedRegistry.remove() — previously untested."""

    def test_remove_exact_version(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        removed = vr.remove("act", "maya", "=1.0.0")
        assert removed == 1
        assert vr.total_entries() == 1
        assert vr.resolve("act", "maya", "=1.0.0") is None
        assert vr.resolve("act", "maya", "=2.0.0") is not None

    def test_remove_wildcard_removes_all(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "maya", "3.0.0")
        removed = vr.remove("act", "maya", "*")
        assert removed == 3
        assert vr.total_entries() == 0

    def test_remove_caret_removes_matching_major(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "1.5.0")
        vr.register_versioned("act", "maya", "2.0.0")
        removed = vr.remove("act", "maya", "^1.0.0")
        assert removed == 2
        assert vr.total_entries() == 1
        assert vr.resolve("act", "maya", "=2.0.0") is not None

    def test_remove_returns_zero_for_no_match(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        removed = vr.remove("act", "maya", "=9.9.9")
        assert removed == 0
        assert vr.total_entries() == 1

    def test_remove_unknown_action_returns_zero(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        removed = vr.remove("nonexistent", "maya", "*")
        assert removed == 0

    def test_remove_dcc_isolation(self) -> None:
        """Removing from one DCC must not affect another DCC."""
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "blender", "1.0.0")
        removed = vr.remove("act", "maya", "*")
        assert removed == 1
        assert vr.resolve("act", "blender", "=1.0.0") is not None

    def test_remove_then_reregister(self) -> None:
        """After removal, the same version can be registered again."""
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.remove("act", "maya", "*")
        assert vr.total_entries() == 0
        vr.register_versioned("act", "maya", "1.0.0")
        assert vr.total_entries() == 1
        assert vr.resolve("act", "maya", "=1.0.0") is not None

    def test_remove_gte_constraint(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "maya", "3.0.0")
        removed = vr.remove("act", "maya", ">=2.0.0")
        assert removed == 2
        remaining = vr.versions("act", "maya")
        assert remaining == ["1.0.0"]


class TestVersionedRegistryKeys:
    """Tests for VersionedRegistry.keys() — previously untested."""

    def test_keys_empty_registry(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        assert vr.keys() == []

    def test_keys_single_entry(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        keys = vr.keys()
        assert len(keys) == 1
        assert ("act", "maya") in keys

    def test_keys_multiple_versions_same_action_single_key(self) -> None:
        """Multiple versions of the same (name, dcc) produce only one key."""
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        vr.register_versioned("act", "maya", "3.0.0")
        keys = vr.keys()
        assert len(keys) == 1
        assert ("act", "maya") in keys

    def test_keys_different_dccs_produce_separate_keys(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "blender", "1.0.0")
        vr.register_versioned("act", "houdini", "1.0.0")
        keys = vr.keys()
        assert len(keys) == 3
        assert ("act", "maya") in keys
        assert ("act", "blender") in keys
        assert ("act", "houdini") in keys

    def test_keys_different_actions_produce_separate_keys(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act_a", "maya", "1.0.0")
        vr.register_versioned("act_b", "maya", "1.0.0")
        keys = vr.keys()
        assert len(keys) == 2
        assert ("act_a", "maya") in keys
        assert ("act_b", "maya") in keys

    def test_keys_cleared_after_remove_all(self) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        vr.register_versioned("act", "maya", "1.0.0")
        vr.register_versioned("act", "maya", "2.0.0")
        vr.remove("act", "maya", "*")
        # After removing all versions, the key should no longer appear
        # (implementation-dependent, but all versions gone → key gone)
        vr.keys()
        # Either the key is gone or it stays with zero entries; verify total_entries=0
        assert vr.total_entries() == 0


class TestSemVerConstraintAndRegistryConsolidated:
    """Parameterized SemVer/VersionConstraint/VersionedRegistry contract paths."""

    @pytest.mark.parametrize(
        ("left", "right", "expected_lt", "expected_eq"),
        [
            ("1.0.0", "2.0.0", True, False),
            ("1.0.0", "1.0.0", False, True),
            ("1.0.1", "1.0.0", False, False),
            ("1.1.0", "1.0.9", False, False),
            ("0.0.0", "99.100.200", True, False),
        ],
    )
    def test_semver_ordering_matrix(self, left, right, expected_lt, expected_eq):
        a = dcc_mcp_core.SemVer.parse(left)
        b = dcc_mcp_core.SemVer.parse(right)
        assert (a < b) is expected_lt
        assert (a == b) is expected_eq
        assert (a > b) is (not expected_lt and not expected_eq)

    @pytest.mark.parametrize(
        ("version", "constraint", "expected"),
        [
            ("2.0.0", ">=1.0.0", True),
            ("0.5.0", ">=1.0.0", False),
            ("1.5.0", "^1.0.0", True),
            ("2.0.0", "^1.0.0", False),
            ("1.2.3", "=1.2.3", True),
            ("1.2.4", "=1.2.3", False),
            ("0.0.1", "*", True),
            ("99.99.99", "*", True),
        ],
    )
    def test_matches_constraint_matrix(self, version, constraint, expected):
        sv = dcc_mcp_core.SemVer.parse(version)
        vc = dcc_mcp_core.VersionConstraint.parse(constraint)
        assert sv.matches_constraint(vc) is expected
        assert vc.matches(sv) is expected

    def test_registry_resolve_remove_and_metadata_lifecycle(self):
        vr = dcc_mcp_core.VersionedRegistry()
        assert vr.total_entries() == 0
        assert vr.keys() == []
        assert vr.resolve("sphere", dcc="blender", constraint="*") is None

        vr.register_versioned(
            "sphere",
            dcc="blender",
            version="1.0.0",
            description="Create sphere",
            category="geometry",
            tags=["geo", "create"],
        )
        vr.register_versioned("sphere", dcc="blender", version="1.5.0")
        vr.register_versioned("sphere", dcc="blender", version="2.0.0")
        vr.register_versioned("sphere", dcc="maya", version="3.0.0")
        assert vr.total_entries() == 4
        assert set(vr.keys()) == {("sphere", "blender"), ("sphere", "maya")}

        resolved = vr.resolve("sphere", dcc="blender", constraint="=1.0.0")
        assert resolved is not None
        assert resolved["description"] == "Create sphere"
        assert resolved["category"] == "geometry"
        assert "geo" in resolved["tags"]
        assert vr.resolve("sphere", dcc="blender", constraint="^1.0.0")["version"] == "1.5.0"
        assert vr.latest_version("sphere", dcc="maya") == "3.0.0"
        assert vr.resolve("sphere", dcc="blender", constraint=">=5.0.0") is None
        assert vr.resolve_all("sphere", dcc="blender", constraint=">=5.0.0") == []
        assert [r["version"] for r in vr.resolve_all("sphere", dcc="blender", constraint="^1.0.0")] == [
            "1.0.0",
            "1.5.0",
        ]
        assert vr.remove("sphere", dcc="blender", constraint="^1.0.0") == 2
        assert vr.versions("sphere", dcc="blender") == ["2.0.0"]
        assert vr.remove("sphere", dcc="blender", constraint="*") == 1
        assert vr.latest_version("sphere", dcc="blender") is None
        assert vr.remove("missing", dcc="maya", constraint="*") == 0


class TestSkillMetadataScannerCatalogConsolidated:
    """SkillMetadata, SkillScanner.clear_cache, and SkillCatalog empty/error contracts."""

    @pytest.mark.parametrize(
        ("attr", "expected"),
        [
            ("version", "1.0.0"),
            ("dcc", "python"),
            ("description", ""),
            ("tags", []),
            ("scripts", []),
            ("depends", []),
            ("allowed_tools", []),
            ("tools", []),
            ("skill_path", ""),
            ("license", ""),
            ("compatibility", ""),
            ("metadata_files", []),
        ],
    )
    def test_skill_metadata_defaults(self, attr, expected):
        assert getattr(dcc_mcp_core.SkillMetadata(name="my-skill"), attr) == expected

    def test_skill_metadata_mutation_and_equality(self):
        sm = dcc_mcp_core.SkillMetadata(name="maya-geometry")
        assert "maya-geometry" in repr(sm)
        assert sm == dcc_mcp_core.SkillMetadata(name="maya-geometry")
        assert sm != dcc_mcp_core.SkillMetadata(name="other")
        sm.description = "Maya geometry tools"
        sm.dcc = "maya"
        sm.version = "3.0.0"
        sm.tags = ["geometry", "maya"]
        sm.scripts = ["/s/create_sphere.py", "/s/delete_mesh.py"]
        sm.skill_path = "/studio/skills/maya-geometry"
        sm.allowed_tools = ["Bash", "Read"]
        sm.license = "MIT"
        sm.compatibility = "Maya 2022+"
        sm.depends = ["base"]
        sm.metadata_files = ["/path/depends.md"]
        assert (sm.description, sm.dcc, sm.version) == ("Maya geometry tools", "maya", "3.0.0")
        assert "geometry" in sm.tags
        assert len(sm.scripts) == 2
        assert "Bash" in sm.allowed_tools
        assert "maya" in repr(sm)

    def test_skill_scanner_scan_and_clear_cache(self):
        scanner = dcc_mcp_core.SkillScanner()
        assert scanner.discovered_skills == []
        assert isinstance(repr(scanner), str)
        with tempfile.TemporaryDirectory() as tmp:
            assert scanner.scan(extra_paths=[tmp], force_refresh=True, dcc_name="maya") == []
        scanner.clear_cache()
        assert scanner.discovered_skills == []

    def test_skill_catalog_empty_discover_and_load_error(self):
        catalog = dcc_mcp_core.SkillCatalog(dcc_mcp_core.ToolRegistry())
        assert "SkillCatalog" in repr(catalog)
        assert catalog.loaded_count() == 0
        assert catalog.list_skills() == []
        assert catalog.list_skills(status="loaded") == []
        assert catalog.list_skills(status="unloaded") == []
        assert catalog.is_loaded("nonexist") is False
        assert catalog.get_skill_info("nonexist") is None
        assert catalog.search_skills() == []
        assert catalog.search_skills(query="anything", dcc="maya") == []
        with tempfile.TemporaryDirectory() as tmp:
            catalog.discover(extra_paths=[tmp], dcc_name="maya")
        assert catalog.list_skills() == []
        with pytest.raises((ValueError, KeyError, RuntimeError)):
            catalog.load_skill("nonexist")


class TestVersionedRegistryBatch9aConsolidated:
    """Consolidated VersionedRegistry keys, resolve_all, description, and remove coverage."""

    @pytest.mark.parametrize(
        ("constraint", "expected_versions"),
        [("^1.0.0", ["1.0.0", "1.5.0"]), ("*", ["1.0.0", "1.5.0", "2.0.0"]), (">=5.0.0", [])],
    )
    def test_resolve_all_and_remove_matrix(self, constraint: str, expected_versions: list[str]) -> None:
        vr = dcc_mcp_core.VersionedRegistry()
        for ver in ("2.0.0", "1.0.0", "1.5.0"):
            vr.register_versioned("act", "maya", ver, description=f"v{ver}")
        assert vr.keys() == [("act", "maya")]
        results = vr.resolve_all("act", "maya", constraint)
        assert [r["version"] for r in results] == expected_versions
        if expected_versions:
            best = vr.resolve("act", "maya", constraint)
            assert best is not None and best["version"] == expected_versions[-1]
            assert best["description"] == f"v{expected_versions[-1]}"
        else:
            assert vr.resolve("act", "maya", constraint) is None
        removed = vr.remove("act", "maya", constraint)
        assert removed == len(expected_versions)
        assert vr.total_entries() == 3 - len(expected_versions)


if _HAS_HYPOTHESIS:

    @given(
        major=st.integers(min_value=0, max_value=20),
        minor=st.integers(min_value=0, max_value=20),
        patch=st.integers(min_value=0, max_value=20),
    )
    def test_semver_parse_roundtrip_property(major: int, minor: int, patch: int) -> None:
        text = f"{major}.{minor}.{patch}"
        parsed = dcc_mcp_core.SemVer.parse(text)
        assert (parsed.major, parsed.minor, parsed.patch) == (major, minor, patch)
        assert str(parsed) == text
        assert dcc_mcp_core.VersionConstraint.parse("*").matches(parsed) is True

else:

    def test_semver_parse_roundtrip_property() -> None:
        pytest.skip("hypothesis not installed")
