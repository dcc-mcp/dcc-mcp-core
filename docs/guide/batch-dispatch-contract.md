# Batch / Macro Dispatch Envelope Contract

This document defines the additive, transport-neutral request and response
envelope for ordered batch/macro dispatch in `dcc_mcp_protocols::batch_dispatch`.

## Scope

- **In scope (contract-only):** schema types, request validation, pure ordered
  execution helper, honest status aggregation, integrity verification, and
  contract tests in `dcc-mcp-protocols`.
- **Out of scope for this slice:** modifying gateway `POST /v1/call_batch`,
  WebSocket `BridgeBatchRequest` / `BridgeBatchResponse` handlers, Python
  `dcc_mcp_core.batch.batch_dispatch`, or any external DCC adapter repository.

This keeps existing runtime behavior unchanged while giving the runtime and
host adapters a single shared contract to adopt incrementally.

## Relationship to Existing Surfaces

| Surface | Current Role | Relationship |
|---------|--------------|--------------|
| `dcc_mcp_protocols::batch_dispatch` | Shared envelope contract (this doc) | Additive canonical schema with explicit `status`, `summary`, `not_executed`, and `rollback_hint` |
| Gateway `POST /v1/call_batch` | Live ordered gateway batch endpoint (max 25 calls) | Future alignment target; keeps existing TOON/JSON wire format today |
| `BridgeBatchRequest` / `BridgeBatchResponse` | WebSocket JSON-RPC 2.0 plugin bridge envelope | Future transport projection for non-Python host plugins |
| Python `dcc_mcp_core.batch.batch_dispatch` | Pure-Python dispatcher batch helper | Separate runtime helper with idempotent resume store |

## Request Envelope

```json
{
  "schema_version": 1,
  "request_id": "req-batch-001",
  "mode": "stop_on_error",
  "ops": [
    {
      "id": "create",
      "op": "maya.scene.create_sphere",
      "args": { "radius": 2.0 }
    },
    {
      "id": "material",
      "op": "blender.material.assign",
      "args": { "name": "mat_blue" }
    }
  ]
}
```

| Field | Type | Required | Default | Notes |
|-------|------|----------|---------|-------|
| `schema_version` | `u32` | No | `1` | Must equal `BATCH_DISPATCH_SCHEMA_VERSION` (`1`) |
| `request_id` | `string` | No | omitted | Optional correlation identifier echoed on response; must not be empty or whitespace-only when present |
| `mode` | `"stop_on_error" \| "continue"` | No | `"stop_on_error"` | Fail-safe default stops on first error |
| `ops` | `BatchOp[]` | Yes | — | Ordered, non-empty list capped at `DEFAULT_MAX_BATCH_OPS` (`25`) by default |
| `ops[].id` | `string` | No | omitted | Caller-supplied unique non-blank step ID echoed on result |
| `ops[].op` | `string` | Yes | — | Non-blank tool/action name or gateway `tool_slug` |
| `ops[].args` | `object \| null` | No | omitted | Must be a JSON object when present |

Forward compatibility: deserializers intentionally do **not** reject unknown
optional fields so future protocol revisions can evolve additively.

## Response Envelope

```json
{
  "schema_version": 1,
  "request_id": "req-batch-001",
  "mode": "stop_on_error",
  "status": "partial_failure",
  "ok": false,
  "summary": {
    "total": 3,
    "succeeded": 1,
    "failed": 1,
    "not_executed": 1
  },
  "results": [
    {
      "index": 0,
      "id": "step-1",
      "op": "houdini.geo.create",
      "ok": true,
      "status": "succeeded",
      "output": { "node": "/obj/geo1" }
    },
    {
      "index": 1,
      "id": "step-2",
      "op": "houdini.rop.cook",
      "ok": false,
      "status": "failed",
      "error": {
        "code": "COOK_FAILED",
        "message": "missing cache input"
      },
      "rollback_hint": "delete temporary node from step-1"
    },
    {
      "index": 2,
      "id": "step-3",
      "op": "photoshop.doc.export",
      "ok": false,
      "status": "not_executed"
    }
  ]
}
```

### Honest Aggregation Rules

`aggregate_batch_status` and `BatchDispatchResponse::from_results` enforce:

| `succeeded` | `failed` (incl. malformed) | `not_executed` | `status` | `ok` |
|-------------|----------------------------|----------------|----------|------|
| `> 0` (all) | `0` | `0` | `"succeeded"` | `true` |
| `> 0` | `> 0` or `0` | `0` or `> 0` (at least one non-succeeded) | `"partial_failure"` | `false` |
| `0` | any | any | `"failed"` | `false` |

- Any failed step, `not_executed` step, contradictory step payload, or empty
  result slice **never** produces `"succeeded"`.
- `ok` on the envelope is strictly `status == "succeeded"`.
- `verify_integrity()` detects forged aggregate statuses, mismatched summary
  counts, contradictory step fields (`ok` vs `status` vs `error` vs `output`),
  execution after a failure in `stop_on_error` mode, and out-of-order `index`
  values.

## Correlation and Rollback Boundaries

- **`request_id` composition:** `request_id` is optional at this layer so it
  composes directly with existing request/error correlation fields without
  requiring a wire break.
- **`rollback_hint` / undo boundary:** `rollback_hint` is advisory text only.
  Core does **not** assume host transactions exist and does **not** execute
  automatic rollback. Undo chunking and compensating actions belong to each host
  adapter.

## Follow-Up Integration Boundaries

| Component | Expected Next Integration |
|-----------|---------------------------|
| Core gateway / runtime | Optionally project `POST /v1/call_batch` responses onto `BatchDispatchResponse` behind backward-compatible response negotiation |
| Maya adapter | Map sequential `ops` through main-thread dispatcher; optionally wrap batch execution in an undo chunk and emit `rollback_hint` on failure |
| Blender adapter | Dispatch on main thread via host execution bridge; surface partial failure accurately when a later operator poll/context check fails |
| Houdini adapter | Execute ordered SOP/ROP/node ops on host thread; attach node cleanup hints in `rollback_hint` when earlier ops created nodes |
| Non-Python / custom adapters (e.g. Photoshop, ZBrush, studio hosts) | Reuse the same `stop_on_error` / `continue` semantics and honest `status` values over the bridge protocol |
