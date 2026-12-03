# Cross-DCC Asset Import — End-to-End Demo

This demo walks through the first cross-DCC asset import flow: search for an
asset via the gateway `asset-source` skill, then import it into a Blender scene
via `blender-import-to-scene`.

## Prerequisites

- `dcc-mcp-core` (with `asset-source` skill)
- `dcc-mcp-blender` (with `blender-import-to-scene` skill)
- Blender >= 4.0 running with the dcc-mcp-blender adapter
- Gateway daemon running

## Architecture

```
[Agent] → gateway search(query="search_assets")
        → follow next_step (load_skill / describe as needed)
        → call(tool_slug=<returned asset search slug>, arguments={query: "table"})
        → choose and validate an AssetDescriptor; verify the local file exists
        → gateway search(query="import_to_scene", dcc_type="blender")
        → follow next_step and call the returned import tool slug
        → discover and call a Blender scene tool to verify imported nodes
```

Gateway `search` is the advertised discovery tool. Its `kind` defaults to
`tool`; use `kind="skill"` to search skills. Follow each result's `next_step`
and use its instance-qualified `tool_slug`, rather than guessing a route.
Direct per-DCC connections may use their own `search_skills` workflow.
The static demo catalog does not validate descriptors or check that its
example local paths exist; validate and supply accessible assets before import.

## Step-by-Step Walkthrough

### 1. Search for an asset

```
search(query="search_assets")
→ follow the returned next_step, then call the returned tool_slug
  with arguments={"query": "table"}
```

Results depend on available instances and skills. The following response is
illustrative; its local path is not guaranteed to exist.

Expected result:

```json
{
  "success": true,
  "message": "Found 1 asset(s) for 'table'",
  "context": {
    "results": [
      {
        "asset_id": "props/table-round",
        "variants": [
          {
            "local_path": "/data/assets/props/table_round.obj",
            "format": "obj",
            "preferred": true,
            "mime": "model/obj"
          }
        ],
        "attribution": {
          "source_url": "https://example.com/assets/table-round",
          "license_spdx": "CC-BY-4.0",
          "author": "Example Studio",
          "title": "Round Table"
        },
        "unit_hint": "centimeter",
        "meters_per_unit": 0.01,
        "up_axis": "y",
        "tags": ["furniture", "indoor", "table"]
      }
    ],
    "scores": [100.0],
    "total": 1,
    "query": "table"
  }
}
```

### 2. Import into Blender

```
search(query="import_to_scene", dcc_type="blender")
→ follow the returned next_step, then call the returned tool_slug
  with arguments={"descriptor": <validated AssetDescriptor>,
                  "target_collection": "Furniture"}
```

Validate the descriptor and check its asset path before attempting import.

Expected result:

```json
{
  "success": true,
  "message": "Imported 'props/table-round' into scene (5 node(s))",
  "context": {
    "success": true,
    "imported_nodes": ["table_round_mesh", "table_round_legs", "..."],
    "warnings": [],
    "extra": {}
  }
}
```

### 3. Verify

```
search(query="list_objects", dcc_type="blender")
→ follow the returned next_step and call the returned tool_slug
```

## Demo Catalog

The `asset-source` demo catalog includes:

| Asset ID | Format | Unit | Up Axis |
|----------|--------|------|---------|
| `props/table-round` | OBJ | cm | Y |
| `arch/city-bank/desk` | FBX | cm | Y |
| `characters/robot-v2` | FBX | m | Y |
| `sets/sci-fi-corridor` | USD + USDZ | m | Z |
| `props/chair-modern` | FBX | cm | Y |

## Constraints

- No Maya adapter — Blender-only demo per PIP-1832 decision
- No new gateway architecture — uses existing `search` → returned next step → `call` flow
- No native MCP OAuth
- `AssetDescriptor` contract lives in `dcc_mcp_core.asset_import` (#1708)

## Next Steps (post-demo)

1. Replace static catalog with a real asset registry
2. Add download-helper for remote asset resolution
3. Record video walkthrough
4. Add Maya adapter (after Blender demo is recorded)
