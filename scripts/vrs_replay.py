#!/usr/bin/env python3
r"""Verified Regression Suite (VRS) — replay HTTP traces against a gateway or per-DCC REST surface.

Usage:
  python scripts/vrs_replay.py --base-url http://127.0.0.1:9765 \
      --trace tests/vrs/traces/gateway-smoke.jsonl

Environment:
  VRS_HTTP_TIMEOUT_SECS — request timeout (default 120)

Exit codes:
  0 — all steps passed, or trace was skipped by skip_preflight (e.g. no matching hosts).
  1 — a step failed or the trace file was invalid.
"""

import argparse
import json
from pathlib import Path
import sys
import time
from typing import Any
from typing import Dict
from typing import List
from typing import Mapping
from typing import Optional
from typing import Tuple
import urllib.error
import urllib.parse
import urllib.request


def _get_by_pointer(data: Any, pointer: str) -> Any:
    """Resolve a /-separated pointer (JSON Pointer-like, no escapes). Empty returns root."""
    if data is _PARSE_FAILED:
        return None
    if not pointer or pointer == "/":
        return data
    cur: Any = data
    for part in pointer.strip("/").split("/"):
        if cur is None:
            return None
        if isinstance(cur, list):
            try:
                index = int(part)
            except ValueError:
                return None
            if index < 0 or index >= len(cur):
                return None
            cur = cur[index]
        elif isinstance(cur, dict):
            cur = cur.get(part)
        else:
            return None
    return cur


_MISSING = object()
_PARSE_FAILED = object()


def _get_by_pointer_strict(document: Any, pointer: str) -> Any:
    """Like ``_get_by_pointer``, but distinguish a missing path from JSON null."""
    if document is _PARSE_FAILED:
        return _MISSING
    if not pointer.startswith("/"):
        return _get_by_pointer(document, pointer)
    cur = document
    for raw_part in pointer.split("/")[1:]:
        part = raw_part.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, list):
            try:
                index = int(part)
            except ValueError:
                return _MISSING
            if index < 0 or index >= len(cur):
                return _MISSING
            cur = cur[index]
        elif isinstance(cur, dict):
            if part not in cur:
                return _MISSING
            cur = cur[part]
        else:
            return _MISSING
    return cur


def _json_subset_match(big: Any, small: Any) -> bool:
    """Return whether *small* is a recursive subset of *big* (dict keys; list index-wise).

    Leaf values are compared by JSON type as well as value: Python treats
    ``True == 1`` and ``False == 0``, which let a numeric ``result.ok`` pass
    an expected boolean ``true``. JSON booleans and numbers are distinct
    types, so a replay must reject that mismatch.
    """
    if isinstance(small, dict):
        if not isinstance(big, dict):
            return False
        return all(k in big and _json_subset_match(big[k], v) for k, v in small.items())
    if isinstance(small, list):
        if not isinstance(big, list) or len(big) < len(small):
            return False
        return all(_json_subset_match(big[i], small[i]) for i in range(len(small)))
    return _json_equal(big, small)


def _json_subset_unordered(big: Any, small: Any) -> bool:
    """Order-insensitive subset match: lists are treated as membership sets.

    Schema enums are unordered; a tool declaring
    ``["JSON", "NONE", "VALUE", "REPR"]`` satisfies the same contract as
    ``["NONE", "VALUE", "JSON", "REPR"]``. Index-wise comparison would
    wrongly skip such a tool. Leaf values still use strict JSON typing.
    """
    if isinstance(small, dict):
        if not isinstance(big, dict):
            return False
        return all(k in big and _json_subset_unordered(big[k], v) for k, v in small.items())
    if isinstance(small, list):
        if not isinstance(big, list):
            return False
        return all(any(_json_equal(item, want) for item in big) for want in small)
    return _json_equal(big, small)


def _json_value_at_except_enum_order(document: Any, spec: Any) -> bool:
    """Check an enum-list subset at a pointer for the discovery probe.

    A tool declaring extra modes (for example `REPR` in addition to the modes
    the trace invokes) is still eligible; the required modes must all appear,
    in any order. A non-list value is a broken declaration and fails.
    """
    if not isinstance(spec, dict) or "pointer" not in spec or "equals" not in spec:
        return False
    value = _get_by_pointer_strict(document, str(spec["pointer"]))
    if value is _MISSING:
        return False
    if not isinstance(value, list):
        # A malformed enum is a broken tool declaration, not "this tool lacks
        # the required modes": fail the probe loudly instead of letting the
        # candidate be silently skipped.
        raise ValueError("enum declaration is not a list at " + str(spec["pointer"]))
    return _json_subset_unordered(value, spec["equals"])


def _json_equal(big: Any, small: Any) -> bool:
    """Deep JSON equality with distinct boolean and number types.

    Python's ``True == 1`` would otherwise let a numeric ``1`` in a decoded
    JSON document satisfy an expected boolean ``true``.
    """
    if isinstance(small, bool) != isinstance(big, bool):
        return False
    if isinstance(small, dict) and isinstance(big, dict):
        return small.keys() == big.keys() and all(_json_equal(big[k], v) for k, v in small.items())
    if isinstance(small, list) and isinstance(big, list):
        return len(small) == len(big) and all(_json_equal(big[i], v) for i, v in enumerate(small))
    return big == small


def _diagnostic_text(envelope: Any) -> str:
    """Concatenate the human-readable diagnostic fields of one error envelope.

    Searching the raw JSON text is unsound: an unrelated ``_meta`` note or a
    different envelope can contain e.g. ``invalid syntax`` while the envelope
    under test carries only a generic message. Only the envelope's own
    ``message`` and ``traceback`` fields describe what that tool result saw.
    ``context.traceback`` is included because the host dispatcher reports
    exception details there.
    """
    parts: List[str] = []
    if not isinstance(envelope, dict):
        return ""
    for key in ("message", "traceback"):
        value = envelope.get(key)
        if isinstance(value, str):
            parts.append(value)
    context = envelope.get("context")
    if isinstance(context, dict):
        for key in ("message", "traceback", "stderr"):
            value = context.get(key)
            if isinstance(value, str):
                parts.append(value)
    return "\n".join(parts)


def _json_text_at_pointer(parsed: Any, pointer: str) -> Optional[str]:
    """Return a JSON-encoded string field addressed by a JSON pointer.

    Script-tool results carry a JSON document inside a string field (for
    example an MCP ``content[0].text`` envelope, or ``context.output``).
    Asserting on the raw substring of an error message is not enough: a
    JSON-RPC error may mention the same words. Decoding the string first
    lets a trace pin the *value* a tool actually returned. Returns ``None``
    when the pointer is missing or the field is not a string.
    """
    value = _get_by_pointer_strict(parsed, pointer)
    return value if isinstance(value, str) else None


def _substitute_captures(obj: Any, captures: Mapping[str, str]) -> Any:
    if isinstance(obj, str):
        out = obj
        for k, v in captures.items():
            out = out.replace("{{capture:" + k + "}}", v)
        return out
    if isinstance(obj, list):
        return [_substitute_captures(x, captures) for x in obj]
    if isinstance(obj, dict):
        return {k: _substitute_captures(v, captures) for k, v in obj.items()}
    return obj


def _do_request(
    base: str,
    method: str,
    path: str,
    body: Optional[Any],
    extra_headers: Optional[Mapping[str, Any]],
    timeout: float,
) -> Tuple[int, str, Any, Dict[str, str]]:
    url = base.rstrip("/") + path
    data_bytes: Optional[bytes] = None
    headers = {"Accept": "application/json", "Content-Type": "application/json"}
    if extra_headers:
        for key, value in extra_headers.items():
            if value is not None:
                headers[str(key)] = str(value)
    if body is not None:
        data_bytes = json.dumps(body).encode("utf-8")
    req = urllib.request.Request(url, data=data_bytes, headers=headers, method=method.upper())
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            try:
                parsed: Any = _strict_json_loads(raw)
            except (ValueError, TypeError):
                # Distinguish a non-JSON body from a legitimate JSON `null`:
                # pointer assertions must reject HTML/error pages rather than
                # treating them as a valid empty value.
                parsed = _PARSE_FAILED
            return resp.status, raw, parsed, {k.lower(): v for k, v in resp.headers.items()}
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        try:
            parsed = _strict_json_loads(raw)
        except (ValueError, TypeError):
            parsed = _PARSE_FAILED
        return e.code, raw, parsed, {k.lower(): v for k, v in e.headers.items()}


def _strict_json_loads(text: str) -> Any:
    """Parse JSON, rejecting non-standard constants such as NaN/Infinity.

    Python's ``json.loads`` accepts ``NaN`` by default, which is not valid
    JSON. A script contract that promises JSON must reject such a response.
    """
    return json.loads(
        text, parse_constant=lambda value: (_ for _ in ()).throw(ValueError("invalid JSON constant: " + value))
    )


def _check_expect(
    status: int,
    raw_body: str,
    parsed: Any,
    headers: Mapping[str, str],
    expect: Mapping[str, Any],
) -> Optional[str]:
    exp_status = expect.get("status")
    if exp_status is not None:
        allowed = exp_status if isinstance(exp_status, list) else [exp_status]
        if status not in allowed:
            return f"status {status} not in expected {allowed}"
    if "body_contains" in expect:
        needle = str(expect["body_contains"])
        if needle not in raw_body:
            return f"body does not contain substring {needle!r}"
    if "body_contains_all" in expect:
        needles = expect["body_contains_all"]
        if not isinstance(needles, list):
            return "body_contains_all must be a list"
        missing = [str(needle) for needle in needles if str(needle) not in raw_body]
        if missing:
            return f"body does not contain substring(s) {missing!r}"
    if "body_not_contains" in expect:
        forbidden = expect["body_not_contains"]
        needles = forbidden if isinstance(forbidden, list) else [forbidden]
        present = [str(needle) for needle in needles if str(needle) in raw_body]
        if present:
            return f"body contains forbidden substring(s) {present!r}"
    if "json_subset" in expect:
        # A non-JSON body (HTML error page, empty response, proxy text) must
        # fail the assertion. Silent success here made traces pass when the
        # backend returned five HTML 200 responses instead of tool results.
        # Re-parse the raw body so a legitimate JSON `null` is still valid.
        try:
            _json_body = _strict_json_loads(raw_body)
        except (ValueError, TypeError):
            return f"json_subset requires a JSON response body; got non-JSON body {raw_body[:500]!r}"
        if not _json_subset_match(_json_body, expect["json_subset"]):
            return f"json_subset mismatch; got {_json_body!r}"
    if "json_subset_unordered" in expect:
        try:
            _json_body = _strict_json_loads(raw_body)
        except (ValueError, TypeError):
            return f"json_subset_unordered requires a JSON response body; got non-JSON body {raw_body[:500]!r}"
        if not _json_subset_unordered(_json_body, expect["json_subset_unordered"]):
            return f"json_subset_unordered mismatch; got {_json_body!r}"
    if "json_subset_unordered_at" in expect:
        spec = expect["json_subset_unordered_at"]
        if not isinstance(spec, dict) or "pointer" not in spec or "subset" not in spec:
            return "json_subset_unordered_at must be an object with 'pointer' and 'subset'"
        value = _get_by_pointer_strict(parsed, str(spec["pointer"]))
        if value is _MISSING:
            return f"json_subset_unordered_at pointer {spec['pointer']!r} is missing"
        options = spec["subset"]
        if not isinstance(options, list):
            return "json_subset_unordered_at subset must be a list of accepted values"
        if not any(_json_equal(value, option) for option in options):
            return f"json_subset_unordered_at {spec['pointer']!r} mismatch; got {value!r}"
    if "json_subset_unordered_at_any" in expect:
        # Several representations of the same error code may coexist (a flat
        # result and native structuredContent). Each listed pointer that is
        # present must carry an accepted value, so a correct envelope cannot
        # mask a contradictory error code in another one.
        specs = expect["json_subset_unordered_at_any"]
        if not isinstance(specs, list) or not specs:
            return "json_subset_unordered_at_any must be a non-empty list"
        for nested in specs:
            if not isinstance(nested, dict) or "pointer" not in nested or "subset" not in nested:
                return "each json_subset_unordered_at_any entry needs 'pointer' and 'subset'"
            value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
            if value is _MISSING:
                continue
            options = nested["subset"]
            if not isinstance(options, list):
                return "json_subset_unordered_at_any subset must be a list of accepted values"
            if not any(_json_equal(value, option) for option in options):
                return f"json_subset_unordered_at_any {nested['pointer']!r} mismatch; got {value!r}"
    if "json_require_at_if_envelope" in expect:
        # When one of the envelope's fields is actually emitted, every listed
        # field must be present and equal to its expected value. Unlike the
        # `*_if_present` checks, a missing field on an emitted envelope is a
        # failure, so a correct text/native representation cannot excuse an
        # incomplete flat result. When none of the marker fields exists (a
        # different declared representation), the check is skipped.
        spec = expect["json_require_at_if_envelope"]
        if not isinstance(spec, dict) or "markers" not in spec or "fields" not in spec:
            return "json_require_at_if_envelope needs 'markers' and 'fields'"
        markers = spec["markers"]
        if not isinstance(markers, list) or not markers:
            return "json_require_at_if_envelope markers must be a non-empty list"
        if any(_get_by_pointer_strict(parsed, str(marker)) is not _MISSING for marker in markers):
            fields = spec["fields"]
            if not isinstance(fields, list) or not fields:
                return "json_require_at_if_envelope fields must be a non-empty list"
            for nested in fields:
                if not isinstance(nested, dict) or "pointer" not in nested:
                    return "each json_require_at_if_envelope field needs 'pointer' and a value expectation"
                has_equals = "equals" in nested
                has_equals_any = "equals_any" in nested
                if has_equals == has_equals_any:
                    return "each json_require_at_if_envelope field needs exactly one of 'equals' or 'equals_any'"
                if has_equals_any and not isinstance(nested["equals_any"], list):
                    return "json_require_at_if_envelope equals_any must be a list"
                value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
                if value is _MISSING:
                    return f"json_require_at_if_envelope pointer {nested['pointer']!r} is missing"
                if has_equals:
                    if not _json_equal(value, nested["equals"]):
                        return f"json_require_at_if_envelope {nested['pointer']!r} {value!r} != {nested['equals']!r}"
                elif not any(_json_equal(value, option) for option in nested["equals_any"]):
                    return (
                        f"json_require_at_if_envelope {nested['pointer']!r} {value!r} not in {nested['equals_any']!r}"
                    )
    if "json_equals" in expect:
        # Whole-document strict equality: an extra list item or object key fails.
        try:
            _json_body = _strict_json_loads(raw_body)
        except (ValueError, TypeError):
            return f"json_equals requires a JSON response body; got non-JSON body {raw_body[:500]!r}"
        if not _json_equal(_json_body, expect["json_equals"]):
            return f"json_equals mismatch; got {_json_body!r}"
    if "value_any" in expect:
        # Accept any one of several strict (pointer, value) pairs. Used for
        # legacy VALUE mode, whose result may be a structured object or plain
        # text depending on the tool's declared representation.
        options = expect["value_any"]
        if not isinstance(options, list) or not options:
            return "value_any must be a non-empty list"
        for nested in options:
            if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                return "each value_any entry needs 'pointer' and 'equals'"
        # When a text representation is emitted, it wins: a correct structured
        # value must not mask a wrong legacy output string.
        text_present = any(
            str(nested["pointer"]).endswith("/output")
            and _get_by_pointer_strict(parsed, str(nested["pointer"])) is not _MISSING
            for nested in options
        )
        matched = False
        for nested in options:
            pointer = str(nested["pointer"])
            value = _get_by_pointer_strict(parsed, pointer)
            if text_present and not pointer.endswith("/output"):
                continue
            if value is not _MISSING and _json_equal(value, nested["equals"]):
                matched = True
                break
        if not matched:
            return "value_any: none of the expected representations found"
    if "json_result_text_at" in expect:
        # A script result may be returned only as a structured value, only as
        # JSON text in context.output, or both. Assert whichever representation
        # the tool actually declares, and never reject a successful result just
        # because a documented metadata field (message, _meta, stdout, ...) is
        # also present.
        spec = expect["json_result_text_at"]
        if not isinstance(spec, dict) or "pointer" not in spec:
            return "json_result_text_at must be an object with 'pointer'"
        pointer = str(spec["pointer"])
        raw_text = _get_by_pointer_strict(parsed, pointer)
        if raw_text is not _MISSING:
            if "text_equals" in spec:
                # Legacy VALUE/NONE output is plain text, not a JSON document.
                if raw_text != spec["text_equals"]:
                    return f"json_result_text_at {pointer!r} text {raw_text!r} != {spec['text_equals']!r}"
            else:
                if not isinstance(raw_text, str):
                    return f"json_result_text_at pointer {pointer!r} is not a string: {raw_text!r}"
                try:
                    decoded = _strict_json_loads(raw_text)
                except (ValueError, TypeError) as exc:
                    return f"json_result_text_at {pointer!r} is not valid JSON: {exc}; got {raw_text[:500]!r}"
                compared = decoded
                if "value_pointer" in spec:
                    compared = _get_by_pointer_strict(decoded, str(spec["value_pointer"]))
                    if compared is _MISSING:
                        return f"json_result_text_at {pointer!r} has no value at {spec['value_pointer']!r}"
                if "equals" in spec and not _json_equal(compared, spec["equals"]):
                    return f"json_result_text_at {pointer!r} value {compared!r} != expected {spec['equals']!r}"
        elif "require_value_when_text_missing" in spec:
            # A tool that emits only a structured result still needs a real
            # value: plain `success: true` or a wrong value must not pass.
            nested = spec["require_value_when_text_missing"]
            if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                return "require_value_when_text_missing needs 'pointer' and 'equals'"
            value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
            if value is _MISSING:
                return f"json_result_text_at {nested['pointer']!r} is missing when output text is absent"
            if not _json_equal(value, nested["equals"]):
                return (
                    f"json_result_text_at {nested['pointer']!r} {value!r} "
                    f"!= {nested['equals']!r} when output text is absent"
                )
    if "json_value_at_any" in expect:
        # MCP may expose the tool result directly under /result or as a native
        # structuredContent payload. Both are valid representations.
        options = expect["json_value_at_any"]
        if not isinstance(options, list) or not options:
            return "json_value_at_any must be a non-empty list"
        for nested in options:
            if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                return "each json_value_at_any entry needs 'pointer' and 'equals'"
        matched = False
        for nested in options:
            value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
            if value is not _MISSING and _json_equal(value, nested["equals"]):
                matched = True
                break
        if not matched:
            return "json_value_at_any: none of the expected representations found"
    if "json_fields_if_present" in expect:
        # When an MCP native container (structuredContent) is emitted, the
        # status flag is mandatory and every listed context field is checked.
        # A listed field may be marked optional (structured-only tools need
        # not emit context.output), but an emitted field must have the right
        # value. A missing status is a broken result, not permission to fall
        # back to the text representation.
        spec = expect["json_fields_if_present"]
        if not isinstance(spec, dict) or "container" not in spec or "fields" not in spec:
            return "json_fields_if_present needs 'container' and 'fields'"
        container = _get_by_pointer_strict(parsed, str(spec["container"]))
        if container is not _MISSING:
            fields = spec["fields"]
            if not isinstance(fields, list) or not fields:
                return "json_fields_if_present fields must be a non-empty list"
            for nested in fields:
                if not isinstance(nested, dict) or "pointer" not in nested:
                    return "each json_fields_if_present field needs 'pointer' and a value expectation"
                has_equals = "equals" in nested
                has_equals_json = "equals_json" in nested
                has_equals_any = "equals_any" in nested
                has_contains = "contains" in nested
                if sum((has_equals, has_equals_json, has_equals_any, has_contains)) != 1:
                    return (
                        "each json_fields_if_present field needs exactly one of "
                        "'equals', 'equals_json', 'equals_any' or 'contains'"
                    )
                if has_equals_any and not isinstance(nested["equals_any"], list):
                    return "json_fields_if_present equals_any must be a list"
                if has_contains and not isinstance(nested["contains"], str):
                    return "json_fields_if_present contains must be a string"
                value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
                if value is _MISSING:
                    if nested.get("optional"):
                        continue
                    return f"json_fields_if_present pointer {nested['pointer']!r} is missing"
                if has_equals_json:
                    # A native structuredContent field may carry the same JSON
                    # document as a string with different whitespace or key
                    # order. Decode it with strict JSON rules and compare the
                    # value, while still requiring the field to be present.
                    if not isinstance(value, str):
                        return f"json_fields_if_present {nested['pointer']!r} is not a string: {value!r}"
                    try:
                        decoded = _strict_json_loads(value)
                    except (ValueError, TypeError) as exc:
                        return (
                            f"json_fields_if_present {nested['pointer']!r} is not valid JSON: "
                            f"{exc}; got {value[:500]!r}"
                        )
                    expected = nested["equals_json"]
                    if not _json_equal(decoded, expected):
                        return (
                            f"json_fields_if_present {nested['pointer']!r} decoded {decoded!r} != expected {expected!r}"
                        )
                elif has_equals_any:
                    if not any(_json_equal(value, option) for option in nested["equals_any"]):
                        return f"json_fields_if_present {nested['pointer']!r} {value!r} not in {nested['equals_any']!r}"
                elif has_contains:
                    if not isinstance(value, str) or nested["contains"] not in value:
                        return f"json_fields_if_present {nested['pointer']!r} does not contain {nested['contains']!r}"
                elif not _json_equal(value, nested["equals"]):
                    return f"json_fields_if_present {nested['pointer']!r} {value!r} != {nested['equals']!r}"
    if "json_any_of" in expect:
        # At least one complete branch must match. A branch only counts as a
        # match when it also pins a real result with a mandatory assertion, so
        # an HTTP 200 with no tool result cannot satisfy every `*_if_present`
        # check vacuously and report a false pass. A `json_subset` over a
        # known error status/identity, a `json_value_at`, or a `json_text_at`
        # proves the tool actually answered with an error result.
        branches = expect["json_any_of"]
        if not isinstance(branches, list) or not branches:
            return "json_any_of must be a non-empty list"
        mandatory = (
            "json_subset",
            "json_subset_unordered",
            "json_subset_unordered_at",
            "json_equals",
            "json_value_at",
            "json_text_at",
        )

        def _branch_matches(branch: Any) -> bool:
            if not isinstance(branch, dict):
                return False
            if not any(key in branch for key in mandatory):
                return False
            return _check_expect(status, raw_body, parsed, headers, branch) is None

        if not any(_branch_matches(branch) for branch in branches):
            return "json_any_of: no complete branch matched"
    for key in ("json_value_at_if_present", "json_value_at_if_present_2"):
        # MCP native structuredContent may coexist with content text. When it
        # is emitted it must agree with the text result; when absent, the text
        # representation alone is sufficient. The second key lets one branch
        # validate two independent emitted fields (e.g. an inner tool result
        # and the outer MCP isError flag).
        if key not in expect:
            continue
        nested = expect[key]
        if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
            return f"{key} needs 'pointer' and 'equals'"
        value = _get_by_pointer_strict(parsed, str(nested["pointer"]))
        if value is not _MISSING and not _json_equal(value, nested["equals"]):
            return f"{key} {nested['pointer']!r} {value!r} != {nested['equals']!r}"
    if "json_value_at" in expect:
        spec = expect["json_value_at"]
        if not isinstance(spec, dict) or "pointer" not in spec or "equals" not in spec:
            return "json_value_at must be an object with 'pointer' and 'equals'"
        value = _get_by_pointer_strict(parsed, str(spec["pointer"]))
        if value is _MISSING:
            return f"json_value_at pointer {spec['pointer']!r} is missing"
        # Exact deep equality: a list with an extra element fails, unlike the
        # prefix semantics of json_subset. This pins values such as a decoded
        # script JSON result without allowing trailing garbage in arrays.
        if not _json_equal(value, spec["equals"]):
            return f"json_value_at {spec['pointer']!r} decoded {value!r} != expected {spec['equals']!r}"
    for key in ("json_contains_any_if_present", "json_contains_any_if_present_2"):
        if key not in expect:
            continue
        # When an envelope is actually present (its status pointer matches),
        # at least one candidate field must carry the diagnostic. Each emitted
        # representation is checked separately.
        spec = expect[key]
        if not isinstance(spec, dict) or "when" not in spec or "candidates" not in spec:
            return "json_contains_any_if_present needs 'when' and 'candidates'"
        when = spec["when"]
        if not isinstance(when, dict) or "pointer" not in when or "equals" not in when:
            return "json_contains_any_if_present when needs 'pointer' and 'equals'"
        candidates = spec["candidates"]
        if not isinstance(candidates, list) or not candidates:
            return "json_contains_any_if_present candidates must be a non-empty list"
        for candidate in candidates:
            if not isinstance(candidate, dict) or "pointer" not in candidate or "contains" not in candidate:
                return "each json_contains_any_if_present candidate needs 'pointer' and 'contains'"
        trigger = _get_by_pointer_strict(parsed, str(when["pointer"]))
        if trigger is not _MISSING and _json_equal(trigger, when["equals"]):
            matched = False
            for candidate in candidates:
                value = _get_by_pointer_strict(parsed, str(candidate["pointer"]))
                if isinstance(value, str) and str(candidate["contains"]) in value:
                    matched = True
                    break
            if not matched:
                return f"json_contains_any_if_present no candidate contains {spec['candidates']!r}"
    if "json_text_at_if_present" in expect:
        # Same decoded-JSON checks as json_text_at, but skipped when the
        # representation is absent. Used where a tool may emit either a flat
        # result, native structuredContent, or an MCP content-text envelope.
        spec = expect["json_text_at_if_present"]
        if not isinstance(spec, dict) or "pointer" not in spec:
            return "json_text_at_if_present must be an object with 'pointer'"
        text = _get_by_pointer_strict(parsed, str(spec["pointer"]))
        if text is not _MISSING:
            if not isinstance(text, str):
                return f"json_text_at_if_present pointer {spec['pointer']!r} is not a string"
            try:
                decoded = _strict_json_loads(text)
            except (ValueError, TypeError) as exc:
                return f"json_text_at_if_present pointer {spec['pointer']!r} is not valid JSON: {exc}"
            compared = decoded
            if "value_pointer" in spec:
                compared = _get_by_pointer_strict(decoded, str(spec["value_pointer"]))
                if compared is _MISSING:
                    return f"json_text_at_if_present {spec['value_pointer']!r} is missing"
            if "value_subset" in spec:
                options = spec["value_subset"]
                if not isinstance(options, list) or not any(_json_equal(compared, option) for option in options):
                    return f"json_text_at_if_present value {compared!r} not in {options!r}"
            if "value_pointers" in spec:
                nested_specs = spec["value_pointers"]
                if not isinstance(nested_specs, list):
                    return "json_text_at_if_present value_pointers must be a list"
                for nested in nested_specs:
                    if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                        return "each json_text_at_if_present value_pointers entry needs 'pointer' and 'equals'"
                    value = _get_by_pointer_strict(decoded, str(nested["pointer"]))
                    if value is _MISSING or not _json_equal(value, nested["equals"]):
                        return f"json_text_at_if_present {nested['pointer']!r} missing or wrong"
            if "contains_all" in spec:
                needles = spec["contains_all"]
                if not isinstance(needles, list) or not needles:
                    return "json_text_at_if_present contains_all must be a non-empty list"
                diagnostic = _diagnostic_text(decoded)
                missing = [str(needle) for needle in needles if str(needle) not in diagnostic]
                if missing:
                    return f"json_text_at_if_present missing diagnostic(s) {missing!r}"
            if "subset" in spec and not _json_subset_match(decoded, spec["subset"]):
                return f"json_text_at_if_present subset mismatch; got {decoded!r}"
    if "json_text_at" in expect:
        spec = expect["json_text_at"]
        if not isinstance(spec, dict) or "pointer" not in spec:
            return "json_text_at must be an object with 'pointer'"
        text = _json_text_at_pointer(parsed, str(spec["pointer"]))
        if text is None:
            return f"json_text_at pointer {spec['pointer']!r} is not a string field"
        try:
            decoded = _strict_json_loads(text)
        except (ValueError, TypeError) as exc:
            return f"json_text_at {spec['pointer']!r} is not valid JSON: {exc}; got {text[:500]!r}"
        compared = decoded
        if "value_pointer" in spec:
            compared = _get_by_pointer_strict(decoded, str(spec["value_pointer"]))
            if compared is _MISSING:
                return f"json_text_at {spec['pointer']!r} has no value at {spec['value_pointer']!r}"
        if "equals" in spec and not _json_equal(compared, spec["equals"]):
            return f"json_text_at {spec['pointer']!r} value {compared!r} != expected {spec['equals']!r}"
        if "value_subset" in spec:
            # Order-insensitive membership check inside the decoded document,
            # e.g. accept either SyntaxError or a wrapper error code.
            value = compared if "value_pointer" in spec else decoded
            options = spec["value_subset"]
            if not isinstance(options, list) or not any(_json_equal(value, option) for option in options):
                return f"json_text_at {spec['pointer']!r} value {value!r} not in {options!r}"
        if "contains_all" in spec:
            # Check the decoded envelope's own diagnostic fields, not the raw
            # JSON text: a correct message in _meta or a sibling envelope must
            # not excuse this envelope carrying only a generic failure.
            needles = spec["contains_all"]
            if not isinstance(needles, list) or not needles:
                return "json_text_at contains_all must be a non-empty list"
            diagnostic = _diagnostic_text(decoded)
            missing = [str(needle) for needle in needles if str(needle) not in diagnostic]
            if missing:
                return f"json_text_at {spec['pointer']!r} missing diagnostic(s) {missing!r}"
        if "value_pointers" in spec:
            # Several independent strict checks inside one decoded document,
            # e.g. success flag and result value on an MCP content-text envelope.
            specs = spec["value_pointers"]
            if not isinstance(specs, list):
                return "json_text_at value_pointers must be a list"
            for nested in specs:
                if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                    return "each value_pointers entry needs 'pointer' and 'equals'"
                value = _get_by_pointer_strict(decoded, str(nested["pointer"]))
                if value is _MISSING:
                    return f"json_text_at {spec['pointer']!r} has no value at {nested['pointer']!r}"
                if not _json_equal(value, nested["equals"]):
                    return f"json_text_at {spec['pointer']!r} {nested['pointer']!r} {value!r} != {nested['equals']!r}"
        if "value_pointer_equals_text" in spec:
            # A nested field may itself hold JSON text (e.g. context.output
            # inside an MCP content envelope). Decode it before comparison.
            nested = spec["value_pointer_equals_text"]
            if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                return "value_pointer_equals_text needs 'pointer' and 'equals'"
            text = _get_by_pointer_strict(decoded, str(nested["pointer"]))
            if text is not _MISSING:
                if not isinstance(text, str):
                    return f"json_text_at {spec['pointer']!r} {nested['pointer']!r} is not a string: {text!r}"
                try:
                    nested_value = json.loads(text)
                except (ValueError, TypeError) as exc:
                    return f"json_text_at {nested['pointer']!r} is not valid JSON: {exc}; got {text[:500]!r}"
                if not _json_equal(nested_value, nested["equals"]):
                    return (
                        f"json_text_at {spec['pointer']!r} {nested['pointer']!r} decoded {nested_value!r} "
                        f"!= {nested['equals']!r}"
                    )
        if "value_pointers_optional" in spec:
            # Like value_pointers, but a structured-only tool may omit the
            # field entirely; an emitted value is still checked strictly.
            specs = spec["value_pointers_optional"]
            if not isinstance(specs, list):
                return "json_text_at value_pointers_optional must be a list"
            for nested in specs:
                if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                    return "each value_pointers_optional entry needs 'pointer' and 'equals'"
                value = _get_by_pointer_strict(decoded, str(nested["pointer"]))
                if value is not _MISSING and not _json_equal(value, nested["equals"]):
                    return f"json_text_at {spec['pointer']!r} {nested['pointer']!r} {value!r} != {nested['equals']!r}"
        if "value_pointers_any" in spec:
            # At least one of these nested fields must be present and correct.
            # Used for legacy VALUE mode, which may carry text or a result.
            specs = spec["value_pointers_any"]
            if not isinstance(specs, list) or not specs:
                return "json_text_at value_pointers_any must be a non-empty list"
            text_present = any(
                isinstance(nested, dict)
                and str(nested.get("pointer", "")).endswith("/output")
                and _get_by_pointer_strict(decoded, str(nested["pointer"])) is not _MISSING
                for nested in specs
            )
            matched = False
            for nested in specs:
                if not isinstance(nested, dict) or "pointer" not in nested or "equals" not in nested:
                    return "each value_pointers_any entry needs 'pointer' and 'equals'"
                pointer = str(nested["pointer"])
                value = _get_by_pointer_strict(decoded, pointer)
                if text_present and not pointer.endswith("/output"):
                    continue
                if value is not _MISSING and _json_equal(value, nested["equals"]):
                    matched = True
                    break
            if not matched:
                return f"json_text_at {spec['pointer']!r} has none of the expected value representations"
        if "not_equals" in spec and _json_equal(decoded, spec["not_equals"]):
            return f"json_text_at {spec['pointer']!r} decoded to forbidden value {spec['not_equals']!r}"
        if "subset" in spec and not _json_subset_match(decoded, spec["subset"]):
            return f"json_text_at {spec['pointer']!r} subset mismatch; got {decoded!r}"
        if spec.get("is_null") is True and decoded is not None:
            return f"json_text_at {spec['pointer']!r} expected JSON null, got {decoded!r}"
        if spec.get("is_object") is True and not isinstance(decoded, dict):
            return f"json_text_at {spec['pointer']!r} expected a JSON object, got {decoded!r}"
    if "headers_present" in expect:
        names = expect["headers_present"]
        if not isinstance(names, list):
            return "headers_present must be a list"
        missing = [str(name).lower() for name in names if str(name).lower() not in headers]
        if missing:
            return f"missing response header(s) {missing!r}"
    if "headers_subset" in expect:
        wanted = expect["headers_subset"]
        if not isinstance(wanted, dict):
            return "headers_subset must be an object"
        mismatched = {
            str(name).lower(): value for name, value in wanted.items() if headers.get(str(name).lower()) != str(value)
        }
        if mismatched:
            return f"headers_subset mismatch; expected {mismatched!r}, got {headers!r}"
    return None


def _check_expect_any(
    status: int,
    raw_body: str,
    parsed: Any,
    headers: Mapping[str, str],
    alternatives: List[Mapping[str, Any]],
) -> Optional[str]:
    """Return None if any alternative passes; otherwise aggregate error message."""
    errs: List[str] = []
    for alt in alternatives:
        err = _check_expect(status, raw_body, parsed, headers, alt)
        if err is None:
            return None
        errs.append(f"({err})")
    return "none of expect_any matched: " + " ".join(errs)


def _run_skip_preflight(
    base: str,
    spec: Mapping[str, Any],
    timeout: float,
) -> str:
    """Return ``"skip"``, ``"run"`` or ``"error"`` for a preflight probe.

    Only a confirmed inapplicable host (a successful response whose
    ``skip_when`` condition matches) returns ``"skip"``. A failed HTTP request
    must never be treated as a skip: the caller would exit 0 and report a
    passing replay while the gateway was actually unreachable.
    """
    http = spec.get("http")
    if not isinstance(http, dict):
        return "run"
    when = spec.get("skip_when")
    if not isinstance(when, dict):
        return "run"
    method = str(http.get("method", "POST")).upper()
    path = str(http["path"])
    body = http.get("json")
    headers = http.get("headers")
    st, raw, parsed, _headers = _do_request(
        base,
        method,
        path,
        body,
        headers if isinstance(headers, dict) else None,
        timeout,
    )
    if st >= 400:
        print(f"skip_preflight: request failed status={st} body={raw[:500]!r}", file=sys.stderr)
        return "error"
    if "body_contains" in when:
        needle = str(when["body_contains"])
        if needle in raw:
            print(f"SKIP: skip_preflight matched raw body contains {needle!r}. Trace not applicable.")
            return "skip"
    if "body_not_contains" in when:
        needle = str(when["body_not_contains"])
        if needle not in raw:
            print(f"SKIP: skip_preflight matched raw body missing {needle!r}. Trace not applicable.")
            return "skip"
    ptr = str(when.get("json_pointer", "/total"))
    val = _get_by_pointer(parsed, ptr)
    if when.get("equals") is not None and val == when["equals"]:
        print(f"SKIP: skip_preflight matched ({ptr} == {val}). Trace not applicable.")
        return "skip"
    if when.get("less_than") is not None:
        try:
            thr = int(when["less_than"])
            n = int(val)  # type: ignore[arg-type]
        except (TypeError, ValueError):
            pass
        else:
            if n < thr:
                print(f"SKIP: skip_preflight matched ({ptr} == {n} < less_than={thr}). Trace not applicable.")
                return "skip"
    return "run"


def run_trace(base_url: str, trace_path: str, dry_run: bool, verbose: bool) -> int:
    """Execute one trace file; return process exit code (0 or 1)."""
    timeout = float(__import__("os").environ.get("VRS_HTTP_TIMEOUT_SECS", "120"))
    captures: Dict[str, str] = {}

    with Path(trace_path).open(encoding="utf-8") as fh:
        lines = [ln.strip() for ln in fh if ln.strip() and not ln.strip().startswith("#")]

    records: List[Any] = []
    header: Optional[Dict[str, Any]] = None
    for raw_line in lines:
        rec = json.loads(raw_line)
        if isinstance(rec, dict) and "_vrs" in rec:
            header = rec
        else:
            records.append(rec)

    sp = None
    if header:
        # Accept skip_preflight at either the top level (how these traces are
        # authored) or nested under _vrs. Reading only the nested form silently
        # ignored the skip rule and made "no applicable host" look like a failure.
        sp = header.get("skip_preflight")
        if sp is None and isinstance(header.get("_vrs"), dict):
            sp = header["_vrs"].get("skip_preflight")
    if isinstance(sp, dict) and not dry_run:
        preflight = _run_skip_preflight(base_url, sp, timeout)
        if preflight == "skip":
            return 0
        if preflight == "error":
            return 1

    for idx, step in enumerate(records, start=1):
        if not isinstance(step, dict):
            print(f"Step {idx}: invalid record (not an object)", file=sys.stderr)
            return 1
        sid = step.get("id", str(idx))
        sleep_ms = step.get("sleep_ms")
        if sleep_ms is not None:
            try:
                delay_ms = int(sleep_ms)
            except (TypeError, ValueError):
                print(f"FAIL step {sid}: sleep_ms must be an integer", file=sys.stderr)
                return 1
            if delay_ms < 0:
                print(f"FAIL step {sid}: sleep_ms must be >= 0", file=sys.stderr)
                return 1
            if dry_run:
                print(f"[dry-run] sleep {delay_ms}ms")
            else:
                if verbose:
                    print(f"--- step {sid} sleep {delay_ms}ms")
                time.sleep(delay_ms / 1000)
            continue

        http = step.get("http")
        if not isinstance(http, dict):
            print(f"Step {sid}: missing 'http'", file=sys.stderr)
            return 1
        method = str(http.get("method", "GET")).upper()
        # A step may target a different origin than --base-url. This is how
        # a trace distinguishes the gateway's own MCP surface from a live
        # host endpoint discovered via an earlier capture (direct MCP calls
        # must reach the host, not the gateway proxy). Captures are
        # substituted here too so the value can come from a prior step.
        step_base = _substitute_captures(http.get("base_url"), captures) if "base_url" in http else base_url
        if not isinstance(step_base, str) or not step_base:
            print(f"Step {sid}: base_url must be a non-empty string", file=sys.stderr)
            return 1
        # Captures are step-scoped template variables. They are substituted
        # everywhere they can legally appear — path, body, headers *and* the
        # assertions — so a trace can pin "the row I captured earlier must now
        # look like this" instead of only "some row must look like this".
        # `path` may be empty when `base_url` already is the full endpoint
        # (e.g. a captured tunnel URL such as /tunnel/<id>/mcp) — appending a
        # hard-coded "/mcp" would silently drop its path prefix.
        path = _substitute_captures(str(http.get("path", "")), captures)
        body = http.get("json")
        headers = http.get("headers")
        body = _substitute_captures(body, captures) if body is not None else None
        headers = _substitute_captures(headers, captures) if isinstance(headers, dict) else None

        if dry_run:
            suffix = json.dumps(body) if body else ""
            header_suffix = f" headers={json.dumps(headers)}" if headers else ""
            base_suffix = f" base={step_base}" if step_base != base_url else ""
            print(f"[dry-run] {method} {path}{header_suffix}{base_suffix} {suffix}")
            continue

        st, raw, parsed, response_headers = _do_request(step_base, method, path, body, headers, timeout)
        if verbose:
            print(f"--- step {sid} {method} {step_base}{path} -> {st}")

        expect = _substitute_captures(step.get("expect") or {}, captures)
        expect_any = step.get("expect_any")
        if expect_any:
            if not isinstance(expect_any, list):
                print(f"FAIL step {sid}: expect_any must be a list", file=sys.stderr)
                return 1
            # Without this the literal `{{capture:...}}` token was compared
            # against the live value and every captured assertion failed.
            expect_any = _substitute_captures(expect_any, captures)
            err = _check_expect_any(st, raw, parsed, response_headers, expect_any)
        else:
            err = _check_expect(st, raw, parsed, response_headers, expect)
        if err:
            print(f"FAIL step {sid}: {err}", file=sys.stderr)
            print(f"  status={st} body={raw[:2000]!r}", file=sys.stderr)
            return 1

        cap_specs = step.get("captures")
        if cap_specs is not None and not isinstance(cap_specs, list):
            print(f"FAIL step {sid}: captures must be a list", file=sys.stderr)
            return 1
        if cap_specs is None:
            single = step.get("capture")
            cap_specs = [single] if isinstance(single, dict) else []
        for cap in cap_specs:
            if not isinstance(cap, dict):
                print(f"FAIL step {sid}: each capture must be an object", file=sys.stderr)
                return 1
            ptr = str(cap.get("json_pointer", ""))
            key = str(cap.get("as", ""))
            if not key:
                print(f"FAIL step {sid}: capture missing 'as'", file=sys.stderr)
                return 1
            got = _get_by_pointer(parsed, ptr)
            # `where` selects the first array item (at `json_pointer`) whose
            # value at `where.json_pointer` matches `where.json_subset`, then
            # captures `select_json_pointer` from that item. Discovery can
            # therefore pick an *eligible* tool instead of blindly /hits/0
            # when an incompatible tool ranks first.
            where = cap.get("where")
            if where is not None:
                if not isinstance(where, dict) or "json_pointer" not in where:
                    print(f"FAIL step {sid}: capture where must have 'json_pointer'", file=sys.stderr)
                    return 1
                if not isinstance(got, list):
                    # An object/string/number under the discovery pointer is a
                    # broken search response, not "no candidates": treating it
                    # as an empty list let `optional` skip and exit 0 even when
                    # the endpoint never returned a candidate array at all.
                    print(
                        f"FAIL step {sid}: capture pointer {ptr!r} must resolve to a list, got {type(got).__name__}",
                        file=sys.stderr,
                    )
                    return 1
                rows = got
                verify = cap.get("verify")
                matched = None
                for row in rows:
                    field = _get_by_pointer(row, str(where["json_pointer"]))
                    predicate = where.get("json_subset", {})
                    if field is None or not _json_subset_match(field, predicate):
                        continue
                    if isinstance(verify, dict):
                        # Probe each candidate through a real endpoint (e.g.
                        # /v1/describe) and keep the first one that declares
                        # the required contract. Search ranking alone cannot
                        # see a tool's input schema properties.
                        vhttp = verify.get("http", {})
                        slug = _get_by_pointer(row, str(vhttp.get("tool_slug_pointer", "/tool_slug")))
                        vbody = _substitute_captures(vhttp.get("json"), {"slug": str(slug)})
                        path_v = str(vhttp.get("path", "/v1/describe"))
                        try:
                            st_v, raw_v, parsed_v, hdr_v = _do_request(
                                base_url,
                                str(vhttp.get("method", "POST")),
                                path_v,
                                vbody,
                                None,
                                timeout,
                            )
                        except (urllib.error.URLError, OSError) as exc:
                            print(
                                f"FAIL step {sid}: candidate probe {path_v} for {slug!r} transport error: {exc}",
                                file=sys.stderr,
                            )
                            return 1
                        # A probe that fails at the transport/HTTP layer (502,
                        # HTML body, 5xx) or returns an error/empty object is a
                        # fault, not evidence that the tool lacks the contract.
                        # Require a genuine tool declaration before treating
                        # "no result_type" as "candidate not eligible".
                        if st_v >= 400 or parsed_v is None:
                            print(
                                f"FAIL step {sid}: candidate probe {path_v} for {slug!r} failed "
                                f"(status={st_v}, body={raw_v[:200]!r})",
                                file=sys.stderr,
                            )
                            return 1
                        declares = _get_by_pointer(parsed_v, str(verify.get("declares", "/tool")))
                        schema = _get_by_pointer(declares, "/inputSchema/properties")
                        if not isinstance(declares, dict) or not isinstance(schema, dict) or not schema:
                            print(
                                f"FAIL step {sid}: candidate probe {path_v} for {slug!r} returned no readable "
                                f"input schema (status={st_v}, body={raw_v[:200]!r})",
                                file=sys.stderr,
                            )
                            return 1
                        probe_expect = verify.get("expect", {})
                        probe_ok = _check_expect(st_v, raw_v, parsed_v, hdr_v, probe_expect) is None
                        if (
                            probe_ok
                            and isinstance(probe_expect, dict)
                            and "json_value_at_except_enum_order" in probe_expect
                        ):
                            try:
                                probe_ok = _json_value_at_except_enum_order(
                                    parsed_v, probe_expect["json_value_at_except_enum_order"]
                                )
                            except ValueError as exc:
                                print(f"FAIL step {sid}: {exc}", file=sys.stderr)
                                return 1
                        if not probe_ok:
                            continue
                    matched = row
                    break
                if matched is not None:
                    select_ptr = str(cap.get("select_json_pointer", ""))
                    if not select_ptr:
                        print(f"FAIL step {sid}: capture with 'where' requires 'select_json_pointer'", file=sys.stderr)
                        return 1
                    got = _get_by_pointer(matched, select_ptr)
                    if got is None:
                        print(f"FAIL step {sid}: selected pointer {select_ptr!r} resolved to None", file=sys.stderr)
                        return 1
                else:
                    got = None
            if got is None:
                if cap.get("optional") is True:
                    print(f"SKIP: optional capture {key!r} found no matching value. Trace not applicable.")
                    return 0
                print(f"FAIL step {sid}: capture pointer {ptr!r} resolved to None", file=sys.stderr)
                return 1
            value = str(got)
            # A capture may derive a smaller value from the raw pointer, e.g.
            # the origin ("scheme://host[:port]") of a captured "mcp_url" so a
            # later step can target the host with path="/mcp".
            transform = cap.get("transform")
            if transform == "origin":
                try:
                    parsed_url = urllib.parse.urlsplit(value)
                except ValueError as exc:
                    print(f"FAIL step {sid}: capture {key!r} is not a valid URL: {exc}", file=sys.stderr)
                    return 1
                if parsed_url.scheme and parsed_url.netloc:
                    value = parsed_url.scheme + "://" + parsed_url.netloc
                else:
                    print(f"FAIL step {sid}: capture {key!r} is not an absolute URL: {value!r}", file=sys.stderr)
                    return 1
            elif transform is not None:
                print(f"FAIL step {sid}: unknown capture transform {transform!r}", file=sys.stderr)
                return 1
            captures[key] = value
            if verbose:
                print(f"  capture {key} = {captures[key]!r}")

    if dry_run:
        return 0
    print(f"OK: trace {trace_path!r} passed ({len(records)} steps).")
    return 0


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base-url", required=True, help="Gateway or per-DCC REST root (e.g. http://127.0.0.1:9765)")
    p.add_argument("--trace", required=True, help="Path to a .jsonl trace file")
    p.add_argument("--dry-run", action="store_true", help="Print steps without sending HTTP")
    p.add_argument("-v", "--verbose", action="store_true", help="Per-step logging")
    args = p.parse_args(argv)
    try:
        return run_trace(args.base_url, args.trace, args.dry_run, args.verbose)
    except FileNotFoundError:
        print(f"Trace file not found: {args.trace!r}", file=sys.stderr)
        return 1
    except json.JSONDecodeError as e:
        print(f"Invalid JSON in trace: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
