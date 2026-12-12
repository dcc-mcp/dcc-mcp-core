# Windows server icon

The Server role uses Mitre / Socket from `backup/2026-12-12/marks/server.svg` ([original](https://github.com/dcc-mcp/artwork/blob/86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4/marks/server.svg)). The matching `backup/2026-12-12/exports/server/app.ico` retains the digest below.

`server.ico` is a byte-for-byte copy of the [Server (S) export](https://github.com/dcc-mcp/artwork/blob/86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4/exports/server/app.ico) from `dcc-mcp/artwork`.

- Artwork revision: `86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4`
- SHA-256: `3427cc70aa9d708da8b04273bbfe3b323e19cd970ce2adb65c94b44fc9ee0a32`

The Windows build embeds this local icon in `dcc-mcp-server.exe`; it never downloads or renders artwork. When updating it, verify the new bytes against the pinned artwork revision's [export manifest](https://github.com/dcc-mcp/artwork/blob/86cf44ff5d8b1232fc8c1ac8e6544beb2994dac4/exports/manifest.json) and update the revision, links, and checksum together. The separate Client (D) export belongs to client executables, not to the server.
