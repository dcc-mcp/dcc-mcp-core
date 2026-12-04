"""Python regression tests for PR 11 (actions perf, depth cap, bare-name & REST cache)."""

from __future__ import annotations

import json
import urllib.error
import urllib.request

import pytest

from conftest import McpClient

_core = pytest.importorskip("dcc_mcp_core._core", reason="native extension not compiled")

ToolRegistry = _core.ToolRegistry
ToolDispatcher = _core.ToolDispatcher
ToolValidator = _core.ToolValidator
McpHttpConfig = _core.McpHttpConfig
McpHttpServer = _core.McpHttpServer


def _nested_object(levels: int) -> tuple[dict, dict]:
    schema: object = True
    value: object = 1.0
    for _ in range(levels):
        schema = {"properties": {"nested": schema}}
        value = {"nested": value}
    return schema, value  # type: ignore[return-value]


def _nested_array(levels: int) -> tuple[dict, list]:
    schema: object = True
    value: object = 42.0
    for _ in range(levels):
        schema = {"items": schema}
        value = [value]
    return schema, value  # type: ignore[return-value]


def _post_json(url: str, body: dict) -> tuple[int, dict]:
    data = json.dumps(body).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json", "Accept": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as err:
        return err.code, json.loads(err.read().decode("utf-8") or "{}")


def _write_skill(root, name: str, dcc: str, tool_name: str, group: str | None = None) -> str:
    skill_dir = root / name
    (skill_dir / "scripts").mkdir(parents=True)
    tool_group_line = f"    group: {group}\n" if group else ""
    groups_section = (
        f"groups:\n  - name: {group}\n    description: Optional tools\n    default-active: false\n    tools: [{tool_name}]\n"
        if group
        else ""
    )
    (skill_dir / "SKILL.md").write_text(
        f"""---
name: {name}
description: {dcc} {name} skill
allowed-tools: python
metadata:
  dcc-mcp:
    dcc: {dcc}
    version: "1.0.0"
    tags: ["{dcc}", "Pipeline"]
    search-aliases: ["{name} alias"]
    tools: tools.yaml
---
# {name}
""",
        encoding="utf-8",
    )
    (skill_dir / "tools.yaml").write_text(
        f"""tools:
  - name: {tool_name}
    description: Run {tool_name} in {dcc}
    source_file: scripts/{tool_name}.py
{tool_group_line}    input_schema:
      type: object
      required: [target]
      properties:
        target:
          type: string
{groups_section}""",
        encoding="utf-8",
    )
    (skill_dir / "scripts" / f"{tool_name}.py").write_text(
        "def main(target):\n    return {'target': target}\n",
        encoding="utf-8",
    )
    return str(skill_dir)


class TestValidatorDepthLimit:
    """Verify MAX_VALIDATION_DEPTH=64 prevents unbounded recursion."""

    def test_allows_63_deep_objects_and_arrays(self):
        obj_schema, obj_val = _nested_object(63)
        v_obj = ToolValidator.from_schema_json(json.dumps(obj_schema))
        ok, errs = v_obj.validate(json.dumps(obj_val))
        assert ok is True
        assert errs == []

        arr_schema, arr_val = _nested_array(63)
        v_arr = ToolValidator.from_schema_json(json.dumps(arr_schema))
        ok_arr, errs_arr = v_arr.validate(json.dumps(arr_val))
        assert ok_arr is True
        assert errs_arr == []

    def test_rejects_over_64_deep_objects_and_arrays_cleanly(self):
        # 65-deep array schema (65 JSON levels) parses and hits MAX_VALIDATION_DEPTH=64 in validate().
        arr_schema, arr_val = _nested_array(65)
        v_arr = ToolValidator.from_schema_json(json.dumps(arr_schema))
        ok_arr, errs_arr = v_arr.validate(json.dumps(arr_val))
        assert ok_arr is False
        assert any("depth exceeded maximum" in err for err in errs_arr)

        # >64-deep object schema (130+ JSON levels) and >128-deep payload fail cleanly via ValueError.
        obj_schema, _ = _nested_object(65)
        with pytest.raises(ValueError, match="recursion limit exceeded"):
            ToolValidator.from_schema_json(json.dumps(obj_schema))

        obj_schema_63, _ = _nested_object(63)
        v_63 = ToolValidator.from_schema_json(json.dumps(obj_schema_63))
        _, deep_payload = _nested_object(130)
        with pytest.raises(ValueError, match="recursion limit exceeded"):
            v_63.validate(json.dumps(deep_payload))


class TestMultiDccRegistryDispatcherEventBus:
    """Verify ToolRegistry Arc sharing, EventBus fast path/pruning, and veto across DCCs."""

    def test_multi_dcc_registry_group_toggle_and_dispatcher_events(self):
        reg = ToolRegistry()
        schema = json.dumps({"type": "object", "required": ["x"], "properties": {"x": {"type": "integer"}}})
        reg.register("maya_op", dcc="maya", group="modeling", input_schema=schema, enabled=True)
        reg.register("blender_op", dcc="blender", group="rendering", input_schema=schema, enabled=True)
        reg.register("ps_op", dcc="photoshop", group="layers", input_schema=schema, enabled=True)

        assert len(reg.list_actions()) == 3
        assert reg.set_group_enabled("modeling", False) == 1
        assert reg.get_action("maya_op")["enabled"] is False
        assert reg.set_action_enabled("maya_op", True) is True
        assert reg.get_action("maya_op")["enabled"] is True

        dispatcher = ToolDispatcher(reg)
        dispatcher.register_handler("maya_op", lambda p: {"dcc": "maya", "x": p["x"]})
        dispatcher.register_handler("blender_op", lambda p: {"dcc": "blender", "x": p["x"]})
        dispatcher.register_handler("ps_op", lambda p: {"dcc": "photoshop", "x": p["x"]})

        # Zero-subscriber hot path
        res = dispatcher.dispatch("maya_op", json.dumps({"x": 7}))
        assert res["output"] == {"dcc": "maya", "x": 7}

        # Exact + wildcard subscribe, then unsubscribe returning to zero-subscriber
        bus = dispatcher.event_bus()
        seen = []
        exact_id = bus.subscribe("tool.completed", lambda ev: seen.append(("exact", ev["name"])))
        wild_id = bus.subscribe("tool.*", lambda ev: seen.append(("wild", ev["name"])))

        dispatcher.dispatch("blender_op", json.dumps({"x": 3}))
        assert ("exact", "tool.completed") in seen
        assert ("wild", "tool.dispatched") in seen
        assert ("wild", "tool.completed") in seen

        assert bus.unsubscribe("tool.completed", exact_id) is True
        assert bus.unsubscribe("tool.*", wild_id) is True

        seen.clear()
        dispatcher.dispatch("ps_op", json.dumps({"x": 9}))
        assert seen == []

        # Before veto blocks handler execution
        before_id = bus.before("tool.dispatched", lambda _ev: {"code": "policy", "reason": "blocked"})
        with pytest.raises(PermissionError, match="EVENT_VETOED"):
            dispatcher.dispatch("maya_op", json.dumps({"x": 1}))
        assert bus.unsubscribe_before("tool.dispatched", before_id) is True


class TestRestCacheAndMcpBareNameE2E:
    """Verify REST /v1/* cached catalog and MCP O(1) bare-name dispatch over McpHttpServer."""

    def test_rest_search_describe_call_and_mcp_bare_name_dispatch(self, tmp_path):
        maya_path = _write_skill(tmp_path, "maya-geo", "maya", "create_sphere")
        ps_path = _write_skill(tmp_path, "ps-layers", "photoshop", "flatten_image")

        reg = ToolRegistry()
        config = McpHttpConfig(port=0, server_name="pr11-e2e")
        server = McpHttpServer(reg, config)
        assert server.discover(extra_paths=[maya_path, ps_path]) >= 2

        with server.start() as handle:
            mcp_url = handle.mcp_url()
            rest_base = mcp_url.rsplit("/mcp", 1)[0]

            # 1. REST /v1/search with mixed-case filters before loading
            code, search_resp = _post_json(
                f"{rest_base}/v1/search",
                {"dcc_types": ["MAYA"], "tags": ["pipeline"], "loaded_only": False},
            )
            assert code == 200
            assert search_resp["total"] >= 1
            assert any(h["action"] == "maya_geo__create_sphere" for h in search_resp["hits"])

            # 2. Load both skills via REST /v1/load_skill, then attach custom handlers
            for skill_name in ("maya-geo", "ps-layers"):
                code, _ = _post_json(f"{rest_base}/v1/load_skill", {"skill_name": skill_name})
                assert code == 200

            server.register_handler(
                "maya_geo__create_sphere", lambda p: {"ok": True, "dcc": "maya", "target": p["target"]}
            )
            server.register_handler(
                "ps_layers__flatten_image", lambda p: {"ok": True, "dcc": "photoshop", "target": p["target"]}
            )

            # 3. REST /v1/describe & /v1/call
            code, desc = _post_json(
                f"{rest_base}/v1/describe",
                {"tool_slug": "photoshop.ps-layers.ps_layers__flatten_image", "include_schema": True},
            )
            assert code == 200
            assert desc["input_schema"] is not None

            code, call_resp = _post_json(
                f"{rest_base}/v1/call",
                {
                    "tool_slug": "photoshop.ps-layers.ps_layers__flatten_image",
                    "params": {"target": "bg_layer"},
                },
            )
            assert code == 200
            assert call_resp["output"]["dcc"] == "photoshop"

            # 4. MCP tools/call with bare name AND <skill>__<bare> name
            client = McpClient(mcp_url)
            code, bare_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 10,
                    "method": "tools/call",
                    "params": {"name": "create_sphere", "arguments": {"target": "pSphere1"}},
                }
            )
            assert code == 200
            payload = json.loads(bare_res["result"]["content"][0]["text"])
            assert payload["dcc"] == "maya"
            assert payload["target"] == "pSphere1"

            code, qual_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 11,
                    "method": "tools/call",
                    "params": {"name": "ps-layers__flatten_image", "arguments": {"target": "fg"}},
                }
            )
            assert code == 200
            qual_payload = json.loads(qual_res["result"]["content"][0]["text"])
            assert qual_payload["dcc"] == "photoshop"
            assert qual_payload["target"] == "fg"

            # 5. Direct ToolRegistry mutation invalidates BareNameIndex automatically
            reg.register("blender_mod__bevel_edges", dcc="blender", skill_name="blender-mod")
            server.register_handler("blender_mod__bevel_edges", lambda _p: {"ok": True, "dcc": "blender"})
            code, dyn_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 12,
                    "method": "tools/call",
                    "params": {"name": "bevel_edges", "arguments": {}},
                }
            )
            assert code == 200
            dyn_payload = json.loads(dyn_res["result"]["content"][0]["text"])
            assert dyn_payload["dcc"] == "blender"

    def test_unloaded_duplicate_group_toggle_invalidates_rest_search(self, tmp_path):
        """BUG-1A: activating/deactivating unloaded duplicate-named groups updates /v1/search."""
        maya_path = _write_skill(tmp_path, "maya-grp", "maya", "build_rig", group="rigging")
        blender_path = _write_skill(tmp_path, "blender-grp", "blender", "build_armature", group="rigging")

        reg = ToolRegistry()
        server = McpHttpServer(reg, McpHttpConfig(port=0, server_name="pr11-bug1a"))
        assert server.discover(extra_paths=[maya_path, blender_path]) >= 2

        with server.start() as handle:
            mcp_url = handle.mcp_url()
            rest_base = mcp_url.rsplit("/mcp", 1)[0]
            client = McpClient(mcp_url)

            def _group_active(skill_name: str) -> bool:
                code, resp = _post_json(
                    f"{rest_base}/v1/search",
                    {"loaded_only": False},
                )
                assert code == 200
                hit = next(h for h in resp["hits"] if h["skill"] == skill_name)
                grp = next(g for g in hit["available_groups"] if g["name"] == "rigging")
                return grp["active"]

            assert _group_active("maya-grp") is False
            assert _group_active("blender-grp") is False

            code, act_res = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 201,
                    "method": "tools/call",
                    "params": {
                        "name": "activate_tool_group",
                        "arguments": {"skill_name": "maya-grp", "group": "rigging"},
                    },
                }
            )
            assert code == 200
            assert act_res["result"]["isError"] is False
            assert _group_active("maya-grp") is True
            assert _group_active("blender-grp") is False

            code, act_b = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 202,
                    "method": "tools/call",
                    "params": {
                        "name": "activate_tool_group",
                        "arguments": {"skill_name": "blender-grp", "group": "rigging"},
                    },
                }
            )
            assert code == 200
            assert act_b["result"]["isError"] is False
            assert _group_active("blender-grp") is True

            code, deact = client.post(
                {
                    "jsonrpc": "2.0",
                    "id": 203,
                    "method": "tools/call",
                    "params": {
                        "name": "deactivate_tool_group",
                        "arguments": {"skill_name": "maya-grp", "group": "rigging"},
                    },
                }
            )
            assert code == 200
            assert deact["result"]["isError"] is False
            assert _group_active("maya-grp") is False
            assert _group_active("blender-grp") is True

    def test_rediscover_updates_rest_search_and_describe(self, tmp_path):
        """BUG-1C: server.rediscover() invalidates CatalogSource for /v1/search and /v1/describe."""
        maya_path = _write_skill(tmp_path, "maya-geo", "maya", "create_sphere")

        reg = ToolRegistry()
        server = McpHttpServer(reg, McpHttpConfig(port=0, server_name="pr11-bug1c"))
        assert server.discover(extra_paths=[maya_path]) >= 1

        with server.start() as handle:
            rest_base = handle.mcp_url().rsplit("/mcp", 1)[0]
            code, initial = _post_json(
                f"{rest_base}/v1/search",
                {"query": "create_sphere", "loaded_only": False},
            )
            assert code == 200
            assert initial["hits"][0]["summary"] == "Run create_sphere in maya"

            tools_yaml = tmp_path / "maya-geo" / "tools.yaml"
            tools_yaml.write_text(
                tools_yaml.read_text(encoding="utf-8").replace(
                    "Run create_sphere in maya",
                    "UPDATED_DESC_AFTER_REDISCOVER",
                ),
                encoding="utf-8",
            )
            assert server.rediscover(extra_paths=[maya_path]) >= 1

            code, updated = _post_json(
                f"{rest_base}/v1/search",
                {"query": "create_sphere", "loaded_only": False},
            )
            assert code == 200
            assert updated["hits"][0]["summary"] == "UPDATED_DESC_AFTER_REDISCOVER"

            code, desc = _post_json(
                f"{rest_base}/v1/describe",
                {"tool_slug": "maya.maya-geo.maya_geo__create_sphere", "include_schema": False},
            )
            assert code == 200
            assert desc["description"] == "UPDATED_DESC_AFTER_REDISCOVER"

    def test_scoped_unregister_promotes_remaining_dcc_and_cleans_dcc_list(self):
        """BUG-2A2: unregister(name, dcc_name=...) promotes surviving DCC and prunes empty DCC map."""
        reg = ToolRegistry()
        reg.register("shared_op", dcc="maya", skill_name="skill_maya", group="g1", enabled=True)
        reg.register("shared_op", dcc="blender", skill_name="skill_blender", group="g1", enabled=True)

        assert reg.get_action("shared_op")["dcc"] == "blender"
        assert set(reg.get_all_dccs()) == {"maya", "blender"}

        assert reg.unregister("shared_op", dcc_name="blender") is True
        assert reg.get_action("shared_op", dcc_name="blender") is None
        promoted = reg.get_action("shared_op")
        assert promoted is not None
        assert promoted["dcc"] == "maya"
        assert promoted["skill_name"] == "skill_maya"
        assert "blender" not in reg.get_all_dccs()
        assert reg.get_all_dccs() == ["maya"]
        assert reg.list_actions_for_dcc("blender") == []
        assert reg.list_actions_for_dcc("maya") == ["shared_op"]
        assert [a["dcc"] for a in reg.list_actions()] == ["maya"]

        assert reg.unregister("shared_op", dcc_name="maya") is True
        assert reg.get_action("shared_op") is None
        assert reg.get_all_dccs() == []
