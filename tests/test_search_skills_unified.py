"""Integration tests for the unified ``search_skills`` MCP tool (issue #340).

The `search_skills` tool accepts `query`, `tags`, `dcc`, `scope`, and `limit`, and
treats an empty call as a "discovery" request that returns the top skills by
scope precedence.
"""

from __future__ import annotations

import json
from pathlib import Path
import time
import urllib.request

import pytest

try:
    from hypothesis import given
    from hypothesis import strategies as st

    _HAS_HYPOTHESIS = True
except ImportError:
    _HAS_HYPOTHESIS = False

from conftest import McpClient
import dcc_mcp_core
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry

REPO_ROOT = Path(__file__).resolve().parent.parent
EXAMPLES_SKILLS = REPO_ROOT / "examples" / "skills"


def _post(url: str, body: dict) -> dict:
    client = McpClient(url)
    _, resp = client.post(body)
    return resp


def _call_tool(url: str, name: str, arguments: dict | None = None, req_id: int = 1) -> dict:
    body = {
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments or {}},
    }
    return _post(url, body)


@pytest.fixture(scope="module")
def catalog_server():
    if not EXAMPLES_SKILLS.is_dir():
        pytest.skip("examples/skills directory not found")

    reg = ToolRegistry()
    config = McpHttpConfig(port=0, server_name="ci-search-skills-340")
    server = McpHttpServer(reg, config)
    server.discover(extra_paths=[str(EXAMPLES_SKILLS)])
    handle = server.start()
    time.sleep(0.2)
    try:
        yield handle.mcp_url()
    finally:
        handle.shutdown()


# ── Unified signature ─────────────────────────────────────────────────────


class TestSearchSkillsUnifiedSignature:
    def test_query_only(self, catalog_server):
        # Use exact skill name to bypass layer=example exclusion (PR #1398).
        resp = _call_tool(catalog_server, "search_skills", {"query": "hello-world"})
        assert resp["result"]["isError"] is False
        payload = json.loads(resp["result"]["content"][0]["text"])
        assert payload["total"] >= 1
        names = [s["name"] for s in payload["skills"]]
        assert any("hello" in n for n in names)

    def test_empty_args_is_discovery(self, catalog_server):
        resp = _call_tool(catalog_server, "search_skills", {})
        assert resp["result"]["isError"] is False
        payload = json.loads(resp["result"]["content"][0]["text"])
        assert payload["total"] >= 1
        # Every summary carries the new scope field.
        for s in payload["skills"]:
            assert "scope" in s

    def test_limit_caps_results(self, catalog_server):
        resp = _call_tool(catalog_server, "search_skills", {"limit": 1})
        assert resp["result"]["isError"] is False
        payload = json.loads(resp["result"]["content"][0]["text"])
        assert payload["total"] == 1
        assert len(payload["skills"]) == 1

    def test_dcc_filter(self, catalog_server):
        resp = _call_tool(catalog_server, "search_skills", {"dcc": "maya"})
        assert resp["result"]["isError"] is False
        payload = json.loads(resp["result"]["content"][0]["text"])
        for s in payload["skills"]:
            assert s["dcc"].lower() == "maya"

    def test_scope_filter_valid(self, catalog_server):
        # Example skills are discovered at Repo scope; this must not error.
        resp = _call_tool(catalog_server, "search_skills", {"scope": "repo"})
        assert resp["result"]["isError"] is False
        payload = json.loads(resp["result"]["content"][0]["text"])
        for s in payload["skills"]:
            assert s["scope"] == "repo"

    def test_scope_filter_invalid_returns_error(self, catalog_server):
        resp = _call_tool(catalog_server, "search_skills", {"scope": "bogus"})
        assert resp["result"]["isError"] is True

    def test_combined_filters(self, catalog_server):
        resp = _call_tool(
            catalog_server,
            "search_skills",
            {"query": "hello", "dcc": "maya", "scope": "repo", "limit": 5},
        )
        assert resp["result"]["isError"] is False


# ── Rust-level SkillCatalog binding ───────────────────────────────────────


class TestSkillCatalogPythonBinding:
    """The new `SkillCatalog.search_skills(...)` Python method (issue #340)."""

    def test_python_binding_accepts_all_args(self, tmp_path):
        from dcc_mcp_core import SkillCatalog
        from dcc_mcp_core import ToolRegistry

        reg = ToolRegistry()
        cat = SkillCatalog(reg)
        if not EXAMPLES_SKILLS.is_dir():
            pytest.skip("examples/skills directory not found")
        cat.discover([str(EXAMPLES_SKILLS)])

        results = cat.search_skills(
            query=None,
            tags=[],
            dcc=None,
            scope="repo",
            limit=3,
        )
        assert isinstance(results, list)
        assert len(results) <= 3
        for s in results:
            assert s.scope == "repo"

    def test_python_binding_rejects_invalid_scope(self, tmp_path):
        from dcc_mcp_core import SkillCatalog
        from dcc_mcp_core import ToolRegistry

        reg = ToolRegistry()
        cat = SkillCatalog(reg)
        with pytest.raises(ValueError):
            cat.search_skills(scope="bogus")


class TestSkillCatalogBatch7Consolidated:
    """Parametrized three-path coverage for SkillCatalog, SkillSummary, and bundled tool counts."""

    @staticmethod
    def _catalog(extra_paths=None):
        cat = dcc_mcp_core.SkillCatalog(dcc_mcp_core.ToolRegistry())
        cat.discover(extra_paths=extra_paths or [str(EXAMPLES_SKILLS)])
        return cat

    @pytest.mark.parametrize("dcc", ["maya", "blender", "python"])
    def test_search_skills_by_dcc_returns_only_matching_dcc(self, dcc: str) -> None:
        results = self._catalog().search_skills(dcc=dcc)
        assert isinstance(results, list)
        assert all(s.dcc == dcc for s in results)

    @pytest.mark.parametrize("query", ["maya", "diagnostics", "zzznosuchskillzzz"])
    def test_search_skills_query_contract(self, query: str) -> None:
        cat = self._catalog()
        results = cat.search_skills(query=query)
        assert isinstance(results, list)
        assert len(results) <= len(cat.list_skills())
        if query == "zzznosuchskillzzz":
            assert results == []
        else:
            assert results

    def test_list_skills_status_partition(self) -> None:
        cat = self._catalog()
        loaded = cat.list_skills(status="loaded")
        unloaded = cat.list_skills(status="unloaded")
        assert isinstance(loaded, list) and isinstance(unloaded, list)
        assert len(loaded) + len(unloaded) == len(cat.list_skills())
        assert all(s.loaded is True for s in loaded)
        assert all(s.loaded is False for s in unloaded)
        assert {s.name for s in loaded} | {s.name for s in unloaded} == {s.name for s in cat.list_skills()}

    def test_skill_summary_fields_and_repr(self) -> None:
        summaries = self._catalog().list_skills()
        assert len(summaries) > 0
        assert all(isinstance(s, dcc_mcp_core.SkillSummary) for s in summaries)
        for summary in summaries:
            assert isinstance(summary.name, str) and summary.name
            assert isinstance(summary.version, str)
            assert isinstance(summary.description, str)
            assert isinstance(summary.dcc, str)
            assert isinstance(summary.tags, list)
            assert isinstance(summary.tool_names, list)
            assert isinstance(summary.tool_count, int) and summary.tool_count >= 0
            assert summary.tool_count == len(summary.tool_names)
            assert isinstance(summary.loaded, bool)
            assert summary.name in repr(summary)
            assert "SkillSummary" in repr(summary)

    def test_load_unload_state_transitions_and_notifications(self) -> None:
        cat = self._catalog()
        target = next(
            (s for s in cat.list_skills() if not s.loaded and not (cat.get_skill_info(s.name) or {}).get("depends")),
            None,
        )
        assert target is not None
        name = target.name
        before = cat.loaded_count()
        assert cat.is_loaded(name) is False
        assert cat.get_skill_info(name)["state"] == "discovered"
        actions = cat.load_skill(name)
        try:
            assert isinstance(actions, list)
            assert cat.is_loaded(name) is True
            assert cat.loaded_count() == before + 1
            assert cat.get_skill_info(name)["state"] == "loaded"
            assert any(s.name == name and s.loaded for s in cat.list_skills(status="loaded"))
        finally:
            removed = cat.unload_skill(name)
        assert isinstance(removed, int)
        assert cat.is_loaded(name) is False
        assert cat.loaded_count() == before
        assert cat.get_skill_info(name)["state"] == "discovered"

    @pytest.mark.parametrize("unknown_skill", ["no-such-skill", ""])
    def test_unknown_skill_fail_closed(self, unknown_skill: str) -> None:
        cat = self._catalog()
        assert cat.is_loaded(unknown_skill) is False
        assert cat.get_skill_info(unknown_skill) is None
        with pytest.raises(ValueError):
            cat.load_skill(unknown_skill)
        with pytest.raises(ValueError):
            cat.unload_skill(unknown_skill)

    def test_discover_nonexistent_path_and_empty_catalog(self) -> None:
        cat = dcc_mcp_core.SkillCatalog(dcc_mcp_core.ToolRegistry())
        assert cat.loaded_count() == 0
        assert cat.list_skills() == []
        assert isinstance(cat.discover(), (int, type(None)))
        assert isinstance(cat.discover(extra_paths=["/nonexistent/path/xyz"]), (int, type(None)))
        assert isinstance(cat.list_skills(), list)
        with pytest.raises(TypeError):
            dcc_mcp_core.SkillCatalog()

    def test_bundled_skills_with_tools_yaml_report_tool_count(self) -> None:
        bundled_dir = Path(dcc_mcp_core.get_bundled_skills_dir())
        cat = dcc_mcp_core.SkillCatalog(dcc_mcp_core.ToolRegistry())
        cat.discover(extra_paths=[str(bundled_dir)])
        by_name = {s.name: s for s in cat.list_skills()}
        diag = by_name.get("dcc-diagnostics")
        assert diag is not None and diag.tool_count > 0
        assert "error_report" in diag.tool_names
        search_results = cat.search_skills(query="diagnostics", limit=10)
        assert next(r for r in search_results if r.name == "dcc-diagnostics").tool_count > 0
        for skill_dir in bundled_dir.iterdir():
            skill_md = skill_dir / "SKILL.md"
            if skill_dir.is_dir() and skill_md.is_file() and "tools.yaml" in skill_md.read_text(encoding="utf-8"):
                assert by_name[skill_dir.name].tool_count > 0


if _HAS_HYPOTHESIS:

    @given(query=st.text(min_size=1, max_size=12, alphabet="abcdefghijklmnopqrstuvwxyz"))
    def test_search_skills_query_is_subset_property(query: str) -> None:
        cat = TestSkillCatalogBatch7Consolidated._catalog()
        assert all(isinstance(s, dcc_mcp_core.SkillSummary) for s in cat.search_skills(query=query))

else:

    def test_search_skills_query_is_subset_property() -> None:
        pytest.skip("hypothesis not installed")
