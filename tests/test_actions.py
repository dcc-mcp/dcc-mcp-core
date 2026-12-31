"""Tests for ToolRegistry, EventBus, ToolRecorder, and ToolResult."""

# Import future modules
from __future__ import annotations

import pytest

# Import local modules
import dcc_mcp_core
from dcc_mcp_core import RecordingGuard
from dcc_mcp_core import ToolMetrics
from dcc_mcp_core import ToolRecorder
from dcc_mcp_core import ToolResult
from dcc_mcp_core import error_result
from dcc_mcp_core import from_exception
from dcc_mcp_core import success_result
from dcc_mcp_core import validate_action_result

try:
    import hypothesis
    from hypothesis import strategies as st
except ImportError:
    hypothesis = None  # type: ignore[assignment]
    st = None  # type: ignore[assignment]


class TestToolRegistry:
    def test_create(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert len(reg) == 0

    def test_register_and_get(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="create_sphere", description="Create a sphere", dcc="maya")
        assert len(reg) == 1
        meta = reg.get_action("create_sphere")
        assert meta is not None
        assert meta["name"] == "create_sphere"
        assert meta["description"] == "Create a sphere"
        assert meta["dcc"] == "maya"

    def test_register_with_all_params(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(
            name="my_action",
            description="Do something",
            category="tools",
            tags=["geo", "create"],
            dcc="houdini",
            version="2.0.0",
            input_schema='{"type": "object", "properties": {"radius": {"type": "number"}}}',
            output_schema='{"type": "object"}',
            source_file="/path/to/action.py",
        )
        meta = reg.get_action("my_action")
        assert meta["category"] == "tools"
        assert meta["tags"] == ["geo", "create"]
        assert meta["version"] == "2.0.0"
        assert meta["source_file"] == "/path/to/action.py"
        assert "radius" in meta["input_schema"]["properties"]

    def test_register_defaults(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="default_action")
        meta = reg.get_action("default_action")
        assert meta["dcc"] == "python"
        assert meta["version"] == "1.0.0"
        assert meta["category"] == ""
        assert meta["tags"] == []
        assert meta["source_file"] is None

    def test_get_action_none(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.get_action("nonexistent") is None

    def test_get_action_by_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="action1", dcc="maya")
        reg.register(name="action2", dcc="blender")
        assert reg.get_action("action1", dcc_name="maya") is not None
        assert reg.get_action("action1", dcc_name="blender") is None

    def test_get_action_nonexistent_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        assert reg.get_action("a1", dcc_name="nonexistent") is None

    def test_list_actions_for_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="maya")
        reg.register(name="a3", dcc="blender")
        names = reg.list_actions_for_dcc("maya")
        assert sorted(names) == ["a1", "a2"]

    def test_list_actions_for_dcc_empty(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.list_actions_for_dcc("nonexistent") == []

    def test_list_actions_all(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="blender")
        actions = reg.list_actions()
        assert len(actions) == 2
        names = {a["name"] for a in actions}
        assert names == {"a1", "a2"}

    def test_list_actions_filtered_by_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="blender")
        actions = reg.list_actions(dcc_name="maya")
        assert len(actions) == 1
        assert actions[0]["name"] == "a1"

    def test_list_actions_empty_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.list_actions(dcc_name="nonexistent") == []

    def test_get_all_dccs(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="blender")
        dccs = sorted(reg.get_all_dccs())
        assert dccs == ["blender", "maya"]

    def test_get_all_dccs_empty(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.get_all_dccs() == []

    def test_reset(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        assert len(reg) == 1
        reg.reset()
        assert len(reg) == 0
        assert reg.get_all_dccs() == []

    def test_overwrite_action(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", description="v1", dcc="maya")
        reg.register(name="a1", description="v2", dcc="maya")
        meta = reg.get_action("a1")
        assert meta["description"] == "v2"

    def test_repr(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1")
        assert "ToolRegistry" in repr(reg)
        assert "1" in repr(reg)

    # ── search_actions ─────────────────────────────────────────────────────────

    def test_search_actions_by_category(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="create_sphere", category="geometry", dcc="maya")
        reg.register(name="delete_sphere", category="geometry", dcc="maya")
        reg.register(name="export_fbx", category="export", dcc="maya")
        results = reg.search_actions(category="geometry")
        assert len(results) == 2
        names = {r["name"] for r in results}
        assert names == {"create_sphere", "delete_sphere"}

    def test_search_actions_by_tag(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="create_sphere", tags=["create", "geo"], dcc="maya")
        reg.register(name="delete_sphere", tags=["delete", "geo"], dcc="maya")
        reg.register(name="export_fbx", tags=["export"], dcc="maya")
        results = reg.search_actions(tags=["geo"])
        assert len(results) == 2

    def test_search_actions_by_multiple_tags(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", tags=["create", "geo", "primitive"], dcc="maya")
        reg.register(name="a2", tags=["create", "geo"], dcc="maya")
        reg.register(name="a3", tags=["geo"], dcc="maya")
        # AND filter: must have all tags
        results = reg.search_actions(tags=["create", "primitive"])
        assert len(results) == 1
        assert results[0]["name"] == "a1"

    def test_search_actions_by_category_and_tag(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", tags=["create"], dcc="maya")
        reg.register(name="a2", category="geometry", tags=["delete"], dcc="maya")
        reg.register(name="a3", category="export", tags=["create"], dcc="maya")
        results = reg.search_actions(category="geometry", tags=["create"])
        assert len(results) == 1
        assert results[0]["name"] == "a1"

    def test_search_actions_by_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        reg.register(name="a2", category="geometry", dcc="blender")
        results = reg.search_actions(category="geometry", dcc_name="maya")
        assert len(results) == 1
        assert results[0]["name"] == "a1"

    def test_search_actions_no_filter_returns_all(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="blender")
        results = reg.search_actions()
        assert len(results) == 2

    def test_search_actions_empty_category_returns_all(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        reg.register(name="a2", category="export", dcc="maya")
        # Empty string category should not filter
        results = reg.search_actions(category="")
        assert len(results) == 2

    def test_search_actions_no_match_returns_empty(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        results = reg.search_actions(category="nonexistent")
        assert len(results) == 0

    def test_search_actions_empty_registry(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.search_actions(category="geometry") == []

    # ── get_categories ─────────────────────────────────────────────────────────

    def test_get_categories_sorted_dedup(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        reg.register(name="a2", category="geometry", dcc="maya")
        reg.register(name="a3", category="export", dcc="maya")
        cats = reg.get_categories()
        assert cats == ["export", "geometry"]

    def test_get_categories_scoped_to_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        reg.register(name="a2", category="render", dcc="blender")
        assert reg.get_categories(dcc_name="maya") == ["geometry"]
        assert reg.get_categories(dcc_name="blender") == ["render"]

    def test_get_categories_skips_empty_category(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1")  # no category → default ""
        reg.register(name="a2", category="tools")
        cats = reg.get_categories()
        assert cats == ["tools"]  # empty strings excluded

    def test_get_categories_empty_registry(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.get_categories() == []

    # ── get_tags ───────────────────────────────────────────────────────────────

    def test_get_tags_sorted_dedup(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", tags=["geo", "create"], dcc="maya")
        reg.register(name="a2", tags=["geo", "delete"], dcc="maya")
        tags = reg.get_tags()
        assert tags == ["create", "delete", "geo"]

    def test_get_tags_scoped_to_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", tags=["maya_tag"], dcc="maya")
        reg.register(name="a2", tags=["blender_tag"], dcc="blender")
        assert reg.get_tags(dcc_name="maya") == ["maya_tag"]
        assert reg.get_tags(dcc_name="blender") == ["blender_tag"]

    def test_get_tags_empty_registry(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.get_tags() == []

    def test_get_tags_no_tags(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1")  # no tags
        assert reg.get_tags() == []

    # ── count_actions ──────────────────────────────────────────────────────────

    def test_count_actions_all(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", dcc="maya")
        reg.register(name="a2", dcc="maya")
        assert reg.count_actions() == 2

    def test_count_actions_by_category(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        reg.register(name="a2", category="export", dcc="maya")
        assert reg.count_actions(category="geometry") == 1
        assert reg.count_actions(category="export") == 1

    def test_count_actions_no_match(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", dcc="maya")
        assert reg.count_actions(category="nonexistent") == 0

    def test_count_actions_matches_search_results_len(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="a1", category="geometry", tags=["create"], dcc="maya")
        reg.register(name="a2", category="geometry", tags=["delete"], dcc="maya")
        search_len = len(reg.search_actions(category="geometry", tags=["create"]))
        count = reg.count_actions(category="geometry", tags=["create"])
        assert search_len == count


class TestRegisterBatch:
    def test_empty_list_is_noop(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch([])
        assert len(reg) == 0

    def test_inserts_all_actions(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch(
            [
                {"name": "op_a", "dcc": "maya"},
                {"name": "op_b", "dcc": "maya"},
                {"name": "op_c", "dcc": "blender"},
            ]
        )
        assert len(reg) == 3
        assert reg.get_action("op_a") is not None
        assert reg.get_action("op_b") is not None
        assert reg.get_action("op_c") is not None

    def test_respects_dcc_scope(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch(
            [
                {"name": "op1", "dcc": "maya"},
                {"name": "op2", "dcc": "blender"},
                {"name": "op3", "dcc": "maya"},
            ]
        )
        maya_actions = reg.list_actions_for_dcc("maya")
        blender_actions = reg.list_actions_for_dcc("blender")
        assert len(maya_actions) == 2
        assert len(blender_actions) == 1

    def test_fields_from_dict(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch(
            [
                {
                    "name": "create_sphere",
                    "description": "Makes a sphere",
                    "category": "geometry",
                    "tags": ["create", "mesh"],
                    "dcc": "maya",
                    "version": "2.0.0",
                }
            ]
        )
        meta = reg.get_action("create_sphere")
        assert meta is not None
        assert meta["description"] == "Makes a sphere"
        assert meta["category"] == "geometry"
        assert meta["tags"] == ["create", "mesh"]
        assert meta["version"] == "2.0.0"

    def test_skip_entries_without_name(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch(
            [
                {"description": "no name here"},
                {"name": "", "dcc": "maya"},
                {"name": "valid", "dcc": "maya"},
            ]
        )
        assert len(reg) == 1
        assert reg.get_action("valid") is not None

    def test_overwrites_existing_action(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="dup", description="original", dcc="maya")
        reg.register_batch([{"name": "dup", "description": "replaced", "dcc": "maya"}])
        meta = reg.get_action("dup")
        assert meta is not None
        assert meta["description"] == "replaced"
        assert len(reg) == 1

    def test_defaults_for_missing_fields(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register_batch([{"name": "minimal"}])
        meta = reg.get_action("minimal")
        assert meta is not None
        assert meta["category"] == ""
        assert meta["tags"] == []

    def test_non_dict_entries_are_skipped(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        # Only dicts are valid — other types should be silently skipped.
        reg.register_batch(
            [
                "not_a_dict",
                42,
                None,
                {"name": "valid_only", "dcc": "maya"},
            ]
        )
        assert len(reg) == 1

    def test_combined_with_register(self) -> None:
        """register_batch and register can be freely mixed."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="single", dcc="maya")
        reg.register_batch(
            [
                {"name": "batch_a", "dcc": "maya"},
                {"name": "batch_b", "dcc": "maya"},
            ]
        )
        assert len(reg) == 3


class TestUnregister:
    def test_returns_true_when_found(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="to_remove", dcc="maya")
        assert reg.unregister("to_remove") is True

    def test_returns_false_when_not_found(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        assert reg.unregister("nonexistent") is False

    def test_removes_from_global_registry(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="gone", dcc="maya")
        reg.unregister("gone")
        assert reg.get_action("gone") is None
        assert len(reg) == 0

    def test_removes_from_dcc_map(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="gone", dcc="maya")
        reg.unregister("gone")
        assert reg.get_action("gone", dcc_name="maya") is None
        assert reg.list_actions_for_dcc("maya") == []

    def test_global_removes_from_all_dccs(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="shared", dcc="maya")
        reg.register(name="shared", dcc="blender")
        reg.unregister("shared")
        assert reg.get_action("shared", dcc_name="maya") is None
        assert reg.get_action("shared", dcc_name="blender") is None
        assert len(reg) == 0

    def test_scoped_removes_only_target_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="op", dcc="maya")
        reg.register(name="op", dcc="blender")
        result = reg.unregister("op", dcc_name="maya")
        assert result is True
        # Blender entry must survive.
        assert reg.get_action("op", dcc_name="blender") is not None

    def test_scoped_clears_global_when_last_dcc(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="only_maya", dcc="maya")
        reg.unregister("only_maya", dcc_name="maya")
        assert reg.get_action("only_maya") is None
        assert len(reg) == 0

    def test_scoped_nonexistent_dcc_returns_false(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="op", dcc="maya")
        assert reg.unregister("op", dcc_name="blender") is False
        # Original entry must still be there.
        assert reg.get_action("op") is not None

    def test_idempotent_second_call_returns_false(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="once", dcc="maya")
        assert reg.unregister("once") is True
        assert reg.unregister("once") is False

    def test_unregister_one_does_not_affect_others(self) -> None:
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="keep_me", dcc="maya")
        reg.register(name="remove_me", dcc="maya")
        reg.unregister("remove_me")
        assert reg.get_action("keep_me") is not None
        assert len(reg) == 1


class TestEventBus:
    def test_create(self) -> None:
        bus = dcc_mcp_core.EventBus()
        assert "EventBus" in repr(bus)
        assert "0" in repr(bus)

    def test_subscribe_and_publish(self) -> None:
        bus = dcc_mcp_core.EventBus()
        results = []
        sub_id = bus.subscribe("test_event", lambda: results.append("called"))
        assert isinstance(sub_id, int)
        assert sub_id > 0
        bus.publish("test_event")
        assert results == ["called"]

    def test_subscribe_multiple(self) -> None:
        bus = dcc_mcp_core.EventBus()
        results = []
        bus.subscribe("evt", lambda: results.append("a"))
        bus.subscribe("evt", lambda: results.append("b"))
        bus.publish("evt")
        assert sorted(results) == ["a", "b"]

    def test_publish_with_kwargs(self) -> None:
        bus = dcc_mcp_core.EventBus()
        results = []
        bus.subscribe("evt", lambda **kw: results.append(kw))
        bus.publish("evt", x=1, y="hello")
        assert results[0] == {"x": 1, "y": "hello"}

    def test_emit_structured_event_to_wildcard_subscriber(self) -> None:
        bus = dcc_mcp_core.EventBus()
        results = []
        bus.subscribe("skill.*", lambda event: results.append(event))

        event = bus.emit(
            "skill.loaded",
            source={"dcc_type": "maya"},
            correlation={"request_id": "req-1"},
            attributes={"skill_name": "maya-core"},
        )

        assert event["schema_version"] == 1
        assert event["name"] == "skill.loaded"
        assert event["attributes"]["skill_name"] == "maya-core"
        assert results == [event]

    def test_publish_no_subscribers(self) -> None:
        bus = dcc_mcp_core.EventBus()
        bus.publish("nonexistent")  # should not error

    def test_unsubscribe(self) -> None:
        bus = dcc_mcp_core.EventBus()
        results = []
        sub_id = bus.subscribe("evt", lambda: results.append("x"))
        removed = bus.unsubscribe("evt", sub_id)
        assert removed is True
        bus.publish("evt")
        assert results == []

    def test_unsubscribe_nonexistent_id(self) -> None:
        bus = dcc_mcp_core.EventBus()
        bus.subscribe("evt", lambda: None)
        removed = bus.unsubscribe("evt", 9999)
        assert removed is False

    def test_unsubscribe_nonexistent_event(self) -> None:
        bus = dcc_mcp_core.EventBus()
        removed = bus.unsubscribe("nonexistent", 1)
        assert removed is False

    def test_subscribe_returns_unique_ids(self) -> None:
        bus = dcc_mcp_core.EventBus()
        id1 = bus.subscribe("a", lambda: None)
        id2 = bus.subscribe("b", lambda: None)
        id3 = bus.subscribe("a", lambda: None)
        assert len({id1, id2, id3}) == 3

    def test_before_rejects_non_vetoable_event(self) -> None:
        bus = dcc_mcp_core.EventBus()

        with pytest.raises(ValueError):
            bus.before("tool.completed", lambda event: None)

    def test_vetoable_events_exposes_policy_contract(self) -> None:
        bus = dcc_mcp_core.EventBus()

        assert "tool.dispatched" in bus.vetoable_events()
        assert "skill.loading" in bus.vetoable_events()


class TestListActionsDict:
    """Validate the structure of dicts returned by ToolRegistry.list_actions()."""

    def test_dict_has_all_required_keys(self) -> None:
        """Each element from list_actions() has all standard keys."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="my_action", dcc="maya")
        actions = reg.list_actions()
        item = actions[0]
        required = {
            "name",
            "description",
            "category",
            "tags",
            "dcc",
            "version",
            "input_schema",
            "output_schema",
            "source_file",
        }
        assert required.issubset(item.keys())

    def test_input_schema_default_is_object(self) -> None:
        """Default input_schema is a JSON-object schema dict."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya")
        item = reg.list_actions()[0]
        assert isinstance(item["input_schema"], dict)
        assert item["input_schema"].get("type") == "object"

    def test_output_schema_default_is_object(self) -> None:
        """Default output_schema is a JSON-object schema dict."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya")
        item = reg.list_actions()[0]
        assert isinstance(item["output_schema"], dict)

    def test_input_schema_custom_preserved(self) -> None:
        """Custom input_schema JSON is parsed into the dict and preserved."""
        schema = '{"type": "object", "properties": {"radius": {"type": "number"}}, "required": ["radius"]}'
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="create_sphere", dcc="maya", input_schema=schema)
        item = reg.list_actions()[0]
        assert "radius" in item["input_schema"]["properties"]
        assert "radius" in item["input_schema"].get("required", [])

    def test_source_file_none_by_default(self) -> None:
        """source_file is None when not specified at registration."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya")
        item = reg.list_actions()[0]
        assert item["source_file"] is None

    def test_source_file_preserved(self) -> None:
        """source_file is stored and returned correctly."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya", source_file="/scripts/act.py")
        item = reg.list_actions()[0]
        assert item["source_file"] == "/scripts/act.py"

    def test_tags_are_list(self) -> None:
        """Tags field is always a list."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya", tags=["a", "b"])
        item = reg.list_actions()[0]
        assert isinstance(item["tags"], list)
        assert "a" in item["tags"]
        assert "b" in item["tags"]

    def test_tags_empty_by_default(self) -> None:
        """Tags is an empty list when not specified."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya")
        item = reg.list_actions()[0]
        assert item["tags"] == []

    def test_version_default_1_0_0(self) -> None:
        """Default version is '1.0.0'."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya")
        item = reg.list_actions()[0]
        assert item["version"] == "1.0.0"

    def test_version_custom_preserved(self) -> None:
        """Custom version is stored and returned correctly."""
        reg = dcc_mcp_core.ToolRegistry()
        reg.register(name="act", dcc="maya", version="3.2.1")
        item = reg.list_actions()[0]
        assert item["version"] == "3.2.1"


class TestToolRecorderAndMetrics:
    """Consolidated tests for ToolRecorder, RecordingGuard, and ToolMetrics."""

    @pytest.mark.parametrize(
        "outcomes,expected_rate",
        [
            ([True], 1.0),
            ([False], 0.0),
            ([True, True, True, True], 1.0),
            ([False, False, False], 0.0),
            ([True, True, True, False], 0.75),
            ([True, True, True, True, True, False], 5.0 / 6.0),
        ],
    )
    def test_guard_finish_counts_durations_and_rate(self, outcomes: list[bool], expected_rate: float) -> None:
        rec = ToolRecorder("test-scope")
        for ok in outcomes:
            guard = rec.start("op", "maya")
            guard.finish(success=ok)
        m = rec.metrics("op")
        assert isinstance(m, ToolMetrics)
        assert m.action_name == "op"
        assert m.invocation_count == len(outcomes)
        assert m.success_count == sum(outcomes)
        assert m.failure_count == len(outcomes) - sum(outcomes)
        assert m.avg_duration_ms >= 0.0
        assert m.p95_duration_ms >= 0.0
        assert m.p99_duration_ms >= m.p95_duration_ms
        assert m.success_rate() == pytest.approx(expected_rate)

    def test_context_manager_success_exception_and_explicit_finish(self) -> None:
        rec = ToolRecorder("ctx-scope")
        with rec.start("task", "maya") as guard:
            assert isinstance(guard, RecordingGuard)
        with pytest.raises(ValueError, match="disk full"), rec.start("task", "maya"):
            raise ValueError("disk full")
        with pytest.raises(RuntimeError, match="crashed"), rec.start("task", "maya"):
            raise RuntimeError("crashed")
        explicit = rec.start("task", "maya")
        explicit.__enter__()
        explicit.finish(success=True)

        m = rec.metrics("task")
        assert m is not None
        assert m.invocation_count == 4
        assert m.success_count == 2
        assert m.failure_count == 2

    def test_all_metrics_reset_multi_dcc_and_isolation(self) -> None:
        rec_a = ToolRecorder("scope-a")
        rec_b = ToolRecorder("scope-b")
        assert rec_a.all_metrics() == []
        assert rec_a.metrics("nonexistent") is None

        for name, dcc in [("a", "maya"), ("b", "maya"), ("c", "blender"), ("a", "blender")]:
            g = rec_a.start(name, dcc)
            g.finish(success=True)

        all_m = rec_a.all_metrics()
        assert len(all_m) == 3
        assert all(isinstance(m, ToolMetrics) for m in all_m)
        assert rec_a.metrics("a").invocation_count == 2
        assert rec_b.metrics("a") is None

        rec_a.reset()
        assert rec_a.all_metrics() == []
        assert rec_a.metrics("a") is None


class TestToolResultAndValidation:
    """Consolidated tests for ToolResult factories, immutability, and validate_action_result."""

    def test_success_error_and_exception_factories(self) -> None:
        ok = success_result("created", prompt="Save scene", object_name="Cube", count=5, rate=1.0, dcc="maya")
        assert isinstance(ok, ToolResult)
        assert ok.success is True
        assert ok.message == "created"
        assert ok.error is None
        assert ok.prompt == "Save scene"
        assert ok.context["object_name"] == "Cube"
        assert ok.context["count"] == 5
        assert ok.context["rate"] == pytest.approx(1.0)
        assert ok.context["dcc"] == "maya"
        assert success_result("ok").context == {}
        assert success_result("ok").prompt is None

        err = error_result(
            "failed to export",
            error="missing file",
            prompt="Check path",
            possible_solutions=["Check path", "Restore backup"],
            file_path="/missing.usd",
        )
        assert isinstance(err, ToolResult)
        assert err.success is False
        assert err.message == "failed to export"
        assert err.error == "missing file"
        assert err.prompt == "Check path"
        assert err.context.get("file_path") == "/missing.usd"
        assert error_result("fail", error="e").prompt is None
        assert isinstance(err.to_dict(), dict)

        exc = from_exception(
            "ValueError occurred",
            message="Action failed due to internal error",
            prompt="Check log",
            include_traceback=False,
            dcc_name="maya",
            action="create_sphere",
        )
        assert isinstance(exc, ToolResult)
        assert exc.success is False
        assert exc.error is not None
        assert len(exc.error) > 0
        assert exc.message == "Action failed due to internal error"
        assert exc.prompt == "Check log"
        assert exc.context.get("dcc_name") == "maya"
        assert exc.context.get("action") == "create_sphere"
        assert isinstance(from_exception("err").message, str)

    def test_immutability_to_dict_and_misc(self) -> None:
        base = success_result("original", existing="value", count=42)
        with_err = base.with_error("disk full")
        assert with_err is not base
        assert base.success is True
        assert with_err.success is False
        assert with_err.error == "disk full"
        assert with_err.message == "original"
        assert with_err.context.get("count") == 42

        with_ctx = base.with_context(new_key="new_value", a=1, c=3.0)
        assert with_ctx is not base
        assert "new_key" not in base.context
        assert with_ctx.success is True
        assert with_ctx.context["existing"] == "value"
        assert with_ctx.context["new_key"] == "new_value"
        assert with_ctx.context["a"] == 1
        assert with_ctx.context["c"] == pytest.approx(3.0)

        d = base.to_dict()
        assert d["success"] is True
        assert d["message"] == "original"
        assert d.get("error") is None
        assert d.get("context", {}).get("count") == 42

        err_d = error_result("fail", error="reason").to_dict()
        assert err_d["success"] is False
        assert err_d["error"] == "reason"

        r1 = ToolResult(success=True, message="direct", prompt="hint", error=None, context={"key": "value"})
        r2 = ToolResult(success=True, message="direct", prompt="hint", error=None, context={"key": "value"})
        r3 = ToolResult(success=False, message="direct")
        assert r1 == r2
        assert r1 != r3
        assert "ToolResult" in repr(r1) or "success" in repr(r1).lower()
        assert len(str(r1)) > 0

    @pytest.mark.parametrize(
        "value,expected_success",
        [
            (success_result("ok"), True),
            ({"success": True, "message": "ok", "context": {"label": "example"}}, True),
            ({"success": False, "message": "fail", "error": "oops"}, False),
            (None, None),
            ("all good", None),
        ],
    )
    def test_validate_action_result_normalizes_inputs(self, value: object, expected_success: bool | None) -> None:
        validated = validate_action_result(value)
        assert isinstance(validated, ToolResult)
        assert isinstance(validated.success, bool)
        assert isinstance(validated.message, str)
        if expected_success is not None:
            assert validated.success is expected_success
        if isinstance(value, dict) and "context" in value:
            assert validated.context["label"] == "example"
            assert "context" not in validated.context


if hypothesis is not None and st is not None:

    @hypothesis.given(outcomes=st.lists(st.booleans(), min_size=1, max_size=25))
    @hypothesis.settings(max_examples=50, deadline=None)
    def test_recorder_outcomes_property(outcomes: list[bool]) -> None:
        rec = ToolRecorder("prop-scope")
        for ok in outcomes:
            rec.start("prop_op", "maya").finish(success=ok)
        m = rec.metrics("prop_op")
        assert m is not None
        assert m.invocation_count == len(outcomes)
        assert m.success_count == sum(outcomes)
        assert m.failure_count == len(outcomes) - sum(outcomes)
        assert m.success_rate() == pytest.approx(sum(outcomes) / len(outcomes))
        assert m.p99_duration_ms >= m.p95_duration_ms >= 0.0

    @hypothesis.given(
        message=st.text(min_size=0, max_size=64),
        key=st.text(alphabet="abcdefghijklmnopqrstuvwxyz_", min_size=1, max_size=16),
        val=st.integers(min_value=-1000, max_value=1000),
    )
    @hypothesis.settings(max_examples=50, deadline=None)
    def test_tool_result_roundtrip_immutability_property(message: str, key: str, val: int) -> None:
        base = success_result(message)
        updated = base.with_context(**{key: val})
        assert key not in base.context
        d = updated.to_dict()
        assert d["success"] is True
        assert d["message"] == message
        assert d["context"][key] == val
else:

    @pytest.mark.skip(reason="hypothesis is not installed (Python 3.7 lane)")
    def test_actions_property_based_checks() -> None:
        """Placeholder visible in pytest output when hypothesis is unavailable."""
