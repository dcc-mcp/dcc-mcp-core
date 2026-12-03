# Gateway HA — docker-compose

Illustrative Compose topology for `dcc-mcp-server`:

- `gateway-a` and `gateway-b` share a `FileRegistry` volume. Only
  `gateway-a` publishes host port `9765`.
- `dcc-maya-1` and `dcc-blender-1` are intended as mock DCC instances.

This example does **not** demonstrate working failover as shipped. The image
passes `--dcc generic`, while the current server CLI declares `--app`; the
default startup is daemon-backed, not the legacy election mode. In addition,
stopping `gateway-a` removes the only published host-port route to the gateway.
The configuration and mock registration require correction and validation
before using the commands below as an operational guide.

For the full conceptual background see
[`docs/guide/production-deployment.md`](../../../docs/guide/production-deployment.md).

## Build & run

From the **repo root**:

```bash
cd examples/compose/gateway-ha
docker compose build
docker compose up -d
docker compose ps
```

## Smoke test

After correcting and validating the startup configuration, check the gateway:

```bash
# Gateway health
curl -sf http://localhost:9765/health
# → {"ok":true}

# Registered DCC instances
curl -s http://localhost:9765/instances | jq
# → [ { "dcc_type": "maya", ... }, { "dcc_type": "blender", ... } ]

# MCP JSON-RPC — list aggregated tools
curl -sf -X POST http://localhost:9765/mcp \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | jq '.result.tools | length'
```

## Failover

No failover test is provided for this configuration. A working deployment
needs a validated startup mode and a host-accessible route to each gateway.

## Tear down

```bash
docker compose down -v   # -v removes the registry volume
```

## Production notes

- This compose file uses the **host port** `9765` for demo convenience.
  Real deployments put nginx or an ALB in front — see the main guide.
- `DCC_MCP_HEARTBEAT_INTERVAL` / `DCC_MCP_STALE_TIMEOUT` configure
  registry timing; they do not establish gateway failover on their own.
- The `registry` Docker volume must be on a filesystem with working
  `fsync` — local volumes are fine, some bind mounts on Windows are not.
