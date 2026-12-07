"""Wire tests for DCC FileRef publication through the production Gateway."""

from __future__ import annotations

import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from contextlib import contextmanager
import errno
import json
import os
import socket
import sqlite3
import subprocess
import time
from urllib.error import HTTPError
from urllib.request import Request
from urllib.request import urlopen
from uuid import uuid4

import pytest

from conftest import McpClient
from conftest import allocate_gateway_port
from conftest import wait_tcp_reachable
from conftest import wait_tcp_unreachable
from dcc_mcp_core import McpHttpConfig
from dcc_mcp_core import McpHttpServer
from dcc_mcp_core import ToolRegistry
from dcc_mcp_core import artefact_put_bytes
from dcc_mcp_core.result_envelope import ToolResultEnvelope


@contextmanager
def running_server(args, port):
    process = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        assert wait_tcp_reachable("127.0.0.1", port, budget=15), process.poll()
        yield
    finally:
        process.terminate()
        process.wait(timeout=10)


@contextmanager
def gateway(registry_dir, port):
    """Exercise the supplied server binary, or the Gateway built into the test wheel."""
    base = f"http://127.0.0.1:{port}"
    binary = os.environ.get("DCC_MCP_SERVER_BIN")
    if binary:
        args = [
            binary,
            "gateway",
            "--port",
            str(port),
            "--remote-port",
            "0",
            "--registry-dir",
            str(registry_dir),
            "--no-admin",
            "true",
            "--gateway-persist",
            "true",
        ]
        with running_server(args, port):
            yield base
    else:
        config = McpHttpConfig(port=0, server_name="review-gateway")
        config.dcc_type = "studio"
        config.registry_dir = str(registry_dir)
        config.gateway_port = port
        server = McpHttpServer(ToolRegistry(), config)
        handle = server.start()
        try:
            assert handle.is_gateway
            yield base
        finally:
            handle.shutdown()
            del handle, server
            wait_tcp_unreachable("127.0.0.1", port, budget=10)


def rpc(client, method, params=None):
    status, response = client.post({"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}})
    assert status == 200 and "error" not in response, response
    return response["result"]


def post(base, endpoint, body):
    request = Request(
        base + "/v1/" + endpoint,
        data=json.dumps(body).encode(),
        headers={
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    with urlopen(request, timeout=15) as response:
        return json.load(response)


def capabilities(base):
    hits = post(base, "search", {"dcc_type": "gateway", "query": "artefact_publication"})["hits"]
    slugs = {hit["tool_slug"].split("__")[-1]: hit["tool_slug"] for hit in hits}
    assert set(slugs) == {"publish", "read", "list"}, hits
    for name, slug in slugs.items():
        tool = post(base, "describe", {"tool_slug": slug})["tool"]
        assert tool["name"] == "artefact_publication__" + name
        assert tool["annotations"]["readOnlyHint"] == (name != "publish")
        assert tool["inputSchema"]["properties"]
    return slugs


def invoke(base, slug, **arguments):
    result = post(base, "call", {"tool_slug": slug, "arguments": arguments})
    assert not result["isError"], result
    return result["structuredContent"]


def start_producer(stack, root, port, dcc, name, mime, data, job_id):
    config = McpHttpConfig(port=0, server_name=f"{dcc}-outputs")
    config.dcc_type = dcc
    config.registry_dir = str(root)
    config.gateway_port = port
    config.enable_artefact_resources = True
    config.bare_tool_names = True
    registry = ToolRegistry()
    registry.register("emit_output", dcc=dcc)
    server = McpHttpServer(registry, config)

    def emit(_args):
        ref = artefact_put_bytes(
            data, mime=mime, display_name=name, producer_job_id=job_id, tool_call_id=dcc + "-review"
        )
        return ToolResultEnvelope.ok(
            "Output ready.",
            file_refs=[
                {
                    "uri": ref.uri,
                    "digest": ref.digest,
                    "size_bytes": ref.size_bytes,
                    "mime": ref.mime,
                    "producer_job_id": ref.producer_job_id,
                    "tool_call_id": ref.tool_call_id,
                }
            ],
        ).to_dict()

    server.register_handler("emit_output", emit)
    handle = server.start()
    stack.callback(handle.shutdown)
    result = rpc(McpClient(handle.mcp_url()), "tools/call", {"name": "emit_output", "arguments": {}})[
        "structuredContent"
    ]
    assert result["success"], result
    return handle.instance_id, result["context"]["file_refs"][0]


def read_url(url):
    with urlopen(url, timeout=5) as response:
        return response.geturl(), response.headers, response.read()


def wait_for_gateway_rebind(port):
    # Gateway election uses an exclusive bind. A closed listener can still
    # have accepted connections in TIME_WAIT on Linux.
    deadline = time.monotonic() + 90
    while True:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            try:
                probe.bind(("127.0.0.1", port))
                return
            except OSError as exc:
                if exc.errno != errno.EADDRINUSE or time.monotonic() >= deadline:
                    raise
        time.sleep(0.25)


def test_file_refs_review_history_and_offline_recovery(tmp_path):
    root = tmp_path / "registry"
    port = allocate_gateway_port()
    png = base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMQiwsDAAFYAMtxgDMZAAAAAElFTkSuQmCC"
    )
    qc = b'{"missing_uvs":0}'
    render_job, qc_job = str(uuid4()), str(uuid4())
    with gateway(root, port) as base, ExitStack() as producers:
        client = McpClient(base + "/mcp")
        advertised = {t["name"] for t in rpc(client, "tools/list")["tools"]}
        assert {"search", "describe"} <= advertised
        assert not any(name.startswith("artefact_publication__") for name in advertised)
        tools = capabilities(base)
        maya_id, frame = start_producer(producers, root, port, "maya", "frame.png", "image/png", png, render_job)
        blender_id, report = start_producer(producers, root, port, "blender", "qc.json", "application/json", qc, qc_job)
        # Use the URI returned by the gateway for one host and a raw tool FileRef for the other.
        deadline = time.monotonic() + 8
        while True:
            rows = rpc(client, "resources/list")["resources"]
            qualified = [
                r["uri"]
                for r in rows
                if r.get("_instance_id") == blender_id and r["uri"].endswith(report["uri"].split("://")[1])
            ]
            if qualified:
                break
            assert time.monotonic() < deadline, rows
            time.sleep(0.1)
        first = invoke(
            base,
            tools["publish"],
            title="Hero <lighting>",
            project_id="show-A",
            job_id="review-1",
            instance_id=maya_id,
            files={"frames/hero.png": frame, "qc.json": dict(report, uri=qualified[0])},
        )
        assert first["files"]["frames/hero.png"]["instance_id"] == maya_id
        assert first["files"]["qc.json"]["source_uri"] == qualified[0]
        version1 = read_url(first["version_url"])[2]
        assert b"Hero &lt;lighting&gt;" in version1 and b'src="frames/hero.png"' in version1
        shared = {"title": "Lighting approved", "html": "<h1>Approved</h1>", "id": first["id"], "expected_version": 1}
        for bad_files in (
            {"bad.bin": dict(frame, digest="sha256:" + "0" * 64)},
            {"bad.bin": frame},
            {"bad.bin": dict(frame, instance_id=maya_id, size_bytes=99)},
            {"bad.bin": "file:///scene.usd"},
        ):
            with pytest.raises(HTTPError):
                invoke(base, tools["publish"], files=bad_files, **shared)
        assert invoke(base, tools["read"], id=first["id"])["version"] == 1
        second = invoke(base, tools["publish"], files={"qc.json": None}, job_id="review-2", **shared)
        assert second["url"] == first["url"] and second["version_url"] != first["version_url"]
        assert second["files"]["frames/hero.png"]["digest"] == frame["digest"]
        assert "qc.json" not in second["files"]
        other = invoke(base, tools["publish"], title="Other", html="<h1>Approved</h1>", project_id="show-B")
        assert other["id"] != first["id"]

    wait_for_gateway_rebind(port)
    with gateway(root, port) as base:
        tools = capabilities(base)
        assert invoke(base, tools["read"], id=first["id"], version=1) == first
        via_mcp = rpc(
            McpClient(base + "/mcp"),
            "tools/call",
            {"name": "call", "arguments": {"tool_slug": tools["read"], "arguments": {"id": first["id"], "version": 1}}},
        )
        assert not via_mcp.get("isError")
        payload = json.loads(via_mcp["content"][0]["text"])
        assert payload.get("structuredContent", payload)["version_url"] == first["version_url"]
        by_project = invoke(base, tools["list"], project_id="show-A")["publications"]
        assert [r["version_url"] for r in by_project] == [second["version_url"]]
        for job in ("review-1", qc_job, render_job):
            rows = invoke(base, tools["list"], project_id="show-A", job_id=job)["publications"]
            assert [r["version_url"] for r in rows] == [first["version_url"]]
            assert invoke(base, tools["list"], project_id="show-B", job_id=job)["publications"] == []
        history = invoke(base, tools["list"], id=first["id"], limit=1)
        assert history["publications"][0]["version"] == 2
        tail = invoke(base, tools["list"], id=first["id"], limit=1, before=history["next_cursor"])
        assert tail["publications"][0]["version"] == 1 and tail["next_cursor"] is None
        assert read_url(first["url"])[0] == second["version_url"]
        assert read_url(first["version_url"])[2] == version1
        for url, expected in ((first["version_url"] + "qc.json", qc), (second["version_url"] + "frames/hero.png", png)):
            _, headers, body = read_url(url)
            assert headers["X-Content-Type-Options"] == "nosniff" and "sandbox" in headers["Content-Security-Policy"]
            assert body == expected
        with pytest.raises(HTTPError, match="404"):
            read_url(second["version_url"] + "qc.json")
        result = rpc(McpClient(base + "/mcp"), "resources/read", {"uri": first["files"]["qc.json"]["uri"]})
        assert base64.b64decode(result["contents"][0]["blob"]) == qc
        filtered_url = base + "/reviews/?project_id=show-A&job_id=review-1"
        actual_url, _, html = read_url(base + "/reviews?project_id=show-A&job_id=review-1")
        assert actual_url == filtered_url
        assert first["version_path"].encode() in html and second["version_path"].encode() not in html
        assert b"Lighting approved" in read_url(base + "/reviews/?project_id=show-A&job_id=")[2]
        with sqlite3.connect(root / "publications.sqlite3") as db:
            assert db.execute("SELECT count(*) FROM bodies").fetchone() == (4,)


def test_publish_report_file_as_page_and_download_original(tmp_path):
    port = allocate_gateway_port()
    report = b'<h1>Export validation</h1><a href="report.html">Original report</a>'
    job = str(uuid4())
    with gateway(tmp_path, port) as base, ExitStack() as producers:
        owner, ref = start_producer(producers, tmp_path, port, "blender", "report.html", "text/html", report, job)
        client = McpClient(base + "/mcp")
        binary = os.environ.get("DCC_MCP_SERVER_BIN")
        if binary:
            # Serve the tool's existing FileRef from the standalone per-DCC runtime.
            producers.close()
            producer_port = allocate_gateway_port()
            args = [
                binary,
                "serve",
                "--app",
                "blender",
                "--mcp-port",
                str(producer_port),
                "--no-auto-gateway",
                "--enable-artefact-resources",
                "--registry-dir",
                str(tmp_path),
                "--no-log-file",
            ]
            producers.enter_context(running_server(args, producer_port))
        deadline = time.monotonic() + 15
        while True:
            sources = [
                row["_instance_id"]
                for row in rpc(client, "resources/list")["resources"]
                if row.get("_instance_id")
                and row["uri"].endswith(ref["uri"].split("://")[1])
                and (not binary or row["_instance_id"] != owner)
            ]
            if sources:
                break
            assert time.monotonic() < deadline
            time.sleep(0.1)
        tools = capabilities(base)
        source = dict(ref, instance_id=sources[0])
        review = invoke(
            base, tools["publish"], title="Export validation", files={"index.html": source, "report.html": source}
        )
        assert review["job_id"] == job
        _, headers, body = read_url(review["version_url"])
        assert headers["Content-Type"].startswith("text/html") and body == report
        origin_policy, path_policy = headers["Content-Security-Policy"].split(", ")
        assert "sandbox allow-downloads" in origin_policy and "img-src 'self' data:" in origin_policy
        assert f"img-src *:*{review['version_path']} data:" in path_policy
        _, headers, body = read_url(review["version_url"] + "report.html")
        assert headers["Content-Disposition"] == 'attachment; filename="report.html"'
        assert headers["Content-Type"] == "application/octet-stream" and body == report
        assert [r["id"] for r in invoke(base, tools["list"], job_id=job)["publications"]] == [review["id"]]


def test_concurrent_publish_and_retry(tmp_path):
    with gateway(tmp_path, allocate_gateway_port()) as base:
        tools = capabilities(base)
        id = uuid4().hex
        create = {"id": id, "expected_version": 0, "title": "Review", "html": "<p>First</p>"}
        invoke(base, tools["publish"], **create)
        with pytest.raises(HTTPError, match="409"):
            invoke(base, tools["publish"], **create)

        def update(title):
            try:
                return invoke(base, tools["publish"], **dict(create, title=title, expected_version=1))["version"]
            except HTTPError as exc:
                return exc.code

        with ThreadPoolExecutor(max_workers=2) as pool:
            assert sorted(pool.map(update, ["Review A", "Review B"])) == [2, 409]
        assert invoke(base, tools["read"], id=id)["version"] == 2
        with pytest.raises(HTTPError):
            invoke(base, tools["publish"], title="Oversize", html="a" * (512 * 1024 + 1))
        with pytest.raises(HTTPError):
            invoke(base, tools["publish"], title="Path", files={"../frame.png": "artefact://sha256/" + "0" * 64})
        assert len(invoke(base, tools["list"])["publications"]) == 1
