---
name: asset-source
description: >-
  Gateway skill for cross-DCC asset import — search a demo catalog for
  AssetDescriptor entries (local path + attribution). Demo source returns
  static catalog entries; production sources can add download or remote
  resolution without changing the contract.
license: MIT-0
compatibility: "dcc-mcp-core 0.18.39+, Python 3.7+"
allowed-tools: ["Bash", "Read"]
metadata:
  dcc-mcp:
    dcc: python
    layer: domain
    maintainer: dcc-mcp
    stage: source
    version: "1.0.1"
    tags: [pipeline, asset-import, read-only]
    search-hint: >-
      search assets, find asset, resolve asset, asset descriptor, asset import source,
      cross-dcc asset
    search-aliases: [asset search, find asset, resolve asset, asset catalog, import source, asset descriptor]
    intent: "Search a demo catalog for AssetDescriptor entries (local path + attribution) for cross-DCC import pipelines."
    recall-context:
      app_type: python
      domain: asset
      workflow_stage: source
      task_category: query
    preconditions: []
    side-effects:
      creates: false
      modifies: false
      file_output: false
      targets: []
    produces: [asset_descriptor]
    requires: []
    tools: tools.yaml
---

# asset-source

Gateway skill for searching static demo catalog entries and returning
`AssetDescriptor` data for cross-DCC import. The demo serializes descriptors
without calling `AssetDescriptor.validate()` or checking that their paths exist.
Validate the descriptor and verify asset availability before importing.
Production sources can layer download helpers or remote resolution on top.

## Tools

| Tool | Category | Description |
|------|----------|-------------|
| `search_assets` | Query | Search the asset catalog and return matching `AssetDescriptor` entries |

The skill uses `dcc_mcp_core.AssetDescriptor` (from the shared
`dcc_mcp_core.asset_import` contract) as the wire format so every downstream
DCC adapter speaks the same shape.

## Gateway flow

```
search_skills("asset import") → load_skill("asset-source") → call("search_assets", {query: "table"})
→ AssetDescriptor → load_skill("blender-import-to-scene") → call("import_to_scene", {descriptor: ...})
```
