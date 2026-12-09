# Verified Regression Suite (VRS)

JSONL traces plus a zero-dependency HTTP replayer to pin **live** gateway / DCC behaviour that unit tests miss.

**Process for contributors** (naming, when to skip, PR checklist) → root [`AGENTS.md`](../../AGENTS.md) section *Verified Regression Suite (VRS)*.

## Trace format

Each trace is a UTF-8 `.jsonl` file:

1. **Optional header line** — object with `"_vrs": {"version": 1, ...}` and metadata:
   - `trace_id` — short stable id (matches GitHub issue when applicable).
   - `skip_preflight` — optional object. If present, the replayer runs one HTTP step first; when `skip_when` matches, the whole trace exits **0** (skipped, not failed). Use this when no suitable DCC instance is registered, or when fewer than *N* live rows are present (see `less_than` below).
     A preflight HTTP response with status **400 or higher** also skips the
     trace and exits **0**, even if `skip_when` did not match; the error is
     printed to stderr. Check the output to distinguish this from a pass.

2. **Step lines** — each is a JSON object:
   - `id` — optional label for logs.
   - `http` — `{ "method": "GET"|"POST", "path": "/v1/...", "headers": { ... }, "json": { ... } }` (`json` and `headers` optional). An optional `base_url` overrides the `--base-url` root for **this step only** (captures are substituted); use it to send direct MCP calls to a discovered host endpoint instead of the gateway's own `/mcp`. `path` may be omitted when `base_url` is already the full endpoint — this preserves a captured tunnel path prefix such as `/tunnel/<id>/mcp`. Direct MCP `tools/call` steps must use the MCP 2026-07-28 envelope: `Mcp-Protocol-Version`, matching `Mcp-Method`, `Mcp-Name` mirroring `params.name`, and `params._meta` with `io.modelcontextprotocol/protocolVersion` plus `io.modelcontextprotocol/clientCapabilities`.
   - `expect` — assertions (all must pass), **or** `expect_any` — list of `expect` objects (at least one must pass). Prefer asserting the **actual result value** over "an envelope came back": a JSON-RPC error or `success:false` readily satisfies a bare `body_contains`.
   - `capture` — optional `{ "json_pointer": "/hits/0/tool_slug", "as": "slug" }` after a successful step; substitutes `{{capture:slug}}` in later bodies. `captures` takes a list of such objects for multiple values per step; `transform: "origin"` derives `scheme://host[:port]` from a captured absolute URL (e.g. to target a host's `/mcp` endpoint). For discovery, `where` selects the first array item at `json_pointer` whose field at `where.json_pointer` matches `where.json_subset`; `select_json_pointer` picks the value from that item; `verify` probes each candidate through a real endpoint (e.g. `/v1/describe`) and keeps the first that passes `verify.expect`; a probe that fails at the HTTP/transport layer (4xx/5xx or non-JSON body) or does not return a genuine tool declaration with a readable `inputSchema.properties` (`verify.declares`, default `/tool` — e.g. an HTTP 200 JSON error object, `{}`, or a name-only `tool`) is a fault and fails the trace, while `optional: true` only skips (exit 0) when successful probes confirm no candidate declares the contract. If the `json_pointer` with `where` does **not** resolve to a list, the replayer fails the trace instead of treating it as an empty candidate list — an object under that pointer is a broken response, not "no eligible tool".
   - `sleep_ms` — optional delay step with no HTTP request; useful for observing health-loop effects.

### Expect fields

| Field | Meaning |
|-------|---------|
| `status` | HTTP status int, or list of allowed ints |
| `body_contains` | Substring that must appear in the raw body |
| `body_contains_all` | List of substrings that must all appear in the raw body |
| `body_not_contains` | Substring, or list of substrings, that must **not** appear in the raw body (e.g. leaked credentials) |
| `json_subset` | Recursive partial match on parsed JSON (dict leaves must match). Leaf types are strict: a JSON boolean never matches a number (Python's `True == 1` is deliberately not honored); `json_text_at.equals`/`not_equals` use the same strict deep equality. A non-JSON body (HTML error page, empty response) always fails — it never passes vacuously. |
| `json_subset_unordered` | Like `json_subset`, but lists match by membership instead of index — use for schema enums whose option order is not significant; each member is compared with exact deep equality, so a numeric `1` never satisfies a boolean `true`. |
| `json_equals` | Whole-document strict equality. Unlike `json_subset`, an extra array element or object key fails. A non-JSON body fails. |
| `json_value_at` | `{ "pointer": "/context/result", "equals": <json> }` — strict equality of the value at a JSON pointer; a missing pointer is a failure (distinct from a JSON `null` value). Use this to pin a decoded result without prefix-list laxity. |
| `json_text_at` | Decode a JSON document held in a **string** field at `pointer`, then assert `equals`, `subset`, `not_equals`, `is_null`, or `is_object`. Essential for MCP `content[0].text` envelopes and script tools whose JSON result lives in `context.output` — a substring check on the raw body cannot distinguish a real result from a similarly-worded error. `value_pointer` selects a nested value for strict `equals`; `value_pointers` checks several nested values independently (e.g. `/success` and `/context/result`); `value_subset` accepts one of several values in a decoded field; `value_pointers_any` requires at least one nested representation (legacy VALUE text or structured result). |
| `json_result_text_at` | Like `json_text_at.equals`, but the text representation is optional: a structured-only tool may omit `context.output` and still pass. An emitted value is decoded and compared exactly; `text_equals` compares plain text for legacy VALUE/NONE output; `value_pointer` selects a nested value inside the decoded document (e.g. `/context/result` in an MCP `content[0].text` envelope). `require_value_when_text_missing` checks a structured result when `context.output` is absent. |
| `value_any` | `{pointer, equals}` pairs where at least one must match. When a `*/output` field is present, only that text representation may satisfy the check — a correct structured result cannot mask wrong legacy text. |
| `json_subset_unordered_at` | `{ "pointer": ..., "subset": [accepted, values] }` — the value at `pointer` must equal one of the listed values. Used where a wrapper may change the exception class while preserving its diagnostic. |
| `json_fields_if_present` | `{container, fields}` — when the container exists, every listed field must match; fields marked `optional` may be absent. Each field has a `pointer` plus one of `equals` (strict value equality), `equals_json` (the field is JSON text: decode it first, then compare values, so whitespace and object-key order do not matter), `equals_any` (a list of permitted values), or `contains` (the field must be a string containing the given substring; non-string values do not match). Used to reject incomplete MCP `structuredContent` results while allowing structured-only envelopes that omit `context.output`. |
| `json_value_at_if_present` | A strict `{pointer, equals}` pair checked only when the pointer exists; used to reject a wrong MCP `structuredContent` result without rejecting text-only responses. |
| `json_value_at_except_enum_order` | Discovery-probe assertion: an enum array at `pointer` must include every listed member (extra declared modes are allowed, order ignored). |
| `json_value_at_any` | A list of strict `{pointer, equals}` pairs; at least one must match. Used where MCP may expose the result at `/result/context/...` or `/result/structuredContent/context/...`. |
| `json_any_of` | A list of complete assertion objects; at least one must fully match. Each branch must include a mandatory result assertion (`json_subset`, `json_subset_unordered`, `json_subset_unordered_at`, `json_equals`, `json_value_at`, or `json_text_at`), so an HTTP 200 with no tool result cannot pass by skipping every `*_if_present` check. |
| `json_contains_any_if_present` / `json_contains_any_if_present_2` | When the result addressed by `when.pointer` equals `when.equals`, at least one `candidates` entry (`{pointer, contains}`) must carry the expected diagnostic. The second key allows two independently scoped checks (for example flat and native envelopes) in one branch. |

### Script-result JSON traces

`core-6043-script-json-*.jsonl` target a **shared** script tool contract that declares `result_type` with `JSON`/`NONE`/`VALUE` modes. Discovery (`verify.expect`) requires those modes before a tool is eligible; extra declared modes and enum ordering are allowed, and these traces do **not** require adapter-specific fields such as Maya's text-output envelope. Each call pins the exact decoded result value with `json_value_at` (or `json_value_at_any` for MCP's native `structuredContent` shape); when `context.output` is emitted, it must match the same JSON value (or the plain legacy text for NONE/VALUE), and normal success metadata (`message`, `stdout`, `_meta`) is tolerated. Structured-only tools that omit `context.output` remain valid. The invalid-source step requires a structured failure whose error class is `SyntaxError` or a host wrapper such as `RuntimeError`, plus a readable `invalid syntax` diagnostic. A structured-only adapter tool that declares the same modes satisfies the trace; one that does not declare them is skipped by design.

### `skip_preflight.skip_when`

| Field | Meaning |
|-------|---------|
| `json_pointer` | Value to read from the preflight JSON body (default `/total`). |
| `equals` | Skip when the resolved value equals this (same types as JSON). |
| `less_than` | Skip when the resolved value parses as an integer **strictly less than** this (e.g. `less_than: 3` skips when `/total` is 0, 1, or 2). |
| `body_contains` | Skip when the raw preflight body contains this substring. |
| `body_not_contains` | Skip when the raw preflight body does not contain this substring. |

A trace is skipped only when a **successful** preflight response matches a
condition above. A failed preflight request (for example HTTP 503) makes the
replay exit nonzero; it is never mistaken for an inapplicable host.

### Substitution

Any string in `http.json`, `http.headers`, `http.path`, `expect`, and
`expect_any` may contain `{{capture:NAME}}` filled from prior `capture.as`
values — so a trace can pin "the row I captured earlier must now look like
this", not just "some row must look like this". Assertions are substituted
with the captures known **at that step**; a capture made by the step being
asserted is not yet available.

## Running the replayer

```bash
python scripts/vrs_replay.py --base-url http://127.0.0.1:9765 \
  --trace tests/vrs/traces/gateway-smoke.jsonl
```

Or via Just:

```bash
just vrs-replay TRACE=tests/vrs/traces/gateway-smoke.jsonl BASE=http://127.0.0.1:9765
```

Environment:

| Variable | Default | Purpose |
|----------|---------|---------|
| `VRS_HTTP_TIMEOUT_SECS` | `120` | Per-request timeout |

Exit codes: **0** success or skip; **1** failure.

Dry-run (parse + print steps; no HTTP):

```bash
python scripts/vrs_replay.py --base-url http://127.0.0.1:1 --dry-run --trace tests/vrs/traces/<file>.jsonl
```

## Traces in this repo

| File | Needs live DCC? | Purpose |
|------|-----------------|--------|
| `traces/gateway-mcp-2026.jsonl` | No | Stateless gateway discovery, tool listing, and workflow resource retrieval. |
| `traces/gateway-smoke.jsonl` | No | `GET /v1/healthz` + browse `POST /v1/search`. |
| `traces/core-1360-gateway-daemon-mode.jsonl` | No | `dcc-mcp-server gateway` daemon exposes gateway REST without a live DCC backend. |
| `traces/core-1483-gateway-runtime-supervisor.jsonl` | No | Gateway daemon exposes `/v1/readyz` lifecycle and recovery-count fields while `/v1/instances` remains empty without a registered backend (PIP-483). |
| `traces/core-2208-gateway-feedback.jsonl` | No | Gateway accepts correlated crash feedback even when the referenced DCC instance is already gone. |
| `traces/core-1361-http-instance-registration.jsonl` | No | Gateway daemon accepts remote HTTP instance register → heartbeat → path-call resolution → deregister. |
| `traces/core-1363-relay-gateway-source.jsonl` | Relay + live backend | Gateway daemon configured with `--relay-source` exposes active tunnel rows with `source: "relay"` and routable `/tunnel/<id>/mcp` URLs. |
| `traces/core-1364-unified-instances.jsonl` | Relay + live backend | `resources/read gateway://instances` exposes merged relay + HTTP rows with `instance_short`, `source_meta`, and `by_source` counts. |
| `traces/core-1365-gateway-auth-negative.jsonl` | No (auth-enabled gateway) | Negative-path coverage of bearer-token + DCC-scope enforcement on `/v1/instances/register`; against the embedded auto-gateway (auth disabled) every step succeeds, against an auth-enabled daemon the rejection envelopes (`unauthorized`, `dcc_scope_mismatch`) are pinned. |
| `traces/gateway-search-no-matches.jsonl` | No | Search with improbable token → `total: 0`, empty `hits`. |
| `traces/gateway-rest-describe-bad-request-missing-tool-slug.jsonl` | No | `POST /v1/describe` with `{}` → `400`, `error.kind` = `bad-request`. |
| `traces/gateway-rest-describe-unknown-slug.jsonl` | No | Well-formed unknown slug → `404`, `error.kind` = `unknown-slug`. |
| `traces/gateway-rest-call-missing-tool-slug.jsonl` | No | `POST /v1/call` without `tool_slug` → `400`, `bad-request`. |
| `traces/gateway-rest-call-unknown-slug.jsonl` | No | Unknown slug on call path → `404`, `unknown-slug` (matches refresh-retry semantics). |
| `traces/core-openapi-call-request-aliases.jsonl` | No | Per-DCC OpenAPI `CallRequest` declares canonical `arguments` and the backward-compatible `params` alias for generated clients. |
| `traces/core-1153-rest-compact-errors.jsonl` | No | Compact TOON negotiation on `/v1/describe` and `/v1/call_batch` preserves bad-request details; `/v1/call` can still force JSON. |
| `traces/core-1157-rest-compact-default.jsonl` | No | REST defaults to compact TOON, explicit JSON opt-out still works, and token accounting headers are present. |
| `traces/core-6043-script-json-direct-mcp.jsonl` | Yes (any DCC with `execute_python`) | Direct per-DCC MCP `tools/call` against the **discovered host endpoint** (not the gateway proxy): the decoded result value and structured `context.result` must be literal JSON (Unicode, booleans, nested null, single-decoded scalar) and malformed/non-finite source must yield a structured error with syntax detail. The full captured host endpoint (including a tunnel path prefix) is used verbatim. Skips unless a loaded, callable tool declaring `result_type` is registered; fails on error envelopes and non-JSON bodies. |
| `traces/core-6043-script-json-gateway.jsonl` | Yes (any DCC with `execute_python`) | Gateway `/v1/call` must preserve the exact script JSON result value and structured `context.result` (Unicode, top-level `null`, single-decoded scalar) and return structured errors with syntax detail for non-finite/malformed source. Skips unless a loaded, callable tool declaring `result_type` is registered; fails on `success:false`, non-JSON bodies or 502. |
| `traces/maya-215-execute-python-regression.jsonl` | Yes (Maya) | After harmless `execute_python`, triggers `TypeError` via bad `polySphere` arg; follow-up call must still succeed (maya#215 / #199 class). |
| `traces/maya-235-capture-then-playblast-survives.jsonl` | Yes (Maya) | `capture_viewport` → `playblast` → `capture_viewport`; the third call MUST still return a JSON envelope (not transport error / instance-offline) — generalises the maya#215 watchdog to any `affinity:main` async action (maya#235). |
| `traces/maya-export-fbx-describe-path-schema.jsonl` | Yes (Maya, minimal mode) | `export_fbx` MUST appear in `POST /v1/search` with `has_schema: true` before `load_skill`; `POST /v1/describe` MUST expose `inputSchema.properties.path` + `required: ["path"]`; `destination` alone MUST NOT succeed on `POST /v1/call`. |
| `traces/pip-577-describe-skip-no-schema.jsonl` | Yes (Maya) | Search hits with `has_schema: false` MUST point `next_step` directly at `POST /v1/call`, skipping `/v1/describe`. |
| `traces/core-992-describe-tool-preserves-input-schema.jsonl` | Yes (any DCC) | `describe_tool` MUST round-trip `inputSchema.properties` and report `record.has_schema: true` for tools that declared properties (regression of core#857 / #992). |
| `traces/core-992-call-tool-validates-arguments.jsonl` | Yes (any DCC) | `call_tool` against a typed tool MUST NOT report `validation_skipped: true` — paired with the describe trace above (core#992). |
| `traces/core-993-search-tools-includes-unloaded.jsonl` | Yes (live Maya in default minimal mode) | `POST /v1/search` MUST return hits for actions belonging to **unloaded** skills (core#993 / #858). |
| `traces/core-994-meta-tools-do-not-dominate-ranking.jsonl` | Yes (any DCC) | Domain queries top-1 MUST be a domain tool, never `project.*` / `dcc_capability_manifest` / `recipes__*` / `diagnostics__*` (core#994). |
| `traces/core-995-list-skills-respects-limit.jsonl` | Yes (any DCC) | `POST /v1/list_skills` MUST honour `limit` and `fields` and report a `truncated` flag (core#995). |
| `traces/core-996-instance-offline-carries-previous-status.jsonl` | No | `instance-offline` (or `unknown-slug`) carries lifecycle provenance and actionability; never-registered is 404 while known exited owners are 410, not a generic 503 (core#996). |
| `traces/core-1037-gateway-yield-unsupported-envelope.jsonl` | No | `POST /gateway/yield` unsupported/invalid optional-capability path MUST return a structured envelope that tells runners to poll instead of treating it as a crash. |
| `traces/core-1092-stable-debug-api.jsonl` | No | Stable `/v1/debug/*` routes expose agent diagnostics without scraping Admin HTML, including compact agent trace packets, compact TOON debug-bundle summaries, and public-safe issue reports. |
| `traces/core-external-mcp-upstreams.jsonl` | No (writes then removes one disabled upstream) | Loopback `/v1/upstreams*` surface: listing never leaks header values, a disabled upsert is masked and refuses refresh (`409 upstream-disabled`), describe/call of its slug report `upstream-disabled`, multi-server imports with a `name` override are rejected atomically, cross-origin browser requests get `403 upstream-cross-origin`, and removal is idempotently reported (`404` on the second delete). |
| `traces/core-1093-trace-context-debug-bundle.jsonl` | No | `X-Request-Id` and W3C `traceparent` stay distinct, and `/v1/debug/bundles/{trace_id}` can retrieve the retained trace. |
| `traces/core-2013-gateway-stats-attribution.jsonl` | Yes (Unity) | A gateway-routed read-only call with `agent_context.session_id` appears in persisted task-scoped stats (core#2013). |
| `traces/core-1108-deregistered-history.jsonl` | Optional booting row | Stable debug route exposes recently auto-deregistered history and, when present, keeps port=0 booting diagnostics visible across debug health reads. |
| `traces/core-1124-3dsmax-main-affinity-host-bridge.jsonl` | Yes (3ds Max) | A main-affinity 3ds Max tool called through `/v1/call` must route through the attached host dispatcher instead of `THREAD_AFFINITY_UNAVAILABLE`. |
| `traces/core-host-ui-dispatcher-http-affinity.jsonl` | Yes (Substance 3D Designer) | A `HostUiDispatcherBase` adapter must pump main-affinity `/v1/call` work instead of returning `THREAD_AFFINITY_UNAVAILABLE`. |
| `traces/core-rest-async-call-accepted.jsonl` | Yes (Nuke layered-compositing skill) | A declared async `/v1/call` returns `202` with a pending `job_id` instead of blocking the DCC HTTP worker. |
| `traces/core-rest-async-job-identity.jsonl` | Yes (Nuke layered-compositing skill) | An async `/v1/call` accepts request metadata and still returns a pending `job_id` for cancellation and polling. |
| `traces/core-async-job-polling.jsonl` | Yes (any live DCC) | Adapter-owned `jobs_get_status` remains searchable and returns HTTP 200 through `/v1/call`; transient host reload readiness must not turn polling into 502. |
| `traces/core-1125-3dsmax-diagnostics-screenshot-dict.jsonl` | Yes (3ds Max) | After `load_skill`, bundled `dcc_diagnostics__screenshot` must return a normal dict envelope through gateway REST. |
| `traces/core-1133-ui-control-gateway-rest.jsonl` | Yes (any ui_control-capable instance) | `ui_control__snapshot` must be discoverable through gateway REST, describe must expose UI metadata, and call must preserve the structured envelope. |
| `traces/core-1134-ui-control-mock-workflow.jsonl` | Yes (any ui_control-capable instance) | `ui_control` mock workflow must support snapshot -> find -> act -> wait and structured stale/policy/timeout/missing-window errors through REST. |
| `traces/core-record-replay-lifecycle.jsonl` | No | Caller-scoped start -> redacted capture -> stop -> review lifecycle rejects cross-session access and preserves no reusable approval authority. |
| `traces/core-4209-gateway-readyz-probe-reason.jsonl` | Yes (any live DCC) | Every row of `GET /v1/readyz` must either carry a parsed `readiness` report or a `probe_failure` explaining why there is none — never a bare `live=1 / ready=0` with `readiness: null` (PIP-4209). |
| `traces/core-1652-load-skill-backend-failure.jsonl` | Yes (affected Maya/backend) | Gateway `load_skill` must surface backend `unknown-action` / `success:false` as a failure instead of decorating it as `loaded:true`. |
| `traces/core-1659-load-skill-indexes-mgear-tools.jsonl` | Yes (Maya + maya-mgear) | Gateway `load_skill` must index the mGear tools returned by the backend response so `/v1/search` and `/v1/call` work even if the refresh route cannot rebuild the index. |
| `traces/core-any-dcc-skill-sidecar-dispatch.jsonl` | Yes (Maya + dna-io) | A skill declared with `metadata.dcc-mcp.dcc: any` must resolve and execute through a concrete Maya sidecar instead of returning `unknown-action`. |
| `traces/gateway-multi-instance-stress.jsonl` | Yes (≥3 live instances) | Skips unless `GET /v1/instances` reports `total >= 3`; then bursts health/instances/readyz/context/search to catch registry/probe regressions under load. |

## CI policy (recommended)

- **PR CI**: dry-run over every `tests/vrs/traces/*.jsonl` (see root `ci.yml` Lint job).
- **Live**: run `gateway-smoke` + REST error traces against any test gateway when available.
- **Maya-specific**: run `maya-215-execute-python-regression` on nightly / studio runners with live Maya + gateway; use `skip_preflight` so absent hosts skip cleanly.

## Related issues

- maya [#215](https://github.com/dcc-mcp/dcc-mcp-maya/issues/215) — execute_python crash regression
- maya [#199](https://github.com/dcc-mcp/dcc-mcp-maya/issues/199) — prior crash report
- maya [#235](https://github.com/dcc-mcp/dcc-mcp-maya/issues/235) — playblast / capture_viewport stops MCP HTTP server
- core [#992](https://github.com/dcc-mcp/dcc-mcp-core/issues/992) — schema stripped between backend and gateway
- core [#993](https://github.com/dcc-mcp/dcc-mcp-core/issues/993) — search_tools excludes unloaded skill actions
- core [#994](https://github.com/dcc-mcp/dcc-mcp-core/issues/994) — search ranking dominated by meta-tools
- core [#995](https://github.com/dcc-mcp/dcc-mcp-core/issues/995) — list_skills returns full metadata for every skill
- core [#996](https://github.com/dcc-mcp/dcc-mcp-core/issues/996) — instance-offline envelope must carry restart cause
- core [#1037](https://github.com/dcc-mcp/dcc-mcp-core/issues/1037) — cooperative gateway yield fallback should be structured and non-alarming
- core [#1092](https://github.com/dcc-mcp/dcc-mcp-core/issues/1092) — stable `/v1/debug/*` API for agent diagnostics
- core [#1093](https://github.com/dcc-mcp/dcc-mcp-core/issues/1093) — first-class Trace Context for full-chain debug bundles
- core [#2013](https://github.com/dcc-mcp/dcc-mcp-core/issues/2013) — local CLI calls must expose and opt into gateway stats attribution
- core [#1124](https://github.com/dcc-mcp/dcc-mcp-core/issues/1124) — HostExecutionBridge registration must satisfy main-affinity tools/call routing
- core [#1125](https://github.com/dcc-mcp/dcc-mcp-core/issues/1125) — bundled diagnostics screenshot must return a dict through REST dispatch
- core [#1133](https://github.com/dcc-mcp/dcc-mcp-core/issues/1133) — ui_control gateway discovery and REST dispatch
- core [#1134](https://github.com/dcc-mcp/dcc-mcp-core/issues/1134) — ui_control DCC debugging workflow examples and REST traces
- core [#1365](https://github.com/dcc-mcp/dcc-mcp-core/issues/1365) — gateway must enforce authentication and scope-bound DCC registration
- core [#1652](https://github.com/dcc-mcp/dcc-mcp-core/issues/1652) — gateway load_skill must not report loaded=true when backend load fails
- core [#1659](https://github.com/dcc-mcp/dcc-mcp-core/issues/1659) — gateway load_skill must index loaded skill tools after backend refresh failures
