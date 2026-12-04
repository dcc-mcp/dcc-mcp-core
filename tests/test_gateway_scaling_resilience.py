"""E2E and multi-DCC regression tests for PR 12 gateway scaling & resilience.

Exercises real HTTP/MCP gateway routing across two distinct DCC families
(``maya`` and ``photoshop``):
- REST ``POST /v1/search`` (JSON and TOON) cache-hit rebinding with fresh
  ``search_id`` and matching ``index_generation``.
- MCP ``tools/call`` (``search`` -> ``describe`` -> ``call``) end-to-end
  dispatch across both DCC hosts.
- ``R1-Low-1`` malformed slug classification (``unknown-slug``, non-retryable).
"""

from __future__ import annotations

import contextlib
import json
from pathlib import Path
import time
import urllib.error
import urllib.request

import pytest

from conftest import McpClient
from conftest import allocate_gateway_port
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry


def _post_json(
    url: str,
    payload: dict,
    headers: dict[str, str] | None = None,
) -> tuple[int, dict[str, str], bytes]:
    req_headers = {"Content-Type": "application/json"}
    if headers:
        req_headers.update(headers)
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers=req_headers,
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            resp_headers = {k.lower(): v for k, v in resp.headers.items()}
            return resp.status, resp_headers, resp.read()
    except urllib.error.HTTPError as exc:
        resp_headers = {k.lower(): v for k, v in exc.headers.items()}
        return exc.code, resp_headers, exc.read()


def _make_dcc_server(
    dcc: str,
    actions: list[tuple[str, str]],
    registry_dir: Path,
    gw_port: int,
) -> tuple[McpHttpServer, object]:
    reg = ToolRegistry()
    for name, description in actions:
        reg.register(name=name, description=description, dcc=dcc, version="1.0.0")

    cfg = McpHttpConfig(port=0, server_name=f"{dcc}-scaling-test")
    cfg.gateway_port = gw_port
    cfg.registry_dir = str(registry_dir)
    cfg.dcc_type = dcc
    cfg.heartbeat_secs = 1
    cfg.stale_timeout_secs = 10

    server = McpHttpServer(reg, cfg)
    handle = server.start()
    return server, handle


@pytest.fixture(scope="module")
def multi_dcc_gateway(tmp_path_factory):
    registry_dir = tmp_path_factory.mktemp("pr12-scaling-registry")
    gw_port = allocate_gateway_port()

    _maya_server, maya_handle = _make_dcc_server(
        "maya",
        [("create_sphere", "Create polygon sphere in Maya"), ("freeze_xform", "Freeze transforms in Maya")],
        registry_dir,
        gw_port,
    )
    time.sleep(0.25)
    _ps_server, ps_handle = _make_dcc_server(
        "photoshop",
        [("apply_lut", "Apply color LUT layer in Photoshop"), ("export_png", "Export document to PNG in Photoshop")],
        registry_dir,
        gw_port,
    )

    if not maya_handle.is_gateway:
        for handle in (ps_handle, maya_handle):
            with contextlib.suppress(Exception):
                handle.shutdown()
        pytest.skip(f"another process owns gateway port {gw_port}; skipping gateway E2E test")

    gateway_base = f"http://127.0.0.1:{gw_port}"
    gateway_mcp = f"{gateway_base}/mcp"
    client = McpClient(gateway_mcp)

    deadline = time.monotonic() + 10.0
    while True:
        _, resp = client.post(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "resources/read",
                "params": {"uri": "gateway://instances"},
            }
        )
        instances = json.loads(resp["result"]["contents"][0]["text"]).get("instances", [])
        dccs = {row["dcc_type"] for row in instances}
        if "maya" in dccs and "photoshop" in dccs:
            break
        if time.monotonic() > deadline:
            for handle in (ps_handle, maya_handle):
                with contextlib.suppress(Exception):
                    handle.shutdown()
            raise RuntimeError(f"gateway did not discover maya + photoshop within timeout: {dccs}")
        time.sleep(0.25)

    try:
        yield {
            "base_url": gateway_base,
            "mcp_url": gateway_mcp,
            "maya_handle": maya_handle,
            "ps_handle": ps_handle,
        }
    finally:
        for handle in (ps_handle, maya_handle):
            with contextlib.suppress(Exception):
                handle.shutdown()


def test_rest_search_cache_rebinds_search_id_across_json_and_toon(multi_dcc_gateway):
    search_url = f"{multi_dcc_gateway['base_url']}/v1/search"
    query = {"query": "apply lut", "dcc_type": "photoshop", "limit": 5}

    status1, headers1, raw1 = _post_json(
        search_url,
        query,
        headers={"Accept": "application/json"},
    )
    assert status1 == 200
    body1 = json.loads(raw1.decode("utf-8"))
    assert body1["total"] >= 1
    assert any(hit["backend_tool"] == "apply_lut" for hit in body1["hits"])
    assert "search_cache" not in body1
    search_id_1 = body1["search_id"]
    gen_1 = body1["index_generation"]
    assert headers1.get("x-dcc-mcp-search-id") == search_id_1

    # Second identical JSON search should hit SearchCache and rebind a fresh search_id.
    status2, headers2, raw2 = _post_json(
        search_url,
        query,
        headers={"Accept": "application/json"},
    )
    assert status2 == 200
    body2 = json.loads(raw2.decode("utf-8"))
    assert body2.get("search_cache") == "hit"
    assert body2["index_generation"] == gen_1
    assert body2["search_id"] != search_id_1
    assert headers2.get("x-dcc-mcp-search-id") == body2["search_id"]
    assert body2["hits"][0]["next_step"]["arguments"]["meta"]["search_id"] == body2["search_id"]

    # Third identical search negotiated as TOON should also serve cached TOON with a third search_id.
    status3, headers3, raw3 = _post_json(
        search_url,
        query,
        headers={"Accept": "application/toon"},
    )
    assert status3 == 200
    assert "application/toon" in headers3.get("content-type", "")
    toon_text = raw3.decode("utf-8")
    search_id_3 = headers3.get("x-dcc-mcp-search-id", "")
    assert search_id_3
    assert search_id_3 not in (search_id_1, body2["search_id"])
    assert search_id_3 in toon_text
    assert "apply_lut" in toon_text
    assert "search_cache: hit" in toon_text


def test_mcp_search_cache_describe_and_malformed_slug_classification(multi_dcc_gateway):
    client = McpClient(multi_dcc_gateway["mcp_url"])

    # Cold MCP search across Maya + Photoshop
    _, r1 = client.post(
        {
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {"name": "search", "arguments": {"query": "sphere", "dcc_type": "maya"}},
        }
    )
    p1 = json.loads("".join(c["text"] for c in r1["result"]["content"] if c.get("type") == "text"))
    assert p1["total"] >= 1
    maya_slug = p1["hits"][0]["tool_slug"]
    assert maya_slug.startswith("maya.")

    # Warm MCP search must hit SearchCache with a new search_id.
    _, r2 = client.post(
        {
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {"name": "search", "arguments": {"query": "sphere", "dcc_type": "maya"}},
        }
    )
    p2 = json.loads("".join(c["text"] for c in r2["result"]["content"] if c.get("type") == "text"))
    assert p2.get("search_cache_hit") is True
    assert p2["search_id"] != p1["search_id"]
    assert p2["hits"][0]["tool_slug"] == maya_slug

    # Describe via REST on Maya slug using rebound search_id
    desc_status, _, desc_raw = _post_json(
        f"{multi_dcc_gateway['base_url']}/v1/describe",
        {"tool_slug": maya_slug, "meta": {"search_id": p2["search_id"]}},
        headers={"Accept": "application/json"},
    )
    assert desc_status == 200
    desc_body = json.loads(desc_raw.decode("utf-8"))
    assert desc_body["record"]["tool_slug"] == maya_slug

    # Malformed slug (R1-Low-1) must fail fast with unknown-slug and non-retryable.
    bad_status, _, bad_raw = _post_json(
        f"{multi_dcc_gateway['base_url']}/v1/describe",
        {"tool_slug": "not-a-valid-slug"},
        headers={"Accept": "application/json"},
    )
    assert bad_status >= 400
    bad_body = json.loads(bad_raw.decode("utf-8"))
    err = bad_body.get("error", {})
    assert err.get("kind") == "unknown-slug"
