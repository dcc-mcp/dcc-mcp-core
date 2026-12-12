# DCC-MCP family artwork

These SVGs are unchanged copies from `dcc-mcp/artwork`, Studio `0.2.0-rc.1` (2026-12-12, candidate). The [pinned upstream originals](https://github.com/dcc-mcp/artwork/tree/2651d268dfa0aba4408db74a895cc45fac1dd5bd/studio/brand/family) have identical bytes.

| Source in Studio | SHA-256 |
| --- | --- |
| `studio/brand/family/dcc-mcp-wordmark-light.svg` | `2723442c48e3275de73e3fcbfd59103cc1592cddebe963fe47af4d95b0ea7fd1` |
| `studio/brand/family/dcc-mcp-wordmark-dark.svg` | `d21dd3e0d2a85cd50b347a368309bffb54909a38f5a6fe6b83d1979cc473bea1` |

The sidebar follows the resolved Admin theme. Keep the VitePress copies in `docs/public/logo.svg` (light) and `docs/public/logo-dark.svg` (dark) identical to these masters. The package README uses the pinned originals so the images also resolve outside GitHub.

## Shared theme

Admin and VitePress share `admin-ui/src/styles/studio.css`. It adapts the light and dark selectors in `studio/ui/tokens.css` to the existing `:root` and `:root.dark` hooks. All token values, including reduced motion, come from the Studio candidate.

| Source | SHA-256 |
| --- | --- |
| `studio/system.json` | `4eabbf54ad9cc758b91e0524cc709a6cc261ec1eef07ad50be9ffad635d2aa5d` |
| `studio/ui/tokens.css` | `e7608365c29d3410247bbb59c4cf671ce18bda3542c6b9a8ecee434884bc0649` |

## Gateway Admin favicon

`server-app.svg` is the unchanged [Server tile](https://github.com/dcc-mcp/artwork/blob/86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4/exports/server/app.svg) from `backup/2026-12-12/exports/server/app.svg` (SHA-256 `b3e0d1176f10909e52403f4a038d8ecfc1f84cdab9bfbebf6bd3ee879eee92f7`). The server embeds this page as a single file. The [Windows icon](../../../../crates/dcc-mcp-server/assets/README.md) uses the same Server geometry.
