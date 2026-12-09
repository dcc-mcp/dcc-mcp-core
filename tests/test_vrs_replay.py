"""Unit tests for the VRS HTTP replayer (scripts/vrs_replay.py)."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import sys

import pytest


def _load_replay_module():
    root = Path(__file__).resolve().parents[1]
    path = root / "scripts" / "vrs_replay.py"
    spec = importlib.util.spec_from_file_location("vrs_replay", path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules["vrs_replay"] = mod
    spec.loader.exec_module(mod)
    return mod


def test_json_subset_match_nested():
    vr = _load_replay_module()
    big = {"output": {"success": True, "message": "ok"}, "slug": "x"}
    assert vr._json_subset_match(big, {"output": {"success": True}})
    assert not vr._json_subset_match(big, {"output": {"success": False}})


def test_get_by_pointer():
    vr = _load_replay_module()
    data = {"hits": [{"tool_slug": "maya.abcdef01.maya_scripting__execute_python"}], "total": 1}
    assert vr._get_by_pointer(data, "/hits/0/tool_slug") == "maya.abcdef01.maya_scripting__execute_python"


def test_substitute_captures():
    vr = _load_replay_module()
    body = {"tool_slug": "{{capture:slug}}", "arguments": {"code": "1"}}
    out = vr._substitute_captures(body, {"slug": "maya.abc.maya_scripting__execute_python"})
    assert out["tool_slug"] == "maya.abc.maya_scripting__execute_python"


def test_substitute_captures_in_headers():
    vr = _load_replay_module()
    headers = {"X-Request-Id": "{{capture:request_id}}"}
    out = vr._substitute_captures(headers, {"request_id": "req-123"})
    assert out["X-Request-Id"] == "req-123"


def test_check_expect_any_one_matches():
    vr = _load_replay_module()
    raw = json.dumps({"output": {"success": False}})
    parsed = json.loads(raw)
    err = vr._check_expect_any(
        200,
        raw,
        parsed,
        {},
        [
            {"status": 404},
            {"status": 200, "json_subset": {"output": {"success": False}}},
        ],
    )
    assert err is None


def test_json_any_of_rejects_all_optional_branches():
    """Each json_any_of branch must pin a real result, not only optional checks."""
    vr = _load_replay_module()
    raw = json.dumps({"result": {}})
    parsed = json.loads(raw)
    err = vr._check_expect(
        200,
        raw,
        parsed,
        {},
        {
            "json_any_of": [
                {
                    "status": 200,
                    "json_value_at_if_present": {"pointer": "/result/success", "equals": False},
                    "json_text_at_if_present": {"pointer": "/result/content/0/text", "subset": {"success": False}},
                }
            ]
        },
    )
    assert err is not None
    assert "no complete branch matched" in err


def test_check_expect_body_contains_all():
    vr = _load_replay_module()
    raw = '{"instances":[{"port":0,"status":"booting"}]}'
    err = vr._check_expect(
        200,
        raw,
        json.loads(raw),
        {},
        {"status": 200, "body_contains_all": ['"port":0', '"status":"booting"']},
    )
    assert err is None


def test_check_expect_body_not_contains():
    vr = _load_replay_module()
    raw = '{"headers":{"Authorization":"<redacted>"}}'
    parsed = json.loads(raw)
    assert vr._check_expect(200, raw, parsed, {}, {"body_not_contains": "Bearer "}) is None
    assert vr._check_expect(200, raw, parsed, {}, {"body_not_contains": ["Bearer ", "secret"]}) is None
    err = vr._check_expect(200, raw, parsed, {}, {"body_not_contains": ["Bearer ", "redacted"]})
    assert err is not None
    assert "redacted" in err


def _write_trace(tmp_path, steps):
    path = tmp_path / "trace.jsonl"
    path.write_text("\n".join(json.dumps(step) for step in steps), encoding="utf-8")
    return str(path)


def _capture_then_assert_trace(assert_id):
    """Build a trace that captures an instance id, then asserts on that row."""
    return [
        {
            "id": "capture_first_instance",
            "http": {"method": "GET", "path": "/v1/instances"},
            "expect": {"status": 200},
            "capture": {"json_pointer": "/instances/0/instance_id", "as": "iid"},
        },
        {
            "id": "readyz_explains_every_row",
            "http": {"method": "GET", "path": "/v1/readyz"},
            "expect_any": [
                {"status": 200, "json_subset": {"instances": [{"instance_id": assert_id}]}},
            ],
        },
    ]


def test_expect_any_substitutes_captures_end_to_end(tmp_path, monkeypatch):
    """A capture used inside `expect_any` must match the live value (#4209).

    Regression: `_substitute_captures` only ran over request body/headers, so
    the literal `{{capture:iid}}` token was compared against the real UUID and
    the step failed even for a perfectly healthy instance. `--dry-run` cannot
    catch this because it never evaluates assertions.
    """
    vr = _load_replay_module()
    instance_id = "0f7a2b31-1111-4222-8333-444455556666"

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/instances":
            payload = {"total": 1, "instances": [{"instance_id": instance_id}]}
        else:
            payload = {
                "instances": [
                    {
                        "instance_id": instance_id,
                        "readiness": {"process": True, "dcc": True},
                    }
                ]
            }
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)

    trace = _write_trace(tmp_path, _capture_then_assert_trace("{{capture:iid}}"))
    assert vr.run_trace("http://127.0.0.1:1", trace, dry_run=False, verbose=False) == 0

    # Negative control: an id that is not the captured one must still fail,
    # otherwise the assertion above is vacuous.
    other = _write_trace(tmp_path, _capture_then_assert_trace("not-the-captured-id"))
    assert vr.run_trace("http://127.0.0.1:1", other, dry_run=False, verbose=False) == 1


def test_expect_substitutes_captures_end_to_end(tmp_path, monkeypatch):
    """The single-`expect` branch is substituted too, not just `expect_any`."""
    vr = _load_replay_module()
    slug = "blender.abcdef01.blender_scene__create_cube"

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": slug}]}
        else:
            # The captured slug must reach the request path as well.
            assert path == f"/v1/describe?tool_slug={slug}", path
            payload = {"tool": {"tool_slug": slug}, "record": {"has_schema": True}}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)

    trace = _write_trace(
        tmp_path,
        [
            {
                "id": "search",
                "http": {"method": "POST", "path": "/v1/search", "json": {"query": "cube"}},
                "expect": {"status": 200},
                "capture": {"json_pointer": "/hits/0/tool_slug", "as": "slug"},
            },
            {
                "id": "describe",
                "http": {"method": "GET", "path": "/v1/describe?tool_slug={{capture:slug}}"},
                "expect": {
                    "status": 200,
                    "json_subset": {"record": {"has_schema": True}},
                    "body_contains": "{{capture:slug}}",
                },
            },
        ],
    )
    assert vr.run_trace("http://127.0.0.1:1", trace, dry_run=False, verbose=False) == 0


def test_skip_preflight_body_not_contains(monkeypatch):
    vr = _load_replay_module()

    def fake_request(*_args, **_kwargs):
        return 200, '{"instances":[]}', {"instances": []}, {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    assert (
        vr._run_skip_preflight(
            "http://127.0.0.1:1",
            {
                "http": {"method": "GET", "path": "/v1/debug/instances?view=all"},
                "skip_when": {"body_not_contains": '"port":0'},
            },
            1.0,
        )
        == "skip"
    )


def test_skip_preflight_http_failure_is_not_a_skip(monkeypatch):
    """P2: a failed preflight request must fail the replay, not skip it."""
    vr = _load_replay_module()
    calls = []

    def fake(base, method, path, body, headers, timeout):
        calls.append(path)
        return 503, '{"detail":"unavailable"}', {"detail": "unavailable"}, {}

    monkeypatch.setattr(vr, "_do_request", fake)
    spec = {
        "http": {"method": "POST", "path": "/v1/search", "json": {"query": "schema:result_type"}},
        "skip_when": {"json_pointer": "/total", "equals": 0},
    }
    assert vr._run_skip_preflight("http://gateway.invalid", spec, 1.0) == "error"

    # Both checked-in traces must exit nonzero when their preflight fails,
    # instead of reporting a false pass before any step executes.
    repo_root = Path(__file__).resolve().parents[1]
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        calls.clear()
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name
        assert calls == ["/v1/search"], name


def test_json_text_at_decodes_embedded_document():
    """A JSON document nested inside a string field must be decoded before matching."""
    vr = _load_replay_module()
    raw = json.dumps({"result": {"content": [{"type": "text", "text": '{"context":{"output":"{\\"a\\": 1}"}}'}]}})
    parsed = json.loads(raw)
    expect = {
        "json_text_at": {
            "pointer": "/result/content/0/text",
            "subset": {"context": {"output": '{"a": 1}'}},
        }
    }
    assert vr._check_expect(200, raw, parsed, {}, expect) is None
    wrong = {"json_text_at": {"pointer": "/result/content/0/text", "subset": {"context": {"output": "{}"}}}}
    assert vr._check_expect(200, raw, parsed, {}, wrong) is not None


def test_json_text_at_rejects_non_json_and_non_string():
    """Malformed or missing embedded JSON must fail instead of silently passing."""
    vr = _load_replay_module()
    raw = json.dumps({"result": {"content": [{"type": "text", "text": "not json"}]}})
    parsed = json.loads(raw)
    expect = {"json_text_at": {"pointer": "/result/content/0/text", "equals": {"a": 1}}}
    assert vr._check_expect(200, raw, parsed, {}, expect) is not None
    missing = json.dumps({"result": {"content": [{"type": "text", "text": "{}"}]}})
    err = vr._check_expect(
        200,
        missing,
        json.loads(missing),
        {},
        {"json_text_at": {"pointer": "/result/content/99/text", "equals": {}}},
    )
    assert err is not None


def test_text_envelope_diagnostic_must_come_from_the_envelope():
    """P2: a diagnostic in _meta or a sibling field must not validate a text error."""
    vr = _load_replay_module()
    expect = {
        "json_text_at": {"pointer": "/result/content/0/text", "contains_all": ["invalid syntax"]},
    }
    # The diagnostic only appears in unrelated metadata: this must fail.
    bad = {"success": False, "error": "SyntaxError", "message": "generic failure", "_meta": {"note": "invalid syntax"}}
    parsed = {"result": {"content": [{"type": "text", "text": json.dumps(bad)}]}}
    raw = json.dumps(parsed)
    assert vr._check_expect(200, raw, parsed, {}, expect) is not None
    # The envelope's own message or traceback carries the diagnostic: accept.
    for good in (
        {"success": False, "error": "SyntaxError", "message": "SyntaxError: invalid syntax"},
        {"success": False, "error": "SyntaxError", "context": {"traceback": "SyntaxError: invalid syntax"}},
    ):
        parsed = {"result": {"content": [{"type": "text", "text": json.dumps(good)}]}}
        assert vr._check_expect(200, json.dumps(parsed), parsed, {}, expect) is None


def test_text_if_present_rejects_malformed_value_pointers():
    """P2: malformed optional pointers return a clear error instead of raising TypeError."""
    vr = _load_replay_module()
    raw = json.dumps({"result": {"content": [{"type": "text", "text": "{}"}]}})
    parsed = json.loads(raw)
    expect = {
        "json_text_at_if_present": {
            "pointer": "/result/content/0/text",
            "value_pointers": [None],
        }
    }
    err = vr._check_expect(200, raw, parsed, {}, expect)
    assert err is not None and "value_pointers" in err


def test_step_base_url_override_and_capture_transform(tmp_path, monkeypatch):
    """A step may target a captured host origin and derive origin from a URL."""
    vr = _load_replay_module()
    seen = []

    def fake_request(base, method, path, body, headers, timeout):
        seen.append((base, path))
        payload = {"mcp_url": "http://host.invalid:1234/mcp"} if path == "/v1/context" else {"ok": True}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    trace = _write_trace(
        tmp_path,
        [
            {
                "id": "discover",
                "http": {"method": "GET", "path": "/v1/context"},
                "expect": {"status": 200},
                "captures": [
                    {"json_pointer": "/mcp_url", "as": "url"},
                    {"json_pointer": "/mcp_url", "as": "origin", "transform": "origin"},
                ],
            },
            {
                "id": "direct",
                "http": {"base_url": "{{capture:origin}}", "method": "POST", "path": "/mcp", "json": {}},
                "expect": {"status": 200, "json_subset": {"ok": True}},
            },
        ],
    )
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0
    assert seen == [
        ("http://gateway.invalid", "/v1/context"),
        ("http://host.invalid:1234", "/mcp"),
    ]


def test_script_json_traces_fail_on_error_envelopes(tmp_path, monkeypatch):
    """Negative control: the JSON contract traces must not pass on pure errors.

    The original traces used assertions such as ``body_contains: "success"``
    and ``expect_any`` with 502 alternatives, which matched error responses.
    Replaying them against a backend that only emits errors must fail.
    """
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 1,
                "hits": [{"tool_slug": "maya.abc.maya_scripting__execute_python", "has_schema": True}],
            }
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "maya_scripting__execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid:1234/tunnel/one/mcp"}
        elif "/tunnel/one/mcp" in base:
            # Direct MCP calls use the captured full endpoint with an empty
            # path; a pure JSON-RPC error must fail the replay.
            error = {
                "jsonrpc": "2.0",
                "id": 1,
                "error": {"code": -32602, "message": "bad result_type parameter"},
            }
            raw = json.dumps(error)
            return 200, raw, error, {}
        else:
            # Gateway /v1/call returns success:false — the old expect_any
            # accepted this as a pass.
            error = {"success": False, "error": "backend-error"}
            raw = json.dumps(error)
            return 200, raw, error, {}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_script_json_traces_pass_on_contract_compliant_host(tmp_path, monkeypatch):
    """Positive control: the strict traces still pass when the host emits real JSON values."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
                "isError": False,
            },
        }

    def result_for(code, arguments=None):
        arguments = arguments or {}
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": "SyntaxError",
                "context": {
                    "error_type": "SyntaxError",
                    "traceback": "Traceback ...\nSyntaxError: invalid syntax\n",
                },
            }
        if arguments.get("result_type") == "NONE":
            return {"success": True, "error": None, "context": {"output": "", "result": ""}}
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        if code == "None":
            return {"success": True, "error": None, "context": {"output": "null", "result": None}}
        if code == "'ok'":
            return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        value = {"label": "中文", "ok": True, "items": [1, None]}
        return {
            "success": True,
            "error": None,
            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
        }

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 1,
                "hits": [{"tool_slug": "maya.abc.maya_scripting__execute_python", "has_schema": True}],
            }
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "maya_scripting__execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid:1234/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            is_direct = "/tunnel/one/mcp" in base
            payload = envelope(result_for(code, arguments)) if is_direct else result_for(code, arguments)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name


def test_json_subset_fails_on_non_json_body():
    """P1: an HTML or empty body must fail json_subset, not pass vacuously."""
    vr = _load_replay_module()
    html = "<html><body>502 Bad Gateway</body></html>"
    expect = {"status": 200, "json_subset": {"success": True}}
    err = vr._check_expect(200, html, None, {}, expect)
    assert err is not None
    assert "non-JSON" in err
    # A legitimate JSON null body is still parseable and fails on value, not parse.
    err = vr._check_expect(200, "null", None, {}, expect)
    assert err is not None
    assert "mismatch" in err


def test_direct_endpoint_preserves_path_prefix(tmp_path, monkeypatch):
    """P2: a captured tunnel URL must be used whole, not reduced to its origin."""
    vr = _load_replay_module()
    seen = []

    def fake_request(base, method, path, body, headers, timeout):
        seen.append(base + path)
        payload = {"mcp_url": "http://host.invalid/tunnel/one/mcp"} if path == "/v1/context" else {"ok": True}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    trace = _write_trace(
        tmp_path,
        [
            {
                "id": "discover",
                "http": {"method": "GET", "path": "/v1/context"},
                "expect": {"status": 200},
                "capture": {"json_pointer": "/mcp_url", "as": "endpoint"},
            },
            {
                "id": "direct",
                "http": {"base_url": "{{capture:endpoint}}", "method": "POST", "json": {}},
                "expect": {"status": 200, "json_subset": {"ok": True}},
            },
        ],
    )
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0
    assert seen == ["http://gateway.invalid/v1/context", "http://host.invalid/tunnel/one/mcp"]


def test_script_json_traces_fail_on_wrong_results_and_html(tmp_path, monkeypatch):
    """P2/neg control: wrong result values or HTML 200 bodies must fail both traces."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 1,
                "hits": [{"tool_slug": "maya.abc.maya_scripting__execute_python", "has_schema": True}],
            }
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "maya_scripting__execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}},
                },
            }
        elif path == "/v1/context":
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            # Success envelope with a structurally wrong result and no syntax detail.
            wrong = {"success": True, "error": None, "context": {"output": "{}", "result": "wrong"}}
            raw = json.dumps(wrong)
            if base.endswith("/tunnel/one/mcp"):
                wrong = {"jsonrpc": "2.0", "id": 1, "result": wrong}
                raw = json.dumps(wrong)
            return 200, raw, json.loads(raw), {}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_gateway_trace_fails_on_html_200_responses(tmp_path, monkeypatch):
    """P1 neg control: five HTTP 200 HTML error pages must fail the gateway trace."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-gateway.jsonl")

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 1,
                "hits": [{"tool_slug": "maya.abc.maya_scripting__execute_python", "has_schema": True}],
            }
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "maya_scripting__execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}},
                },
            }
        else:
            html = "<html><body>502 Bad Gateway</body></html>"
            return 200, html, None, {}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_json_subset_rejects_number_for_boolean():
    """P2: Python's True == 1 must not let a numeric value satisfy a boolean expectation."""
    vr = _load_replay_module()
    raw = json.dumps({"context": {"result": {"ok": 1, "yes": 0}}})
    parsed = json.loads(raw)
    assert vr._json_subset_match(parsed, {"context": {"result": {"ok": True}}}) is False
    assert vr._json_subset_match(parsed, {"context": {"result": {"yes": False}}}) is False
    # Correct booleans still match.
    good = json.loads('{"context":{"result":{"ok":true,"yes":false}}}')
    assert vr._json_subset_match(good, {"context": {"result": {"ok": True, "yes": False}}})
    # Numbers still match numbers.
    assert vr._json_subset_match(parsed, {"context": {"result": {"ok": 1}}})


def test_direct_trace_uses_mcp_2026_envelope_and_name_header():
    """P1: every direct MCP tools/call step must carry the 2026-07-28 request fields."""
    repo_root = Path(__file__).resolve().parents[1]
    trace = repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl"
    records = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines() if line.strip()]
    calls = [r for r in records if r.get("http", {}).get("headers", {}).get("Mcp-Method") == "tools/call"]
    assert len(calls) >= 5
    for step in calls:
        headers = step["http"]["headers"]
        params = step["http"]["json"]["params"]
        assert headers.get("Mcp-Protocol-Version") == "2026-07-28"
        assert headers.get("Mcp-Method") == "tools/call"
        assert headers.get("Mcp-Name") == "{{capture:tool_name}}"
        assert params["_meta"]["io.modelcontextprotocol/protocolVersion"] == "2026-07-28"
        assert params["_meta"]["io.modelcontextprotocol/clientCapabilities"] == {}


def test_traces_exercise_none_and_value_result_modes():
    """P2: the shared fixture's NONE and legacy VALUE modes must be replayed on both paths."""
    repo_root = Path(__file__).resolve().parents[1]
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = repo_root / "tests" / "vrs" / "traces" / name
        records = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines() if line.strip()]
        bodies = [json.dumps(r.get("http", {}).get("json", {})) for r in records]
        assert any('"result_type": "NONE"' in b or '"result_type":"NONE"' in b for b in bodies), name
        assert any('"result_type": "VALUE"' in b or '"result_type":"VALUE"' in b for b in bodies), name


def test_json_text_at_equals_distinguishes_bool_from_number():
    """P2: decoded text comparison must not let numeric 1 satisfy boolean true."""
    vr = _load_replay_module()
    payload = {"label": "中文", "ok": 1, "items": [1, None]}
    raw = json.dumps({"result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]}})
    parsed = json.loads(raw)
    expect = {
        "json_text_at": {
            "pointer": "/result/content/0/text",
            "equals": {"label": "中文", "ok": True, "items": [1, None]},
        }
    }
    assert vr._check_expect(200, raw, parsed, {}, expect) is not None
    correct = {"label": "中文", "ok": True, "items": [1, None]}
    raw2 = json.dumps({"result": {"content": [{"type": "text", "text": json.dumps(correct, ensure_ascii=False)}]}})
    assert vr._check_expect(200, raw2, json.loads(raw2), {}, expect) is None


def test_capture_where_verifies_candidates_and_skips_when_none_eligible(tmp_path, monkeypatch):
    """P2: discovery must probe each candidate, select an eligible one, and reach the call."""
    vr = _load_replay_module()
    probes = []

    def fake_request(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 2,
                "hits": [
                    {"tool_slug": "dcc.bad.bad_tool", "has_schema": True},
                    {"tool_slug": "dcc.good.good_tool", "has_schema": True},
                ],
            }
        elif path == "/v1/describe":
            probes.append(body["tool_slug"])
            if body["tool_slug"] == "dcc.bad.bad_tool":
                payload = {"tool": {"inputSchema": {"properties": {"code": {}}}}}
            else:
                payload = {
                    "tool": {
                        "name": "good_tool",
                        "inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}},
                    }
                }
        else:
            payload = {"ok": True}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake_request)
    calls = []
    discover = {
        "id": "discover",
        "http": {"method": "POST", "path": "/v1/search", "json": {"query": "execute_python"}},
        "expect": {"status": 200},
        "capture": {
            "json_pointer": "/hits",
            "where": {"json_pointer": "/has_schema", "json_subset": True},
            "select_json_pointer": "/tool_slug",
            "as": "slug",
            "optional": True,
            "verify": {
                "http": {"method": "POST", "path": "/v1/describe", "json": {"tool_slug": "{{capture:slug}}"}},
                "expect": {
                    "status": 200,
                    "json_value_at_except_enum_order": {
                        "pointer": "/tool/inputSchema/properties/result_type/enum",
                        "equals": ["JSON"],
                    },
                },
            },
        },
    }

    def recording_request(base, method, path, body, headers, timeout):
        if path == "/v1/call":
            calls.append(body["tool_slug"])
        return fake_request(base, method, path, body, headers, timeout)

    monkeypatch.setattr(vr, "_do_request", recording_request)
    call = {
        "id": "call",
        "http": {"method": "POST", "path": "/v1/call", "json": {"tool_slug": "{{capture:slug}}"}},
        "expect": {"status": 200, "json_subset": {"ok": True}},
    }
    assert vr.run_trace("http://gateway.invalid", _write_trace(tmp_path, [discover, call]), False, False) == 0
    assert probes == ["dcc.bad.bad_tool", "dcc.good.good_tool"]
    # A successful mixed-candidate trace must actually place the call, not skip.
    assert calls == ["dcc.good.good_tool"]

    # No eligible candidate -> explicit skip (exit 0), not a vacuous pass of later steps.
    probes.clear()

    def all_bad(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "dcc.bad.bad_tool", "has_schema": True}]}
        else:
            probes.append(body["tool_slug"])
            payload = {"tool": {"inputSchema": {"properties": {"code": {}}}}}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", all_bad)
    assert vr.run_trace("http://gateway.invalid", _write_trace(tmp_path, [discover, call]), False, False) == 0
    assert probes == ["dcc.bad.bad_tool"]


def test_capture_verify_proberror_fails_instead_of_skip(tmp_path, monkeypatch):
    """P2: a failed describe probe is a fault, not 'no eligible tool' -> skip."""
    vr = _load_replay_module()
    discover = {
        "id": "discover",
        "http": {"method": "POST", "path": "/v1/search", "json": {"query": "execute_python"}},
        "expect": {"status": 200},
        "capture": {
            "json_pointer": "/hits",
            "where": {"json_pointer": "/has_schema", "json_subset": True},
            "select_json_pointer": "/tool_slug",
            "as": "slug",
            "optional": True,
            "verify": {
                "http": {"method": "POST", "path": "/v1/describe", "json": {"tool_slug": "{{capture:slug}}"}},
                "expect": {
                    "status": 200,
                    "json_subset": {"tool": {"inputSchema": {"properties": {"result_type": {}}}}},
                },
            },
        },
    }
    call = {
        "id": "call",
        "http": {"method": "POST", "path": "/v1/call", "json": {"tool_slug": "{{capture:slug}}"}},
        "expect": {"status": 200, "json_subset": {"ok": True}},
    }
    trace = _write_trace(tmp_path, [discover, call])

    for probe in (
        (502, '{"error":{"kind":"backend-error"}}', {"error": {"kind": "backend-error"}}),
        (200, "<html>502 Bad Gateway</html>", None),
        (200, '{"error":{"kind":"unknown-slug"}}', {"error": {"kind": "unknown-slug"}}),
        (200, "{}", {}),
    ):

        def fake(base, method, path, body, headers, timeout, probe=probe):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "dcc.abc.execute_python", "has_schema": True}]}
            else:
                return probe[0], probe[1], probe[2], {}
            raw = json.dumps(payload)
            return 200, raw, json.loads(raw), {}

        monkeypatch.setattr(vr, "_do_request", fake)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_both_traces_fail_on_json_error_and_empty_probe_bodies(tmp_path, monkeypatch):
    """P2 neg control: HTTP 200 JSON error/empty probe bodies must fail both traces."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    for probe in (
        (200, '{"error":{"kind":"unknown-slug"}}', {"error": {"kind": "unknown-slug"}}),
        (200, "{}", {}),
    ):

        def fake(base, method, path, body, headers, timeout, probe=probe):
            if path == "/v1/search":
                payload = {
                    "total": 1,
                    "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}],
                }
                raw = json.dumps(payload)
                return 200, raw, json.loads(raw), {}
            return probe[0], probe[1], probe[2], {}

        monkeypatch.setattr(vr, "_do_request", fake)
        for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
            trace = str(repo_root / "tests" / "vrs" / "traces" / name)
            assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_json_subset_unordered_matches_enum_members_regardless_of_order():
    """P2: schema enums are unordered; index-wise matching wrongly rejects a valid tool."""
    vr = _load_replay_module()
    raw = json.dumps(
        {"tool": {"inputSchema": {"properties": {"result_type": {"enum": ["JSON", "REPR", "NONE", "VALUE"]}}}}}
    )
    parsed = json.loads(raw)
    want = {"tool": {"inputSchema": {"properties": {"result_type": {"enum": ["NONE", "VALUE", "JSON", "REPR"]}}}}}
    assert vr._json_subset_match(parsed, want) is False
    assert vr._json_subset_unordered(parsed, want) is True
    # A member that is actually absent still fails.
    missing = {"tool": {"inputSchema": {"properties": {"result_type": {"enum": ["NONE", "BOGUS"]}}}}}
    assert vr._json_subset_unordered(json.loads(raw), missing) is False


def test_probe_name_only_tool_fails_both_traces(tmp_path, monkeypatch):
    """P2 neg control: a describe response with only tool.name is not a valid declaration."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    name_only = {"tool": {"name": "maya_scripting__execute_python"}}

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            return 200, json.dumps(name_only), name_only, {}
        else:
            payload = {}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_traces_accept_reordered_enum_past_discovery(tmp_path, monkeypatch):
    """P2: reordering the same enum members must not skip an eligible tool."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    seen_calls = []
    described = {
        "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
        "tool": {
            "name": "maya_scripting__execute_python",
            "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "REPR", "NONE", "VALUE"]}}},
        },
    }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = described
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            seen_calls.append(path or base)
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                payload = {"success": True, "error": None, "context": {"output": "{'a': True}"}}
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                }
            if "/tunnel/one/mcp" in base:
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
                }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        seen_calls.clear()
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name
        # Reaching the tool-call steps must be an assertion of the trace itself:
        # passing solely because discovery chose to skip would vacuously satisfy
        # an exit-code-only check.
        assert any("mcp" in p or "call" in p for p in seen_calls), name


def test_traces_accept_tool_without_unused_repr_mode(tmp_path, monkeypatch):
    """P2: a tool declaring only the modes the trace invokes (JSON/NONE/VALUE) must qualify."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    seen_calls = []
    described = {
        "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
        "tool": {
            "name": "maya_scripting__execute_python",
            "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
        },
    }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = described
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            seen_calls.append(path or base)
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                payload = {"success": True, "error": None, "context": {"output": "{'a': True}"}}
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                }
            if "/tunnel/one/mcp" in base:
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
                }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        seen_calls.clear()
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name
        assert seen_calls, name  # discovery passed; a tool call was attempted


def test_json_equals_rejects_extra_list_item():
    """P2: json_equals pins the whole document; an extra array element fails."""
    vr = _load_replay_module()
    raw = json.dumps({"success": True, "context": {"result": {"items": [1, None]}}})
    parsed = json.loads(raw)
    assert vr._check_expect(200, raw, parsed, {}, {"json_equals": parsed}) is None
    bad = json.loads(raw)
    bad["context"]["result"]["items"].append(99)
    bad_raw = json.dumps(bad)
    err = vr._check_expect(200, bad_raw, json.loads(bad_raw), {}, {"json_equals": parsed})
    assert err is not None
    assert "json_equals" in err


def test_json_value_at_is_exact_and_distinguishes_missing_from_null():
    """P2: a missing pointer and a JSON null must not be interchangeable."""
    vr = _load_replay_module()
    raw = json.dumps({"context": {"result": {"items": [1, None]}}})
    parsed = json.loads(raw)
    good = {"pointer": "/context/result", "equals": {"items": [1, None]}}
    assert vr._check_expect(200, raw, parsed, {}, {"json_value_at": good}) is None
    bad_raw = json.dumps({"context": {"result": {"items": [1, None, 99]}}})
    bad_parsed = json.loads(bad_raw)
    assert vr._check_expect(200, bad_raw, bad_parsed, {}, {"json_value_at": good}) is not None
    null_raw = '{"context":{"result":null}}'
    assert (
        vr._check_expect(
            200, null_raw, json.loads(null_raw), {}, {"json_value_at": {"pointer": "/context/result", "equals": None}}
        )
        is None
    )
    assert (
        vr._check_expect(200, raw, parsed, {}, {"json_value_at": {"pointer": "/context/missing", "equals": None}})
        is not None
    )


def test_capture_where_non_list_hard_fails_instead_of_skip(tmp_path, monkeypatch):
    """P2: an object under the discovery pointer is a fault, never an empty candidate list."""
    vr = _load_replay_module()

    def fake(base, method, path, body, headers, timeout):
        payload = {"total": 1, "hits": {"tool_slug": "maya.abc.execute_python"}}
        raw = json.dumps(payload)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    discover = {
        "id": "discover",
        "http": {"method": "POST", "path": "/v1/search", "json": {"query": "execute_python"}},
        "expect": {"status": 200},
        "capture": {
            "json_pointer": "/hits",
            "where": {"json_pointer": "/has_schema", "json_subset": True},
            "select_json_pointer": "/tool_slug",
            "as": "slug",
            "optional": True,
        },
    }
    call = {"id": "call", "http": {"method": "POST", "path": "/v1/call", "json": {}}, "expect": {"status": 200}}
    assert vr.run_trace("http://gateway.invalid", _write_trace(tmp_path, [discover, call]), False, False) == 1


def test_both_traces_fail_when_result_array_has_extra_item(tmp_path, monkeypatch):
    """P2 neg control: `items=[1,null,99]` must fail both routes, not pass by prefix."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
        }

    def result_for(code, arguments):
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": "SyntaxError",
                "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
            }
        if arguments.get("result_type") == "NONE":
            return {"success": True, "error": None, "context": {"output": "", "result": ""}}
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        if code == "None":
            return {"success": True, "error": None, "context": {"output": "null", "result": None}}
        if code == "'ok'":
            return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        value = {"label": "中文", "ok": True, "items": [1, None, 99]}
        return {
            "success": True,
            "error": None,
            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
        }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            payload = result_for(arguments.get("code", ""), arguments)
            if "/tunnel/one/mcp" in base:
                payload = envelope(payload)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_both_traces_fail_when_source_error_lacks_exception_identity(tmp_path, monkeypatch):
    """P2 neg control: a generic RuntimeError with no SyntaxError detail must fail."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
        }

    def result_for(code, arguments):
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": "RuntimeError",
                "message": "RuntimeError",
                "context": {"error_type": "RuntimeError", "traceback": "RuntimeError"},
            }
        if arguments.get("result_type") == "NONE":
            return {"success": True, "error": None, "context": {"output": "", "result": ""}}
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        if code == "None":
            return {"success": True, "error": None, "context": {"output": "null", "result": None}}
        if code == "'ok'":
            return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        value = {"label": "中文", "ok": True, "items": [1, None]}
        return {
            "success": True,
            "error": None,
            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
        }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            payload = result_for(arguments.get("code", ""), arguments)
            if "/tunnel/one/mcp" in base:
                payload = envelope(payload)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_success_assertions_tolerate_normal_metadata_and_absent_output():
    """P2: documented success metadata (message, stdout, _meta) must not fail result checks."""
    vr = _load_replay_module()
    payload = {
        "success": True,
        "error": None,
        "message": "Completed",
        "stdout": "some output",
        "_meta": {"dcc": {"duration_ms": 12}},
        "context": {
            "result": {"label": "中文", "items": [1, None]},
            "output": '{"label": "中文", "items": [1, null]}',
        },
    }
    raw = json.dumps(payload, ensure_ascii=False)
    parsed = json.loads(raw)
    expect = {
        "status": 200,
        "json_subset": {"success": True},
        "json_value_at": {"pointer": "/context/result", "equals": {"label": "中文", "items": [1, None]}},
        "json_result_text_at": {"pointer": "/context/output", "equals": {"label": "中文", "items": [1, None]}},
    }
    assert vr._check_expect(200, raw, parsed, {}, expect) is None
    # A structured-only tool that omits context.output is still valid.
    structured_only = {k: v for k, v in payload.items() if k != "context"}
    structured_only["context"] = {"result": {"label": "中文", "items": [1, None]}}
    raw2 = json.dumps(structured_only, ensure_ascii=False)
    assert vr._check_expect(200, raw2, json.loads(raw2), {}, expect) is None
    # A malformed output must still fail when the tool does emit it.
    malformed = dict(payload)
    malformed["context"] = dict(payload["context"])
    malformed["context"]["output"] = "not json"
    raw3 = json.dumps(malformed, ensure_ascii=False)
    assert vr._check_expect(200, raw3, json.loads(raw3), {}, expect) is not None


def test_both_traces_accept_wrapped_syntax_error_with_readable_diagnostic(tmp_path, monkeypatch):
    """P2: adapter wrappers such as RuntimeError(SyntaxError) keep the syntax diagnostic."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
        }

    def result_for(code, arguments):
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": "RuntimeError",
                "message": "SyntaxError: invalid syntax (def broken(:)",
                "context": {
                    "error_type": "RuntimeError",
                    "traceback": "Traceback ...\nSyntaxError: invalid syntax\n",
                },
            }
        if arguments.get("result_type") == "NONE":
            return {"success": True, "error": None, "context": {"output": "", "result": ""}}
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        if code == "None":
            return {"success": True, "error": None, "context": {"output": "null", "result": None}}
        if code == "'ok'":
            return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        value = {"label": "中文", "ok": True, "items": [1, None]}
        return {
            "success": True,
            "error": None,
            "message": "ok",
            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
        }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            payload = result_for(arguments.get("code", ""), arguments)
            if "/tunnel/one/mcp" in base:
                payload = envelope(payload)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name


def test_invalid_source_traces_reject_error_without_syntax_diagnostic(tmp_path, monkeypatch):
    """P2 neg control: a generic failure with no syntax detail must still fail both traces."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
        }

    def result_for(code, arguments):
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": "RuntimeError",
                "message": "RuntimeError",
                "context": {"error_type": "RuntimeError", "traceback": "RuntimeError"},
            }
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if arguments.get("result_type") == "NONE":
            return {"success": True, "error": None, "context": {"output": "", "result": ""}}
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        if code == "None":
            return {"success": True, "error": None, "context": {"output": "null", "result": None}}
        if code == "'ok'":
            return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        value = {"label": "中文", "ok": True, "items": [1, None]}
        return {
            "success": True,
            "error": None,
            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
        }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            payload = result_for(arguments.get("code", ""), arguments)
            if "/tunnel/one/mcp" in base:
                payload = envelope(payload)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_all_jsonrpc_errors_with_invalid_syntax_do_not_pass_direct_trace(tmp_path, monkeypatch):
    """P1: seven JSON-RPC errors mentioning invalid syntax must fail the direct trace.

    The prior revision let a missing `result` satisfy `json_result_text_at`, so
    an entirely failing host was reported as a full pass (review negative control).
    """
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {
                "total": 1,
                "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}],
            }
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            payload = {
                "jsonrpc": "2.0",
                "id": 1,
                "error": {"code": -32602, "message": "invalid syntax"},
            }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_none_steps_reject_null_result_with_no_output(monkeypatch):
    """P2: both traces must reject invalid NONE results.

    NONE requires an empty result and output. Cover both a missing result and
    an explicit JSON ``null`` result, each with no output. Replay a valid
    prefix so failure is pinned to the NONE step, not an earlier assertion.
    """
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    value = {"label": "中文", "ok": True, "items": [1, None]}

    def make_fake(none_context):
        def result_for(code, arguments):
            if arguments.get("result_type") == "NONE":
                return {"success": True, "error": None, "context": none_context}
            if arguments.get("result_type") == "VALUE":
                return {"success": True, "error": None, "context": {"output": "{'a': True}"}}
            if "nan" in code:
                return {"success": False, "error": "non_serializable_result"}
            if code.startswith("def broken"):
                return {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            if code == "None":
                return {"success": True, "error": None, "context": {"output": "null", "result": None}}
            if code == "'ok'":
                return {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            return {
                "success": True,
                "error": None,
                "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
            }

        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid:1234/tunnel/one/mcp"}
            else:
                arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
                result = result_for(arguments.get("code", ""), arguments)
                if "/tunnel/one/mcp" in base:
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"content": [{"type": "text", "text": json.dumps(result, ensure_ascii=False)}]},
                    }
                else:
                    payload = result
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    for none_context in ({}, {"result": None}):  # missing result / explicit null
        monkeypatch.setattr(vr, "_do_request", make_fake(none_context))
        for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
            trace = str(repo_root / "tests" / "vrs" / "traces" / name)
            assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def _contradictory_fixture(base, method, path, body, headers, timeout):
    """Host that emits success=false on JSON calls and success=true on syntax errors."""
    if path == "/v1/search":
        payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
    elif path == "/v1/describe":
        payload = {
            "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
            "tool": {
                "name": "execute_python",
                "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
            },
        }
    elif path.endswith("/context"):
        payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
    else:
        arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
        code = arguments.get("code", "")
        if code.startswith("def broken"):
            payload = {
                "success": True,
                "error": "RuntimeError",
                "context": {"error_type": "RuntimeError", "stderr": "SyntaxError: invalid syntax"},
            }
        elif "nan" in code:
            payload = {"success": False, "error": "non_serializable_result"}
        elif arguments.get("result_type") == "NONE":
            payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
        elif arguments.get("result_type") == "VALUE":
            payload = {"success": True, "error": None, "context": {"output": "{'a': True}"}}
        elif code == "None":
            payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
        elif code == "'ok'":
            payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
        else:
            value = {"label": "中文", "ok": True, "items": [1, None]}
            payload = {
                "success": False,
                "error": "backend-error",
                "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
            }
        if "/tunnel/one/mcp" in base:
            payload = {
                "jsonrpc": "2.0",
                "id": 1,
                "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
            }
    raw = json.dumps(payload, ensure_ascii=False)
    return 200, raw, json.loads(raw), {}


def test_traces_reject_contradictory_success_flags(tmp_path, monkeypatch):
    """P2: a right result with success=false and a syntax error with success=true must fail."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    monkeypatch.setattr(vr, "_do_request", _contradictory_fixture)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_json_text_at_value_pointers_check_multiple_nested_values():
    """P2: nested decoded checks must verify both the success flag and result value."""
    vr = _load_replay_module()
    good = {"success": True, "error": None, "context": {"result": {"items": [1, None]}}}
    raw = json.dumps({"content": [{"type": "text", "text": json.dumps(good, ensure_ascii=False)}]})
    expect = {
        "json_text_at": {
            "pointer": "/content/0/text",
            "value_pointers": [
                {"pointer": "/success", "equals": True},
                {"pointer": "/context/result", "equals": {"items": [1, None]}},
            ],
        }
    }
    assert vr._check_expect(200, raw, json.loads(raw), {}, expect) is None
    bad = dict(good)
    bad["success"] = False
    bad_raw = json.dumps({"content": [{"type": "text", "text": json.dumps(bad, ensure_ascii=False)}]})
    assert vr._check_expect(200, bad_raw, json.loads(bad_raw), {}, expect) is not None


def test_direct_trace_rejects_python_repr_in_json_output(tmp_path, monkeypatch):
    """P2: a correct structured result with Python-repr context.output must fail direct MCP."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def envelope(payload):
        return {
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
        }

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                payload = {"success": True, "error": None, "context": {"output": "{'a': True}"}}
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                # Correct structured result, but the emitted text is Python repr.
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": str(value), "result": value},
                }
            payload = envelope(payload)
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_both_traces_accept_structured_only_none_and_value(tmp_path, monkeypatch):
    """P2: Core's structured-only NONE/VALUE envelopes must pass both routes."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {
                    "success": True,
                    "message": "Script executed successfully",
                    "context": {"result": "", "stdout": "", "stderr": ""},
                }
            elif arguments.get("result_type") == "VALUE":
                payload = {
                    "success": True,
                    "message": "Script executed successfully",
                    "context": {"result": "{'a': True}", "stdout": "", "stderr": ""},
                }
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                }
            if "/tunnel/one/mcp" in base:
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
                }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name


def test_value_mode_requires_result_when_text_is_missing(tmp_path, monkeypatch):
    """P2: VALUE success without text must carry the correct structured result."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def make_fake(value_payload):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = arguments.get("code", "")
                if code.startswith("def broken"):
                    payload = {
                        "success": False,
                        "error": "SyntaxError",
                        "message": "SyntaxError: invalid syntax",
                        "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                    }
                elif "nan" in code:
                    payload = {"success": False, "error": "non_serializable_result"}
                elif arguments.get("result_type") == "NONE":
                    payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
                elif arguments.get("result_type") == "VALUE":
                    payload = value_payload
                elif code == "None":
                    payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
                elif code == "'ok'":
                    payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
                else:
                    value = {"label": "中文", "ok": True, "items": [1, None]}
                    payload = {
                        "success": True,
                        "error": None,
                        "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                    }
                if "/tunnel/one/mcp" in base:
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
                    }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    for bad in (
        {"success": True},
        {"success": True, "context": {"result": 42}},
    ):
        monkeypatch.setattr(vr, "_do_request", make_fake(bad))
        for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
            trace = str(repo_root / "tests" / "vrs" / "traces" / name)
            assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_direct_trace_rejects_wrong_legacy_text_even_with_matching_result(tmp_path, monkeypatch):
    """P2: text wins when present; a wrong context.output must fail direct MCP."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                # Correct result, but wrong legacy output text.
                payload = {"success": True, "context": {"output": "wrong", "result": "{'a': True}"}}
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                }
            payload = {
                "jsonrpc": "2.0",
                "id": 1,
                "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}]},
            }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_top_level_skip_preflight_is_honored(tmp_path, monkeypatch):
    """P1: skip_preflight at the header's top level must skip an inapplicable trace."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    calls = []

    def fake(base, method, path, body, headers, timeout):
        calls.append(path)
        return 200, '{"total": 0, "hits": []}', {"total": 0, "hits": []}, {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0, name
    # Only the preflight search should run; no tool calls.
    assert all(path == "/v1/search" for path in calls)


def test_strict_json_loads_rejects_nan():
    """P2: JSON assertions must reject NaN, which Python's json.loads accepts."""
    vr = _load_replay_module()
    assert vr._strict_json_loads('{"a": 1}') == {"a": 1}
    for bad in ('{"a": NaN}', '{"a": Infinity}', '{"a": -Infinity}'):
        try:
            vr._strict_json_loads(bad)
        except ValueError:
            continue
        raise AssertionError("accepted non-standard JSON: " + bad)


def test_value_any_rejects_non_object_options():
    """P2: value_any validates every option before inspecting pointers."""
    vr = _load_replay_module()
    raw = '{"context": {"output": "x"}}'
    err = vr._check_expect(200, raw, json.loads(raw), {}, {"value_any": ["bad"]})
    assert err is not None and "each value_any entry" in err


def test_html_body_cannot_satisfy_root_pointer_assertion(tmp_path, monkeypatch):
    """P2: a non-JSON 200 body must not pass `json_value_at` at the root."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            return 200, "<html>502 Bad Gateway</html>", vr._PARSE_FAILED, {}
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    for name in ("core-6043-script-json-direct-mcp.jsonl", "core-6043-script-json-gateway.jsonl"):
        trace = str(repo_root / "tests" / "vrs" / "traces" / name)
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1, name


def test_wrong_structured_content_rejected_when_text_is_correct(tmp_path, monkeypatch):
    """P2: a correct content text must not mask a wrong structuredContent result."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                payload = {"success": True, "context": {"result": "{'a': True}"}}
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                correct = {"label": "中文", "ok": True, "items": [1, None]}
                # Correct text, wrong native structuredContent result.
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(correct, ensure_ascii=False), "result": correct},
                    "structuredContent": {"context": {"result": {"wrong": True}}},
                }
            payload = {
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
                    "structuredContent": {"context": {"result": {"wrong": True}}},
                },
            }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    monkeypatch.setattr(vr, "_do_request", fake)
    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_direct_trace_rejects_incomplete_structured_content(tmp_path, monkeypatch):
    """P2: emitted structuredContent must carry every covered field and value."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]

    def make_fake(native):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = arguments.get("code", "")
                if code.startswith("def broken"):
                    payload = {
                        "success": False,
                        "error": "SyntaxError",
                        "message": "SyntaxError: invalid syntax",
                        "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                    }
                elif "nan" in code:
                    payload = {"success": False, "error": "non_serializable_result"}
                elif arguments.get("result_type") == "NONE":
                    payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
                elif arguments.get("result_type") == "VALUE":
                    payload = {"success": True, "context": {"result": "{'a': True}"}}
                elif code == "None":
                    payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
                elif code == "'ok'":
                    payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
                else:
                    value = {"label": "中文", "ok": True, "items": [1, None]}
                    payload = {
                        "success": True,
                        "error": None,
                        "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                    }
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
                        "structuredContent": native,
                    },
                }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    value = {"label": "中文", "ok": True, "items": [1, None]}
    # Keep native status valid so each case reaches its intended context-field
    # check; omitting success would fail the trace on status instead.
    for native in (
        {"success": True, "context": {"output": json.dumps(value, ensure_ascii=False)}},  # missing result
        {"success": True, "context": {"result": value, "output": None}},  # wrong output
        {
            "success": True,
            "context": {"result": "wrong", "output": json.dumps(value, ensure_ascii=False)},
        },
    ):
        monkeypatch.setattr(vr, "_do_request", make_fake(native))
        trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def test_json_fields_equals_json_decodes_native_output_text():
    """A native JSON text field is compared by decoded value, not by spelling."""
    vr = _load_replay_module()
    value = {"label": "中文", "ok": True, "items": [1, None]}
    spec = {
        "container": "/result/structuredContent",
        "fields": [
            {"pointer": "/result/structuredContent/context/result", "equals": value},
            {"pointer": "/result/structuredContent/context/output", "equals_json": value},
        ],
    }
    for text in (
        json.dumps(value, ensure_ascii=False),
        json.dumps(value, ensure_ascii=False, separators=(",", ":")),
        '{"items":[1,null],"ok":true,"label":"中文"}',
    ):
        payload = {
            "result": {
                "structuredContent": {
                    "context": {"result": value, "output": text},
                }
            }
        }
        raw = json.dumps(payload, ensure_ascii=False)
        assert vr._check_expect(200, raw, payload, {}, {"json_fields_if_present": spec}) is None, text


def test_json_fields_equals_json_rejects_wrong_and_invalid_native_output():
    """Semantic comparison still checks presence and rejects corrupt JSON."""
    vr = _load_replay_module()
    expected = {"label": "中文", "ok": True}
    spec = {
        "container": "/result/structuredContent",
        "fields": [{"pointer": "/result/structuredContent/context/output", "equals_json": expected}],
    }

    def check(native):
        payload = {"result": {"structuredContent": native}}
        raw = json.dumps(payload, ensure_ascii=False)
        return vr._check_expect(200, raw, payload, {}, {"json_fields_if_present": spec})

    assert check({"context": {}}) is not None  # field missing
    assert check({"context": {"output": '{"ok":false,"label":"中文"}'}}) is not None  # wrong value
    assert check({"context": {"output": "NaN"}}) is not None  # invalid JSON constant
    assert check({"context": {"output": 123}}) is not None  # not JSON text


def test_direct_trace_accepts_equivalent_native_output_text(tmp_path, monkeypatch):
    """Compact and reordered JSON in structuredContent must replay successfully."""
    vr = _load_replay_module()
    repo_root = Path(__file__).resolve().parents[1]
    value = {"label": "中文", "ok": True, "items": [1, None]}

    def make_fake(native_output):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = arguments.get("code", "")
                if code.startswith("def broken"):
                    payload = {
                        "success": False,
                        "error": "SyntaxError",
                        "message": "SyntaxError: invalid syntax",
                        "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                    }
                elif "nan" in code:
                    payload = {"success": False, "error": "non_serializable_result"}
                elif arguments.get("result_type") == "NONE":
                    payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
                elif arguments.get("result_type") == "VALUE":
                    payload = {
                        "success": True,
                        "context": {"output": "{'a': True}", "result": "{'a': True}"},
                    }
                elif code == "None":
                    payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
                elif code == "'ok'":
                    payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
                else:
                    payload = {
                        "success": True,
                        "error": None,
                        "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                    }
                context = payload.get("context", {})
                native = {
                    "success": payload.get("success", True),
                    "error": payload.get("error"),
                    "message": payload.get("message") or payload.get("context", {}).get("traceback"),
                    "context": {
                        "result": context.get("result", ""),
                        "output": native_output if "items" in code else context.get("output", ""),
                    },
                }
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
                        "structuredContent": native,
                    },
                }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    trace = str(repo_root / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl")
    for native_output in (
        json.dumps(value, ensure_ascii=False, separators=(",", ":")),
        json.dumps({"items": [1, None], "ok": True, "label": "中文"}, ensure_ascii=False),
    ):
        monkeypatch.setattr(vr, "_do_request", make_fake(native_output))
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0


def _direct_trace_fake(native_for_call, *, source_error=None):
    """Build a deterministic direct-MCP fake whose native envelope is variable."""

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if code.startswith("def broken") and source_error is not None:
                payload = source_error
            elif code.startswith("def broken"):
                payload = {
                    "success": False,
                    "error": "SyntaxError",
                    "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
                }
            elif "nan" in code:
                payload = {"success": False, "error": "non_serializable_result"}
            elif arguments.get("result_type") == "NONE":
                payload = {"success": True, "error": None, "context": {"output": "", "result": ""}}
            elif arguments.get("result_type") == "VALUE":
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": "{'a': True}", "result": {"a": True}},
                }
            elif code == "None":
                payload = {"success": True, "error": None, "context": {"output": "null", "result": None}}
            elif code == "'ok'":
                payload = {"success": True, "error": None, "context": {"output": '"ok"', "result": "ok"}}
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "success": True,
                    "error": None,
                    "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                }
            native = native_for_call(code, arguments, payload)
            if native is not None:
                # Preserve an omitted success verbatim: a missing-status case
                # must reach the trace instead of being masked by a default.
                native = dict(native)
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
                        "structuredContent": native,
                    },
                }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    return fake


def _run_direct_trace(vr, monkeypatch, fake):
    monkeypatch.setattr(vr, "_do_request", fake)
    trace = str(
        Path(__file__).resolve().parents[1] / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl"
    )
    return vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False)


def test_direct_trace_accepts_structured_only_and_legacy_native_values(monkeypatch):
    """Structured-only results and decoded VALUE objects remain valid natively."""
    vr = _load_replay_module()
    value = {"label": "中文", "ok": True, "items": [1, None]}

    def native(code, arguments, payload):
        if "nan" in code:
            return {"success": False, "error": "non_serializable_result"}
        if code.startswith("def broken"):
            return {
                "success": False,
                "error": payload["error"],
                "context": {"error_type": "SyntaxError", "traceback": "SyntaxError: invalid syntax"},
            }
        if arguments.get("result_type") == "VALUE":
            return {"success": True, "context": {"result": {"a": True}}}
        if code in ("None", "'ok'") or arguments.get("result_type") == "NONE":
            return {"success": True, "context": {"result": payload["context"]["result"]}}
        return {"success": True, "context": {"result": value}}

    assert _run_direct_trace(vr, monkeypatch, _direct_trace_fake(native)) == 0


def test_direct_trace_rejects_wrong_native_success(monkeypatch):
    """A correct text envelope must not mask a false native success flag."""
    vr = _load_replay_module()
    value = {"label": "中文", "ok": True, "items": [1, None]}

    for native in (
        {"success": False, "context": {"result": value, "output": json.dumps(value, ensure_ascii=False)}},
        {"context": {"result": value, "output": json.dumps(value, ensure_ascii=False)}},
    ):

        def native_fn(code, arguments, payload, native=native):
            return (
                native
                if code not in ("None", "'ok'") and arguments.get("result_type") not in ("NONE", "VALUE")
                else None
            )

        assert _run_direct_trace(vr, monkeypatch, _direct_trace_fake(native_fn)) == 1


def test_direct_trace_rejects_successful_invalid_source_in_every_shape(monkeypatch):
    """Malformed source must fail even if text or native envelope claims success."""
    vr = _load_replay_module()
    diagnostic = "SyntaxError: invalid syntax"

    for envelope in (
        {"success": True, "error": "RuntimeError", "message": diagnostic},
        {"error": "SyntaxError", "context": {"traceback": diagnostic}},
    ):

        def native(code, arguments, payload):
            if not code.startswith("def broken"):
                return None
            return {"success": True, "error": "RuntimeError", "context": {"traceback": diagnostic}}

        assert _run_direct_trace(vr, monkeypatch, _direct_trace_fake(native, source_error=envelope)) == 1


def test_json_fields_optional_and_equals_any_contract(monkeypatch):
    """Optional fields stay optional; emitted values are still checked strictly."""
    vr = _load_replay_module()
    spec = {
        "container": "/result/structuredContent",
        "fields": [
            {"pointer": "/result/structuredContent/success", "equals": True},
            {
                "pointer": "/result/structuredContent/context/result",
                "equals_any": [{"a": True}, "{'a': True}"],
            },
            {
                "pointer": "/result/structuredContent/context/output",
                "equals_json": {"a": True},
                "optional": True,
            },
        ],
    }
    expect = {"json_fields_if_present": spec}

    def check(native):
        payload = {"result": {"structuredContent": native}}
        raw = json.dumps(payload, ensure_ascii=False)
        return vr._check_expect(200, raw, payload, {}, expect)

    assert check({"success": True, "context": {"result": {"a": True}}}) is None
    assert check({"success": True, "context": {"result": "{'a': True}", "output": '{"a": true}'}}) is None
    assert check({"success": False, "context": {"result": {"a": True}}}) is not None
    assert check({"context": {"result": {"a": True}}}) is not None
    assert check({"success": True, "context": {"result": 42}}) is not None
    assert check({"success": True, "context": {"result": {"a": True}, "output": '{"a": false}'}}) is not None


def test_invalid_source_rejects_false_text_with_true_native_status(monkeypatch):
    """A correct error text must not hide a contradictory native success flag."""
    vr = _load_replay_module()
    diagnostic = "SyntaxError: invalid syntax"

    def native(code, arguments, payload):
        if not code.startswith("def broken"):
            return None
        return {"success": True, "error": "RuntimeError", "context": {"traceback": diagnostic}}

    envelope = {
        "success": False,
        "error": "RuntimeError",
        "message": diagnostic,
    }
    assert _run_direct_trace(vr, monkeypatch, _direct_trace_fake(native, source_error=envelope)) == 1


def test_error_trace_rejects_conflicting_statuses_and_unscoped_diagnostics(monkeypatch):
    """Error traces must validate each envelope's own status and diagnostic."""
    vr = _load_replay_module()
    value = {"label": "中文", "ok": True, "items": [1, None]}
    diagnostic = "SyntaxError: invalid syntax"

    def make_fake(syntax_text, native, nan_native_success=False):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                args = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = args.get("code", "")
                if "nan" in code:
                    inner = {"success": False, "error": "non_serializable_result"}
                    result = {
                        "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                        "structuredContent": {
                            # Change only the status so this case isolates the
                            # native-success check from the error-code check.
                            "success": nan_native_success,
                            "error": "non_serializable_result",
                        },
                    }
                    payload = {"jsonrpc": "2.0", "id": 1, "result": result}
                elif code.startswith("def broken"):
                    result = {
                        "content": [{"type": "text", "text": json.dumps(syntax_text, ensure_ascii=False)}],
                        "structuredContent": native,
                    }
                    payload = {"jsonrpc": "2.0", "id": 1, "result": result}
                elif args.get("result_type") == "VALUE":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": "{'a': True}", "result": {"a": True}},
                        },
                    }
                elif args.get("result_type") == "NONE":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": "", "result": ""},
                        },
                    }
                elif code == "None":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": "null", "result": None},
                        },
                    }
                elif code == "'ok'":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": '"ok"', "result": "ok"},
                        },
                    }
                else:
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                        },
                    }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    valid_text = {"success": False, "error": "SyntaxError", "message": diagnostic}
    valid_native = {"success": False, "error": "SyntaxError", "message": diagnostic, "context": {}}
    assert _run_direct_trace(vr, monkeypatch, make_fake(valid_text, valid_native)) == 0
    # A native envelope without its own status and diagnostic is not excused by valid text.
    for text, native in ((valid_text, {}), (valid_text, {"success": False}), ({}, valid_native)):
        assert _run_direct_trace(vr, monkeypatch, make_fake(text, native)) == 1, (text, native)

    # Contradictory status in either direction must fail.
    assert (
        _run_direct_trace(
            vr, monkeypatch, make_fake({"success": True, "error": "SyntaxError", "message": diagnostic}, valid_native)
        )
        == 1
    )
    assert _run_direct_trace(vr, monkeypatch, make_fake(valid_text, dict(valid_native, success=True))) == 1
    # A diagnostic in only the text envelope cannot validate a native error.
    # A native error class without a readable diagnostic must be rejected by
    # the native branch; the text branch still needs its own diagnostic.
    no_diagnostic_native = {"success": False, "error": "RuntimeError", "context": {"error_type": "RuntimeError"}}
    assert _run_direct_trace(vr, monkeypatch, make_fake(no_diagnostic_native, no_diagnostic_native)) == 1
    # Nonfinite errors reject a contradictory native success flag.
    assert _run_direct_trace(vr, monkeypatch, make_fake(valid_text, valid_native, nan_native_success=True)) == 1


def test_direct_trace_validates_diagnostic_in_each_emitted_error_envelope(monkeypatch):
    """A text envelope cannot supply the diagnostic missing from a flat/native error."""
    vr = _load_replay_module()
    diagnostic = "SyntaxError: invalid syntax"
    valid_text = {"success": False, "error": "SyntaxError", "message": diagnostic}
    valid_flat = dict(valid_text)
    valid_native = dict(valid_text)
    wrong_flat = {"success": False, "error": "SyntaxError", "message": "generic failure"}
    wrong_native = {"success": False, "error": "SyntaxError", "message": "generic failure"}

    def make_fake(flat, native, text=None):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                args = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = args.get("code", "")
                if "nan" in code:
                    inner = {"success": False, "error": "non_serializable_result"}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                            "structuredContent": {
                                "success": False,
                                "error": "non_serializable_result",
                            },
                        },
                    }
                elif code.startswith("def broken"):
                    result = {}
                    if flat is not None:
                        result.update(flat)
                    envelopes = []
                    if text is not None:
                        envelopes.append({"type": "text", "text": json.dumps(text, ensure_ascii=False)})
                    if envelopes:
                        result["content"] = envelopes
                    if native is not None:
                        result["structuredContent"] = native
                    payload = {"jsonrpc": "2.0", "id": 1, "result": result}
                elif args.get("result_type") == "VALUE":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"success": True, "context": {"output": "{'a': True}", "result": {"a": True}}},
                    }
                elif args.get("result_type") == "NONE":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"success": True, "context": {"output": "", "result": ""}},
                    }
                elif code == "None":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"success": True, "context": {"output": "null", "result": None}},
                    }
                elif code == "'ok'":
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"success": True, "context": {"output": '"ok"', "result": "ok"}},
                    }
                else:
                    value = {"label": "中文", "ok": True, "items": [1, None]}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "success": True,
                            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                        },
                    }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    # Each single representation must validate on its own; no text is required.
    assert _run_direct_trace(vr, monkeypatch, make_fake(valid_flat, None)) == 0
    assert _run_direct_trace(vr, monkeypatch, make_fake(None, valid_native)) == 0
    assert _run_direct_trace(vr, monkeypatch, make_fake(None, None, valid_text)) == 0
    # A correct text envelope must not patch a missing diagnostic in flat/native results.
    assert _run_direct_trace(vr, monkeypatch, make_fake(wrong_flat, None, valid_text)) == 1
    assert _run_direct_trace(vr, monkeypatch, make_fake(None, wrong_native, valid_text)) == 1
    assert _run_direct_trace(vr, monkeypatch, make_fake(valid_flat, valid_native, valid_text)) == 0


def _empty_result_trace_fake(vr, monkeypatch, broken_payload):
    """Feed an HTTP 200 with an empty result object for both error steps."""

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            payload = broken_payload
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    return fake


def test_error_traces_reject_empty_result(monkeypatch):
    """HTTP 200 with an empty MCP result must not satisfy any error alternative."""
    vr = _load_replay_module()
    trace = str(
        Path(__file__).resolve().parents[1] / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl"
    )
    monkeypatch.setattr(
        vr, "_do_request", _empty_result_trace_fake(vr, monkeypatch, {"jsonrpc": "2.0", "id": 1, "result": {}})
    )
    assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def _late_step_protocol_error_fake(error_message):
    """Return a valid direct-MCP fake where only one late step is a protocol error.

    The named error step answers HTTP 200 with a JSON-RPC error object and no
    ``result`` envelope. Its message echoes the expected diagnostic so the only
    thing missing is a real tool result. Every other step returns a valid result.
    """

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if error_message(code):
                # HTTP 200, JSON-RPC error, no tool result at all.
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "error": {"code": -32602, "message": "non_serializable_result / invalid syntax"},
                }
            elif "nan" in code:
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {"success": False, "error": "non_serializable_result"}, ensure_ascii=False
                                ),
                            }
                        ],
                        "structuredContent": {"success": False, "error": "non_serializable_result"},
                    },
                }
            elif code.startswith("def broken"):
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {
                                        "success": False,
                                        "error": "SyntaxError",
                                        "message": "SyntaxError: invalid syntax",
                                    },
                                    ensure_ascii=False,
                                ),
                            }
                        ],
                        "structuredContent": {
                            "success": False,
                            "error": "SyntaxError",
                            "message": "SyntaxError: invalid syntax",
                        },
                    },
                }
            elif arguments.get("result_type") == "NONE":
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {"success": True, "context": {"output": "", "result": ""}}, ensure_ascii=False
                                ),
                            }
                        ]
                    },
                }
            elif arguments.get("result_type") == "VALUE":
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {"success": True, "context": {"output": "{'a': True}", "result": {"a": True}}},
                                    ensure_ascii=False,
                                ),
                            }
                        ]
                    },
                }
            elif code in ("None", "'ok'"):
                value = None if code == "None" else "ok"
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {"success": True, "context": {"output": json.dumps(value), "result": value}},
                                    ensure_ascii=False,
                                ),
                            }
                        ]
                    },
                }
            else:
                value = {"label": "中文", "ok": True, "items": [1, None]}
                payload = {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(
                                    {
                                        "success": True,
                                        "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                                    },
                                    ensure_ascii=False,
                                ),
                            }
                        ]
                    },
                }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    return fake


def test_nan_step_protocol_error_without_result_is_rejected(monkeypatch):
    """Only the NaN step returns a protocol error with no tool result; the trace must fail."""
    vr = _load_replay_module()
    assert _run_direct_trace(vr, monkeypatch, _late_step_protocol_error_fake(lambda code: "nan" in code)) == 1


def test_invalid_source_step_protocol_error_without_result_is_rejected(monkeypatch):
    """Only the malformed-source step returns a protocol error with no tool result; the trace must fail."""
    vr = _load_replay_module()
    assert (
        _run_direct_trace(vr, monkeypatch, _late_step_protocol_error_fake(lambda code: code.startswith("def broken")))
        == 1
    )


def test_syntax_error_trace_rejects_cross_envelope_masking(monkeypatch):
    """A valid flat result must not excuse a native envelope with wrong status or diagnostic."""
    vr = _load_replay_module()
    trace = str(
        Path(__file__).resolve().parents[1] / "tests" / "vrs" / "traces" / "core-6043-script-json-direct-mcp.jsonl"
    )
    value = {"label": "中文", "ok": True, "items": [1, None]}
    diagnostic = "SyntaxError: invalid syntax"

    def make_fake(flat, native, text=None):
        def fake(base, method, path, body, headers, timeout):
            if path == "/v1/search":
                payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
            elif path == "/v1/describe":
                payload = {
                    "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                    "tool": {
                        "name": "execute_python",
                        "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                    },
                }
            elif path.endswith("/context"):
                payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
            else:
                args = body.get("params", {}).get("arguments", body.get("arguments", {}))
                code = args.get("code", "")
                if code.startswith("def broken"):
                    result = {}
                    if flat is not None:
                        result.update(flat)
                    if text is not None:
                        result["content"] = [{"type": "text", "text": json.dumps(text, ensure_ascii=False)}]
                    if native is not None:
                        result["structuredContent"] = native
                    payload = {"jsonrpc": "2.0", "id": 1, "result": result}
                elif "nan" in code:
                    inner = {"success": False, "error": "non_serializable_result"}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                            "structuredContent": {"success": False, "error": "non_serializable_result"},
                        },
                    }
                else:
                    inner = {
                        "success": True,
                        "error": None,
                        "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                    }
                    if args.get("result_type") == "VALUE":
                        inner = {"success": True, "context": {"output": "{'a': True}", "result": {"a": True}}}
                    elif args.get("result_type") == "NONE":
                        inner = {"success": True, "context": {"output": "", "result": ""}}
                    elif code == "None":
                        inner = {"success": True, "context": {"output": "null", "result": None}}
                    elif code == "'ok'":
                        inner = {"success": True, "context": {"output": '"ok"', "result": "ok"}}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                            "structuredContent": {
                                "success": True,
                                "context": {"result": inner.get("context", {}).get("result", "")},
                            },
                        },
                    }
            raw = json.dumps(payload, ensure_ascii=False)
            return 200, raw, json.loads(raw), {}

        return fake

    valid_flat = {"success": False, "error": "SyntaxError", "message": diagnostic}
    valid_text = dict(valid_flat)
    valid_native = dict(valid_flat)
    # Valid single representations remain accepted.
    for flat, native, text in (
        (valid_flat, None, None),
        (None, valid_native, None),
        (None, None, valid_text),
        (valid_flat, valid_native, valid_text),
    ):
        monkeypatch.setattr(vr, "_do_request", make_fake(flat, native, text))
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 0
    # Flat success must not excuse a native failure with a missing or true status.
    for bad_native in (
        {"success": True, "error": "SyntaxError", "message": diagnostic},
        {"error": "SyntaxError", "message": diagnostic},
        {"success": False, "error": "SyntaxError", "message": "generic failure"},
    ):
        monkeypatch.setattr(vr, "_do_request", make_fake(valid_flat, bad_native, valid_text))
        assert vr.run_trace("http://gateway.invalid", trace, dry_run=False, verbose=False) == 1


def _flat_good_native_variant_fake(step_matcher, native, text=None, flat_error=None, drop_flat_field=None):
    """Return a valid direct-MCP fake where one late step emits a flat error
    alongside a contradicting native envelope or content text.

    ``flat_error`` overrides the flat error code and ``drop_flat_field`` omits
    a field from the flat envelope, so a correct text/native envelope cannot
    mask a contradictory or incomplete flat error. Every other step returns a
    fully valid representation so a failing replay proves the named step's
    assertions, not an earlier one.
    """

    def fake(base, method, path, body, headers, timeout):
        if path == "/v1/search":
            payload = {"total": 1, "hits": [{"tool_slug": "maya.abc.execute_python", "has_schema": True}]}
        elif path == "/v1/describe":
            payload = {
                "record": {"loaded": True, "has_schema": True, "instance_id": "id-1"},
                "tool": {
                    "name": "execute_python",
                    "inputSchema": {"properties": {"result_type": {"enum": ["JSON", "NONE", "VALUE"]}}},
                },
            }
        elif path.endswith("/context"):
            payload = {"instance_id": "id-1", "mcp_url": "http://host.invalid/tunnel/one/mcp"}
        else:
            arguments = body.get("params", {}).get("arguments", body.get("arguments", {}))
            code = arguments.get("code", "")
            if step_matcher(code):
                result = {"success": False}
                if flat_error is not None:
                    # Keep every other field a valid syntax-error envelope so
                    # only the error code itself contradicts the text/native.
                    result.update(
                        {
                            "error": flat_error,
                            "message": f"{flat_error}: invalid syntax",
                            "context": {"traceback": "SyntaxError: invalid syntax"},
                        }
                    )
                elif "nan" in code:
                    result["error"] = "non_serializable_result"
                else:
                    result.update({"error": "SyntaxError", "message": "SyntaxError: invalid syntax"})
                if drop_flat_field is not None:
                    result.pop(drop_flat_field, None)
                if native is not None:
                    result["structuredContent"] = dict(native)
                if text is not None:
                    result["content"] = [{"type": "text", "text": json.dumps(text, ensure_ascii=False)}]
                payload = {"jsonrpc": "2.0", "id": 1, "result": result}
            else:
                if "nan" in code:
                    inner = {"success": False, "error": "non_serializable_result"}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                            "structuredContent": dict(inner),
                        },
                    }
                elif code.startswith("def broken"):
                    inner = {"success": False, "error": "SyntaxError", "message": "SyntaxError: invalid syntax"}
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}],
                            "structuredContent": dict(inner),
                        },
                    }
                else:
                    value = {"label": "中文", "ok": True, "items": [1, None]}
                    if arguments.get("result_type") == "NONE":
                        inner = {"success": True, "context": {"output": "", "result": ""}}
                    elif arguments.get("result_type") == "VALUE":
                        inner = {"success": True, "context": {"output": "{'a': True}", "result": {"a": True}}}
                    elif code in ("None", "'ok'"):
                        v = None if code == "None" else "ok"
                        inner = {"success": True, "context": {"output": json.dumps(v), "result": v}}
                    else:
                        inner = {
                            "success": True,
                            "context": {"output": json.dumps(value, ensure_ascii=False), "result": value},
                        }
                    payload = {
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {"content": [{"type": "text", "text": json.dumps(inner, ensure_ascii=False)}]},
                    }
        raw = json.dumps(payload, ensure_ascii=False)
        return 200, raw, json.loads(raw), {}

    return fake


def test_nan_step_contradictory_text_is_rejected(monkeypatch):
    """A correct flat NaN error must not excuse emitted text reporting success."""
    vr = _load_replay_module()
    fake = _flat_good_native_variant_fake(
        lambda code: "nan" in code,
        native={"success": False, "error": "non_serializable_result"},
        text={"success": True, "error": None},
    )
    assert _run_direct_trace(vr, monkeypatch, fake) == 1


def test_syntax_step_wrong_native_error_is_rejected(monkeypatch):
    """A correct flat syntax error must not excuse a native permission error."""
    vr = _load_replay_module()
    fake = _flat_good_native_variant_fake(
        lambda code: code.startswith("def broken"),
        native={"success": False, "error": "permission_denied", "message": "invalid syntax"},
    )
    assert _run_direct_trace(vr, monkeypatch, fake) == 1


def test_nan_step_flat_wrong_error_with_good_envelopes_is_rejected(monkeypatch):
    """A correct text/native envelope must not excuse a flat permission error."""
    vr = _load_replay_module()
    good = {"success": False, "error": "non_serializable_result"}
    fake = _flat_good_native_variant_fake(
        lambda code: "nan" in code,
        native=dict(good),
        text=dict(good),
        flat_error="permission_denied",
    )
    assert _run_direct_trace(vr, monkeypatch, fake) == 1


def test_syntax_step_flat_wrong_error_with_good_envelopes_is_rejected(monkeypatch):
    """A correct text/native envelope must not excuse a flat permission error."""
    vr = _load_replay_module()
    good = {"success": False, "error": "SyntaxError", "message": "SyntaxError: invalid syntax"}
    fake = _flat_good_native_variant_fake(
        lambda code: code.startswith("def broken"),
        native=dict(good),
        text=dict(good),
        flat_error="permission_denied",
    )
    assert _run_direct_trace(vr, monkeypatch, fake) == 1


@pytest.mark.parametrize(
    ("step", "matcher", "good"),
    [
        ("nan", lambda code: "nan" in code, {"success": False, "error": "non_serializable_result"}),
        (
            "syntax",
            lambda code: code.startswith("def broken"),
            {"success": False, "error": "SyntaxError", "message": "SyntaxError: invalid syntax"},
        ),
    ],
)
@pytest.mark.parametrize("missing", ["success", "error"])
def test_late_step_incomplete_flat_result_is_rejected(monkeypatch, step, matcher, good, missing):
    """A correct text/native envelope must not excuse a flat result missing success or error."""
    vr = _load_replay_module()
    fake = _flat_good_native_variant_fake(
        matcher,
        native=dict(good),
        text=dict(good),
        drop_flat_field=missing,
    )
    assert _run_direct_trace(vr, monkeypatch, fake) == 1
