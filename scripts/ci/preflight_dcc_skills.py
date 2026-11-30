"""Verify Skills over MCP on a live DCC endpoint or an isolated Blender host."""

from __future__ import annotations

import argparse
import base64
from contextlib import contextmanager
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import ProxyHandler
from urllib.request import Request
from urllib.request import build_opener
from uuid import uuid4

FIXTURE = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "dcc-skills-preflight"
SKILLS_EXTENSION = "io.modelcontextprotocol/skills"
CLIENT_INFO = {"name": "dcc-skills-preflight", "version": "1.0.0"}


def _require(condition, message):
    if not condition:
        raise RuntimeError(message)


class _Mcp:
    def __init__(self, url, version, *, modern):
        self.url = url
        self.version = version
        self.modern = modern
        self.session_id = None
        self.opener = build_opener(ProxyHandler({}))

    def request(self, method, params=None, *, notification=False):
        params = dict(params or {})
        headers = {"Accept": "application/json, text/event-stream", "Content-Type": "application/json"}
        if self.modern:
            headers.update({"Mcp-Protocol-Version": self.version, "Mcp-Method": method})
            params["_meta"] = {
                "io.modelcontextprotocol/protocolVersion": self.version,
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": CLIENT_INFO,
            }
            field = {"tools/call": "name", "resources/read": "uri"}.get(method)
            if field:
                headers["Mcp-Name"] = params[field]
        elif method != "initialize":
            headers["Mcp-Protocol-Version"] = self.version
            if self.session_id:
                headers["Mcp-Session-Id"] = self.session_id
        body = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notification:
            body["id"] = uuid4().hex
        request = Request(self.url, json.dumps(body).encode(), headers, method="POST")
        try:
            with self.opener.open(request, timeout=8) as response:
                if method == "initialize":
                    self.session_id = response.headers.get("Mcp-Session-Id")
                if notification:
                    _require(response.status == 202, f"{method}: expected HTTP 202")
                    return None
                if response.headers.get_content_type() == "text/event-stream":
                    reply = next(
                        (json.loads(line[5:]) for line in response if line.startswith(b"data:")),
                        {},
                    )
                else:
                    reply = json.load(response)
        except HTTPError as error:
            raise RuntimeError(f"{self.version} {method}: HTTP {error.code}: {error.read(512)!r}") from error
        _require(reply.get("jsonrpc") == "2.0" and reply.get("id") == body["id"], f"{method}: response ID mismatch")
        _require("error" not in reply, f"{self.version} {method}: {reply.get('error')}")
        result = reply["result"]
        if self.modern:
            _require(result.get("resultType") == "complete", f"{method}: expected complete result")
        return result

    def entries(self, method, key, params=None):
        params = dict(params or {})
        seen = set()
        for _ in range(64):
            result = self.request(method, params)
            yield from result[key]
            cursor = result.get("nextCursor")
            if not cursor:
                return
            _require(cursor not in seen, f"{method}: repeated pagination cursor")
            seen.add(cursor)
            params["cursor"] = cursor
        raise RuntimeError(f"{method}: exceeded 64 pages")

    def call(self, name, arguments):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        _require(not result.get("isError"), f"{name}: {result.get('content')}")
        payload = result.get("structuredContent")
        if payload is None:
            payload = json.loads(result["content"][0]["text"])
        _require(isinstance(payload, dict) and payload.get("success") is not False, f"{name}: {payload}")
        return payload


def _verify_skill(client, uri):
    info = client.request("server/discover")
    _require(client.version in info["supportedVersions"], f"Requested protocol {client.version} was not advertised")
    capabilities = info["capabilities"]
    _require("resources" in capabilities, "The endpoint does not advertise Resources")
    extension = capabilities.get("extensions", {}).get(SKILLS_EXTENSION)
    _require(isinstance(extension, dict), "The endpoint does not advertise Skills over MCP")

    skill = client.request("skills/get", {"uri": uri})["skill"]
    listed = next((entry for entry in client.entries("skills/list", "skills") if entry["uri"] == uri), None)
    _require(skill["uri"] == uri and listed == skill, "skills/get and skills/list disagree")
    name = skill["frontmatter"]["name"]
    manifest = {entry["uri"]: entry for entry in skill["resources"]}
    _require(len(manifest) == len(skill["resources"]) and uri in manifest, "Invalid or incomplete Skill manifest")
    for resource_uri, entry in manifest.items():
        resource = client.request("resources/read", {"uri": resource_uri})["contents"][0]
        _require(resource["uri"] == resource_uri, f"{resource_uri}: resource URI mismatch")
        if "text" in resource:
            data = resource["text"].encode("utf-8")
        else:
            data = base64.b64decode(resource["blob"], validate=True)
        _require(entry["size"] == len(data), f"{resource_uri}: size mismatch")
        _require(entry["digest"] == f"sha256:{hashlib.sha256(data).hexdigest()}", f"{resource_uri}: digest mismatch")
    if extension.get("directoryRead"):
        directory = uri.rsplit("/", 1)[0]
        children = client.entries("resources/directory/read", "resources", {"uri": directory})
        _require(any(child["uri"] == uri for child in children), "Directory listing did not include SKILL.md")
    return name, len(manifest)


def _call_read_only(client, skill, tool, arguments, *, activate=False):
    if activate:
        loaded = client.call("load_skill", {"skill_name": skill})
        _require(loaded.get("loaded") is True, f"Failed to load {skill}: {loaded}")
    definition = next((entry for entry in client.entries("tools/list", "tools") if entry["name"] == tool), None)
    _require(definition is not None, f"{tool} was missing from tools/list after loading {skill}")
    annotations = definition.get("annotations") or {}
    _require(
        annotations.get("readOnlyHint") is not False and annotations.get("destructiveHint") is not True,
        f"{tool} is advertised as a mutating tool",
    )
    return client.call(tool, arguments)


def _verify_endpoint(url, args):
    results = []
    for version in args.protocol or ["2026-07-28"]:
        client = _Mcp(url, version, modern=True)
        skill, files = _verify_skill(client, args.skill_uri)
        if not args.endpoint:
            _require(files == 3, f"Fixture Skill manifest contained {files} files instead of 3")
        output = _call_read_only(client, skill, args.tool, args.arguments, activate=True)
        results.append((version, files, output))
    for version in args.legacy_protocol or ["2025-11-25"]:
        client = _Mcp(url, version, modern=False)
        info = client.request(
            "initialize",
            {
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": CLIENT_INFO,
            },
        )
        _require(
            info["protocolVersion"] == version, f"Server negotiated {info['protocolVersion']} instead of {version}"
        )
        client.request("notifications/initialized", notification=True)
        results.append((version, None, _call_read_only(client, skill, args.tool, args.arguments)))
    expected = results[0][2]
    if not args.endpoint:
        _require(
            expected.get("context", {}).get("objects") == ["Camera", "Cube", "Light"],
            f"Unexpected Blender scene: {expected}",
        )
    for version, files, output in results:
        _require(output == expected, f"{version}: read-only tool output differed across protocol versions")
        print(json.dumps({"protocol": version, "verified_skill_files": files, "tool": args.tool, "status": "passed"}))


@contextmanager
def _blender_endpoint(args):
    blender = shutil.which(args.blender or "blender")
    _require(blender is not None, "Blender not found. Set --blender or add it to PATH.")
    core_path = args.core_pythonpath
    if core_path is None:
        spec = importlib.util.find_spec("dcc_mcp_core")
        _require(spec is not None and spec.origin is not None, "Install the Core wheel or pass --core-pythonpath.")
        core_path = Path(spec.origin).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix="dcc-skills-preflight-") as workspace:
        workspace = Path(workspace)
        shutil.copytree(FIXTURE / "skills", workspace / "skills", ignore=shutil.ignore_patterns("__pycache__"))
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith("DCC_MCP_")}
        env["BLENDER_USER_RESOURCES"] = str(workspace / "blender")
        cmd = [
            blender,
            "--background",
            "--factory-startup",
            "--python-exit-code",
            "1",
            "--python",
            str(FIXTURE / "host.py"),
            "--",
            str(workspace),
            str(core_path.resolve()),
        ]
        with (workspace / "blender.log").open("w+b") as log, subprocess.Popen(
            cmd,
            cwd=workspace,
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
        ) as host:
            try:
                ready = workspace / "ready.json"
                deadline = time.monotonic() + 45
                while not ready.exists() and host.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.1)
                _require(ready.exists(), "Blender did not publish its MCP endpoint")
                info = json.loads(ready.read_text(encoding="utf-8"))
                print(json.dumps(info), flush=True)
                yield info["endpoint"]
            except Exception:
                log.seek(0)
                print(log.read().decode("utf-8", errors="replace")[-4000:])
                raise
            finally:
                (workspace / "stop").touch()
                try:
                    host.wait(timeout=6)
                except subprocess.TimeoutExpired:
                    host.kill()
                    host.wait()


def _main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--blender", help="Path to a Blender executable. Defaults to Blender on PATH.")
    source.add_argument("--endpoint", help="Direct HTTP MCP URL for an already running DCC test instance.")
    parser.add_argument("--core-pythonpath", type=Path, help="Parent directory of the candidate dcc_mcp_core package.")
    parser.add_argument("--protocol", action="append", help="Required modern revision. May be repeated.")
    parser.add_argument("--legacy-protocol", action="append", help="Required handshake-era revision. May be repeated.")
    parser.add_argument("--skill-uri", default="skill://dcc-skills-preflight/SKILL.md")
    parser.add_argument("--tool", default="dcc-skills-preflight__list_scene_objects")
    parser.add_argument("--arguments", type=json.loads, default={})
    args = parser.parse_args()
    if not isinstance(args.arguments, dict):
        parser.error("--arguments must be a JSON object")
    if args.endpoint:
        endpoint = urlsplit(args.endpoint)
        if endpoint.scheme != "http" or endpoint.hostname not in {"localhost", "127.0.0.1", "::1"}:
            parser.error("--endpoint must be a loopback HTTP URL")
        _verify_endpoint(args.endpoint, args)
    else:
        with _blender_endpoint(args) as url:
            _verify_endpoint(url, args)


if __name__ == "__main__":
    _main()
