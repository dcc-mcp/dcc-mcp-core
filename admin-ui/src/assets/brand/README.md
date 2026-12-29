# DCC-MCP family artwork

These SVGs are unchanged copies from `dcc-mcp/artwork`, Studio `0.2.0-rc.1` (2026-12-12, candidate). The [pinned upstream originals](https://github.com/dcc-mcp/artwork/tree/2651d268dfa0aba4408db74a895cc45fac1dd5bd/studio/brand/family) have identical bytes.

| Source in Studio | SHA-256 |
| --- | --- |
| `studio/brand/family/dcc-mcp-wordmark-light.svg` | `2723442c48e3275de73e3fcbfd59103cc1592cddebe963fe47af4d95b0ea7fd1` |
| `studio/brand/family/dcc-mcp-wordmark-dark.svg` | `d21dd3e0d2a85cd50b347a368309bffb54909a38f5a6fe6b83d1979cc473bea1` |

The Admin sidebar uses the Buddy tile with system text in its narrow header. The independent organization signature follows the resolved Admin theme. Keep the VitePress copies in `docs/public/logo.svg` (light) and `docs/public/logo-dark.svg` (dark) identical to these masters. The package README uses the pinned originals so the images also resolve outside GitHub.

## Shared theme

Admin and VitePress share `admin-ui/src/styles/studio.css`. It adapts the light and dark selectors in `studio/ui/tokens.css` to the existing `:root` and `:root.dark` hooks. All token values, including reduced motion, come from the Studio candidate.

| Source | SHA-256 |
| --- | --- |
| `studio/system.json` | `2e05acf368d4796cd5634239f8fa2eb8bd52fec2d365671cc9982bfc02c20766` |
| `studio/ui/tokens.css` | `e7608365c29d3410247bbb59c4cf671ce18bda3542c6b9a8ecee434884bc0649` |

## DCC Buddy and host artwork

The [local manifest](artwork.json) lists original Studio paths and SHA-256 values for the Admin tile, documentation, theme and host artwork. The page embeds the Buddy tile as its favicon. Windows server packaging keeps its independent Server icon.

Instances, Skills and Marketplace use [application icons](../host-icons/README.md) where available. Studio provides 49 light/dark workflow icon pairs as fallbacks. Roblox Studio shares the Roblox artwork. Unknown hosts use the generic fallback. Explicit skill and package icons retain priority. See [integration icons](../integration-icons/README.md) for the service marks used in Integrations.
