# DCC Buddy Compatibility {#agent-buddy-compatibility}

Core emits optional DCC Buddy events from both the gateway and the Python
lifecycle hooks. Events are fire-and-forget: when no compatible daemon is
listening, or when `DCC_BUDDY_DISABLE=1` is set, emission is a no-op.

## Endpoint resolution

Both the Rust gateway and the Python client resolve the daemon endpoint from
the `DCC_BUDDY_ENDPOINT` environment variable. The 0.3.0 daemon also recognizes
`AGENT_BUDDY_ENDPOINT`; **Core does not read that variable**. When both daemons
are expected on a non-default endpoint, set `DCC_BUDDY_ENDPOINT` explicitly.

| Platform | Core default endpoint | DCC Buddy 0.3.0 default | Compatibility |
| --- | --- | --- | --- |
| POSIX | `~/.dcc-mcp/buddy.sock` | `~/.dcc-mcp/buddy.sock` | Same path; the 0.2.2 client can connect to a 0.3.0 daemon. |
| Windows | `\\.\pipe\dcc-buddy-v1` | `\\.\pipe\agent-buddy-v1` | Different pipe names; set `DCC_BUDDY_ENDPOINT` to the daemon pipe. |

On Windows, the named-pipe defaults have not been cross-verified. Pin
`DCC_BUDDY_ENDPOINT` to the 0.3.0 pipe name when running against a 0.3.0 daemon,
or keep the daemon on the legacy `dcc-buddy-v1` pipe. The wire protocol remains
v2 on both sides.

## Emitted events

- Gateway: `session_start` at startup; `search` + `Observe` around both REST
  `POST /v1/search` and MCP `search`; `Busy` + `Act` then `Done`/`Failed` +
  `Verify` around both REST `POST /v1/call` and MCP `call`/`call_tools`;
  `Connecting` + `Busy`/`Failed` around skill load; instance-probe statuses.
- Python lifecycle hooks: session start/end; tool-call before/after statuses;
  search before/after (`search`/`Observe` then `Done`/`Failed`/`Observe`);
  skill-load before/after (`Connecting` then `Busy`).

All transports share the same emit helpers, so MCP and REST paths produce
equivalent buddy events for equivalent operations.
