# Gateway

## Default topology: Runtime Supervisor → Central Gateway → Per-DCC Registration

The gateway follows a **three-layer architecture** that runs without
manual orchestration on a single workstation:

1. **Runtime Supervisor** — every per-DCC process (`dcc-mcp-server`,
   `dcc-mcp-server auto`, `dcc-mcp-server serve`, `dcc-mcp-server sidecar`,
   and Python `DccServerBase` adapters) acts as a daemon lifecycle manager.
   On startup it checks whether a machine-wide gateway daemon is already
   healthy; if not, it uses a **single-flight lock** (`gateway-launch.lock`)
   so that N concurrent DCC launches still spawn at most one gateway process.
   A **guardian watchdog** in each backend continuously probes `/health`
   (default every 5 s); after two consecutive misses it re-evaluates the
   daemon's liveness using the same single-flight lock and restarts the
   daemon when necessary.

2. **Central Gateway** — the single `dcc-mcp-server gateway` daemon that
   owns the well-known port (default `9765`). It hosts only the gateway
   plane: discovery, multi-source instance aggregation, bounded `tools/list`
   with four canonical workflow primitives, dynamic capability indexing,
   SSE multiplexing, REST routing, and the local admin UI. It never
   executes a tool inline — every `tools/call` is forwarded to the
   owning DCC backend.

3. **Per-DCC Registration** — each backend process stamps its
   `FileRegistry` row with `gateway_runtime_mode=daemon-backed`,
   `gateway_guardian_enabled=true`, and the
   `gateway_recovery_driver=daemon_guardian` annotation, so
   Admin and `gateway://instances` can show which registered services
   can revive the gateway and what fallback strategy is active.

The legacy first-wins election where a per-DCC process binds the gateway
port directly is still available as `--legacy-gateway-election`. It is the
fallback for environments where the binary was built without the
`gateway-daemon` feature.

A single client can talk to Maya, Blender and Houdini through the same
`/mcp` URL; the gateway discovers live backends via `FileRegistry`,
keeps its MCP `tools/list` bounded to four canonical workflow primitives,
indexes backend capabilities on demand, advertises MCP `search` /
`describe` / `load_skill` / `call`, routes REST `/v1/*` calls to the right backend,
and multiplexes server-pushed notifications back to the originating
client session.

Set `gateway_name`, `--gateway-name`, or `DCC_MCP_GATEWAY_NAME` on each
candidate to make ownership explicit. The elected process writes this label
to the `__gateway__` sentinel and `/admin/api/health.gateway.current`; a
challenger writes the same label with `gateway_role=challenger`, so operators
can see both the current owner and the next peer trying to take over.

For production, prefer the machine-wide standalone gateway:

```bash
dcc-mcp-server gateway --port 9765 --name studio-gateway
```

CLI inventory, gateway runners, sidecars, and Python install lifecycle helpers
share the default `~/.dcc-mcp/registry-live` (`%USERPROFILE%\.dcc-mcp\registry-live`
on Windows). An explicit registry option takes precedence over
`DCC_MCP_REGISTRY_DIR`, which takes precedence over that user default. Redirecting
`TEMP`, `TMP`, or `TMPDIR` does not change the registry. If the user home cannot
be resolved, set `DCC_MCP_REGISTRY_DIR` explicitly; there is no temporary fallback.
No existing registry is moved or merged on disk. While the shared user registry is
in use, the gateway also serves live rows from the legacy `<temp>/dcc-mcp-registry`
written by hosts that embed Core < 0.20.54. It reads that directory only, never
prunes it, and tags those rows with `source_meta.registry: "legacy"`; upgrade those
adapters to drop the fallback. A custom `DCC_MCP_REGISTRY_DIR` is an exact pin and
disables it.

Per-DCC servers and sidecars auto-launch that process when
`GET /health` is not reachable. They use a single-flight
`gateway-launch.lock` in the registry directory so three DCCs starting at
once still spawn at most one gateway. If the process that owns the launch
attempt crashes before releasing the file, any later DCC can reclaim a
stale lock after `DCC_MCP_GATEWAY_LAUNCH_LOCK_STALE_SECS` seconds (default
`30`) and retry the daemon launch. Use `--no-ensure-gateway` to disable
auto-launch, or `--legacy-gateway-election` to restore the old per-DCC
first-wins election.

Python `DccServerBase` adapters, `dcc-mcp-server sidecar`,
`dcc-mcp-server` implicit/`auto`/`serve` backends, and registered
`dcc-mcp-server translate` bridges also keep a lightweight daemon guardian
running after startup in daemon-backed mode. If `/health` later becomes
unreachable for consecutive probes, the guardian reuses the same single-flight
launch lock and re-runs the standalone daemon ensure path, so any surviving
DCC or bridge instance can restore the shared gateway URL without blocking or
restarting the host process. Daemon-backed `dcc-mcp-server` backend and
translate rows stamp `gateway_runtime_mode=daemon-backed` plus
`gateway_guardian_enabled=true` into their FileRegistry metadata; opt-out and
legacy modes stamp a non-daemon mode with `gateway_guardian_enabled=false` so
Admin and `gateway://instances` can show which registered services can revive
the gateway.

If a routed backend call returns the terminal `host-died` envelope, the gateway
does not wait for ordinary heartbeat or stale cleanup. It records the event,
drops that instance's dynamic capabilities, and deregisters the matching
FileRegistry or HTTP registration row immediately so the next search/call
routes around the dead host.

For the standalone `dcc-mcp-server` binary, the run mode is explicit:

```bash
dcc-mcp-server                  # implicit auto mode; ensures daemon + registers backend
dcc-mcp-server auto --app maya  # explicit daemon-backed backend registration
dcc-mcp-server serve --app maya # per-DCC server; ensures daemon + registers backend
dcc-mcp-server serve --no-auto-gateway --app maya
dcc-mcp-server auto --legacy-gateway-election --app maya
dcc-mcp-server translate --stdio "uvx mcp-server-git" --app-type git
dcc-mcp-server gateway --port 9765
```

Use `serve --no-auto-gateway` or `translate --no-register` when an external
daemon owns the shared gateway port and this process should never try to bind
or register with it.

## Python adapter gateway listener policy

`DccServerBase` resolves secondary-listener policy through `GatewayOptions`.
With no explicit argument or remote-listener environment setting, adapters
start gateways with **no secondary listener** (`remote_port=0`). The primary
loopback gateway still supports registration, routing, and failover. A positive
secondary port enables a second listener on `127.0.0.1` unless the operator
explicitly supplies another bind address.

```python
options = DccServerOptions.from_env(
    "blender", builtin_skills_dir,
    gateway_port=19765,
    gateway_remote_port=0,
)
```

There is no need to disable failover to request local-only startup.
`gateway_port=0` is different: it disables primary gateway participation.
`GatewayOptions(remote_port=0)` provides the same secondary-only policy for
direct options. `None` resolves to port `0` and host `127.0.0.1` at the adapter
composition root; the dataclass's optional fields remain source-compatible.

### Precedence and explicit opt-in

- `DccServerOptions.from_env(...)` / `GatewayOptions.from_env(...)`: explicit
  non-`None` argument > `DCC_MCP_GATEWAY_REMOTE_HOST` /
  `DCC_MCP_GATEWAY_REMOTE_PORT` > adapter defaults. Explicit zero wins.
- Direct `GatewayOptions(...)` does not read remote-listener environment
  variables. Supplied ports and host values are validated before native config.
- To enable a loopback secondary listener, pass `gateway_remote_port=59765`.
- An intentional LAN deployment must also set `gateway_remote_host="0.0.0.0"`
  or an explicit LAN interface. A host by itself does not enable a listener;
  supply a positive port as well. Binding is not an authentication or firewall
  guarantee; apply the gateway security controls below.

### Ownership and recovery

The resolved policy is forwarded to native config, adapter-initiated daemon
launch and retry, guardian crash recovery, and embedded election/promotion.
Child-process arguments/environment carry the resolved values, so inherited
environment cannot silently replace an explicit zero. Promotion reuses the
existing configured server instead of reconstructing default native config.

For a `DccServerBase` sidecar, Python owns daemon ensure and its guardian.
The sidecar receives the existing `--no-ensure-gateway` and
`--legacy-gateway-election` flags: registration and embedded fallback remain
available without a second, independently configured daemon guardian.
Direct sidecar/factory callers retain their previous ownership defaults.

A healthy pre-existing daemon is reused without reconfiguration. The adapter
also skips version-based replacement of that healthy daemon while its listener
policy is unverified; use the operator's explicit daemon upgrade process.
If multiple adapters share a gateway, the winning owner determines its actual
listener state. An adapter's requested local-only policy cannot prove that a
pre-existing/shared daemon has no LAN listener.

`get_gateway_election_status()` and the supported
`dcc_diagnostics__gateway_failover` tool expose `remote_listener` with
`configured_host`, `configured_port`, `configured_enabled`,
`scope="adapter_started_gateways"`, and `effective_state`. A zero port is
reported as `disabled`. Core performs a short TCP probe and reports `listening`
or `unavailable` for an adapter that won embedded election, or for a
`daemon-backed` daemon this startup spawned or took over (`spawned`,
`launch_in_progress`, `version_takeover_spawned`, or
`takeover_spawned_by_peer`). A daemon reported as `already_healthy` is reused
without reconfiguration, so its listener state stays `unverified` even when
this adapter is marked as a gateway. A non-winning embedded adapter also keeps
`unverified` because it does not own the shared gateway listener.

### Compatibility and migration

This is a safety-default change at the `DccServerBase` composition root.
Adapters that intentionally relied on the previous implicit secondary listener
must set both their desired host and a positive port, through public options or
the two environment variables above. Upgrading Core alone does not reconfigure
a healthy resident gateway.

The Python `McpHttpConfig` constructor and `dcc-mcp-core serve` also default
to `127.0.0.1:0` (secondary listener disabled) and honor
`DCC_MCP_GATEWAY_REMOTE_HOST` and `DCC_MCP_GATEWAY_REMOTE_PORT` (with
`--remote-host` / `--remote-port` overrides on `dcc-mcp-core serve`). Direct
standalone `dcc-mcp-server` CLI startup keeps its own `127.0.0.1:59765`
defaults; configure it explicitly with `--remote-host` / `--remote-port`
flags. Rebuild/install a matching release and verify it in the target
application before production rollout.

## Standalone gateway daemon (#1358)

### Standalone process

The `dcc-mcp-server gateway` subcommand runs the gateway **as its own
process**, separate from any per-DCC server. It hosts only the gateway
plane — discovery, aggregation, routing, dynamic capabilities,
resources / prompts fan-out, the local admin UI, and audit — and
never executes a tool itself; every `tools/call` is HTTP-forwarded to
the owning DCC backend.

```bash
# Foreground, with a friendly owner label
dcc-mcp-server gateway --host 127.0.0.1 --port 9765 --name studio-gateway

# Detached, with a pidfile that records the gateway child PID
dcc-mcp-server gateway --host 127.0.0.1 --port 9765 \
    --daemon --pidfile /var/run/dcc-mcp-gateway.pid

# Bind a LAN listener as well so peers on the same subnet can join
dcc-mcp-server gateway --remote-host 0.0.0.0 --remote-port 59765
```

The secondary listener is loopback-only by default, so normal local startup
does not request inbound LAN access. Pass `--remote-host 0.0.0.0` or a concrete
LAN IP only when remote peers must connect.

`--daemon` re-executes the current binary as a detached gateway child and then
exits the parent; it does not fork inside the async runtime. `--pidfile`
implies daemon mode, records that detached child PID, and fails before the
parent exits if the child cannot be spawned or the pidfile cannot be written.

Common flags (all also accept the matching `DCC_MCP_*` environment
variable):

| Flag | Env var | Default |
|------|---------|---------|
| `--host` | `DCC_MCP_GATEWAY_HOST` | `127.0.0.1` |
| `--port` | `DCC_MCP_GATEWAY_PORT` | `9765` |
| `--name` | `DCC_MCP_GATEWAY_NAME` | `gateway-<host>-pid<n>` |
| `--remote-host` | `DCC_MCP_GATEWAY_REMOTE_HOST` | `127.0.0.1` |
| `--remote-port` | `DCC_MCP_GATEWAY_REMOTE_PORT` | `59765` (0 = disabled) |
| `--registry-dir` | `DCC_MCP_REGISTRY_DIR` | OS default |
| `--no-admin` | `DCC_MCP_NO_ADMIN` | admin enabled |
| `--admin-path` | `DCC_MCP_ADMIN_PATH` | `/admin` |
| `--stale-timeout-secs` | `DCC_MCP_STALE_TIMEOUT` | `30` |
| `--daemon` | `DCC_MCP_DAEMON` | `false` |
| `--pidfile` | `DCC_MCP_PIDFILE` | none |
| `--gateway-persist` | `DCC_MCP_GATEWAY_PERSIST` | `false` |
| `--gateway-idle-timeout-secs` | `DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS` | `30` |
| `--discover-mdns` | `DCC_MCP_DISCOVER_MDNS` | `false` when built with `mdns` |
| `--relay-source ADMIN_URL=PUBLIC_BASE_URL` | `DCC_MCP_RELAY_SOURCES` | none |

Additional environment knobs:

- `DCC_MCP_GATEWAY_ADMIN_DB` — explicit path for the admin SQLite store
  (defaults to the platform-local persistent DCC-MCP state directory, such as
  `%LOCALAPPDATA%\dcc-mcp\gateway_admin.sqlite` on Windows; it is no longer
  coupled to the temporary FileRegistry directory).
- `DCC_MCP_GATEWAY_ADMIN_RETENTION_DAYS` — admin SQLite retention,
  clamped to `[1, 3650]`, default `30`.
- `DCC_MCP_GATEWAY_GUARDIAN_INTERVAL` — seconds between post-startup
  daemon guardian probes, default `5`.
- `DCC_MCP_GATEWAY_GUARDIAN_TIMEOUT` — per-probe `/health` timeout in
  seconds, default `0.5`.
- `DCC_MCP_GATEWAY_GUARDIAN_FAILURES` — consecutive failed probes before
  a Python adapter or Rust sidecar re-runs daemon ensure, default `2`.
- `DCC_MCP_GATEWAY_LAUNCH_LOCK_STALE_SECS` — age after which a leftover
  `gateway-launch.lock` is reclaimed by a later DCC instance, default
  `30`.
- `DCC_MCP_GATEWAY_PERSIST` — keep the daemon alive when no backends
  remain. Default `false`; set to `1` for studio/headless deployments
  where backends start and stop independently.
- `DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS` — grace period in seconds before
  the daemon shuts down after the last routable backend exits. The manual
  `dcc-mcp-server gateway` CLI default is `30`; daemon auto-ensure passes
  `300` by default to cover slow backend startup registration. `0`
  disables the timer (same as `PERSIST=1`).

### Effective `--gateway-idle-timeout-secs` default per entry point

The same knob has a different default depending on how the gateway was
started. These are *not* interchangeable — unify only the constant's
source, never the number:

| Entry point | Default | Why |
|---|---:|---|
| `GatewayConfig::default()` / embedded auto-gateway | `30` | Started next to a live DCC; short grace is expected |
| `dcc-mcp-server gateway` (standalone daemon CLI) | `30` | Same as above — running the server directly |
| `dccmcp gateway daemon start` | `0` | An operator-managed daemon is expected to survive with zero backends |
| Auto-ensure (Rust sidecar, `dccmcp` ensure, Python guardian) | `300` | Shared machine-wide resource; restarting it costs a full re-election |

The constants live in `crates/dcc-mcp-gateway/src/gateway/idle_timeout.rs`.
Python's guardian mirrors `AUTO_ENSURE_DEFAULT` in
`dcc_mcp_core/_server/gateway_guardian.py`.

Two operational notes:

- **Shutdown is not exact.** The idle timer samples the live-backend count
  every 5 s, and listeners then get a further 10 s drain window before they
  are stopped, so shutdown lands somewhere in `[grace + 5, grace + 10)`.
  Immaterial for a 300 s grace period, but confusing when debugging with a
  small one: with `--gateway-idle-timeout-secs 1` the process exits at
  roughly t=10 s, not t=1 s.
- **An explicit value is honoured even when it equals the default.** Passing
  `--gateway-idle-timeout-secs 30` is recorded and forwarded; it is not
  mistaken for "not supplied".

### Daemon-mode guarantees

The standalone daemon path stamps the gateway with
`adapter_dcc = "gateway"` so peers can recognise it during election
tiebreaking (see `version.rs` — real DCCs preempt the generic
standalone). At runtime it satisfies the following:

- **No DCC tool execution.** `dcc-mcp-gateway` imports only the
  `EventBus` / `EventEnvelope` wire types from `dcc-mcp-actions`; it
  never owns a `ToolDispatcher` and never invokes a tool inline.
- **No PyO3 / Python host bridge.** `cargo tree -p dcc-mcp-gateway`
  contains zero of `pyo3`, `dcc-mcp-pybridge`, `dcc-mcp-host`,
  `dcc-mcp-sandbox`, or `dcc-mcp-capture`.
- **Runs without any DCC backend.** `GET /health` returns `200 OK`
  with an empty registry. Regression covered by
  `gateway_daemon::tests::standalone_daemon_serves_health_without_any_backend`
  in `crates/dcc-mcp-sidecar/src/gateway_daemon.rs`.
- **Coexists with auto-gateway.** A DCC server built with
  `dcc-mcp-http` default features still elects itself when a daemon is
  absent (issue #1357 made the auto-gateway path a default-on cargo
  feature; turning it off lets the binary skip the gateway runtime
  entirely).

### When to use which mode

| Scenario | Recommended mode |
|----------|------------------|
| Single artist machine, one DCC | `dcc-mcp-server` or `dcc-mcp-server auto --app <dcc>`; the server ensures a local gateway daemon and registers as a backend |
| Workstation hosting multiple DCCs | `auto` / `serve`; each backend ensures the same daemon and then registers |
| Workstation with a manually managed gateway owner | `dcc-mcp-server serve --no-ensure-gateway --app <dcc>` plus `dcc-mcp-server gateway` |
| Studio render node / shared host / CI | `dcc-mcp-server gateway` daemon, sidecars launch DCCs |
| Headless agent without any DCC installed | `dcc-mcp-server gateway` daemon — DCCs are reached via `FileRegistry`, HTTP registration, mDNS, or relay sources |
| Legacy per-DCC first-wins election | `dcc-mcp-server auto --legacy-gateway-election --app <dcc>` — the first DCC to bind the gateway port becomes the gateway |

### Runtime layers

| Layer | Component | Lifecycle |
|-------|-----------|-----------|
| **Runtime Supervisor** | `spawn_gateway_guardian()` in every daemon-backed backend | Probes `/health` every 5 s; re-uses single-flight lock to restart daemon after 2 consecutive misses |
| **Central Gateway** | `dcc-mcp-server gateway` daemon process | Auto-launched by the supervisor; survives backend restarts; idle-timeout after the last routable backend exits (manual CLI default 30 s; daemon auto-ensure default 300 s), unless `DCC_MCP_GATEWAY_PERSIST=1` |
| **Per-DCC Registration** | `FileRegistry` row + 5 s heartbeat | Each backend stamps `gateway_runtime_mode`, `gateway_guardian_enabled`, `gateway_recovery_driver` into its row so admin tools can answer "which services can revive the gateway?" |

### Python daemon helpers (PIP-513)

The `dcc_mcp_core.daemon_launch` module and the extended `ensure_gateway_daemon`
API provide three tiers of daemon control from Python, usable by any adapter or
studio pipeline service.

| Mode | API | Typical use |
|------|-----|-------------|
| **Gateway ensure** | `ensure_gateway_daemon(gateway_persist=True, ...)` | DCC adapter startup auto-ensures a machine-wide gateway daemon with a 300 s idle grace by default; single-flight lock prevents duplicate spawns |
| **Gateway launch** | `launch_gateway_daemon(gateway_host=..., ...)` | Alias for `ensure_gateway_daemon` with explicit daemon naming |
| **Arbitrary command detach** | `launch_detached(["my-svc", "--flag"])` | Studio-owned pipeline adapters, sidecars, custom MCP hosts |

```python
from dcc_mcp_core import ensure_gateway_daemon, launch_detached

# Gateway auto-ensure with persist/idle-timeout flags
result = ensure_gateway_daemon(
    gateway_host="127.0.0.1",
    gateway_port=9765,
    registry_dir=None,
    dcc_type="ftrack",
    gateway_persist=True,
    gateway_idle_timeout_secs=0,
)
assert result["ok"]

# Detach an arbitrary pipeline service without blocking
spawn = launch_detached(["python", "-m", "my_pipeline.sidecar"])
assert spawn["ok"]
print(f"Spawned PID: {spawn['pid']}")
```

The `build_gateway_daemon_command()` function is also exported for inspection:

```python
from dcc_mcp_core import build_gateway_daemon_command

cmd, env = build_gateway_daemon_command(
    gateway_host="127.0.0.1",
    gateway_port=9765,
    registry_dir="/tmp/reg",
    dcc_type="maya",
    gateway_persist=True,
)
# cmd == ["dcc-mcp-server", "gateway", "--host", "127.0.0.1",
#         "--port", "9765", "--gateway-persist"]
# env["DCC_MCP_GATEWAY_PERSIST"] == "1"
```

## Topology

```
┌─── Runtime Supervisor (per backend) ──────────────────────────────────────────┐
│  Maya sidecar        Blender sidecar        Houdini sidecar                   │
│  ┌─────────────┐     ┌─────────────┐        ┌─────────────┐                  │
│  │ guardian     │     │ guardian    │        │ guardian    │                  │
│  │ watchdog     │     │ watchdog    │        │ watchdog    │                  │
│  │ /health poll │     │ /health poll│        │ /health poll│                  │
│  └──────┬──────┘     └──────┬──────┘        └──────┬──────┘                  │
│         │  single-flight   │                      │                          │
│         └──────┬───────────┴──────────────────────┘                          │
│                │  gateway-launch.lock                                         │
│                ▼                                                              │
├─── Central Gateway (machine-wide daemon) ─────────────────────────────────────┤
│  dcc-mcp-server gateway --port 9765                                          │
│  ┌──────────────────────────────────────────────────────────────┐            │
│  │  POST /mcp  (tools/list, tools/call)                         │            │
│  │  GET  /mcp  (SSE — MCP 2025-03-26)                           │            │
│  │  GET  /admin (local operator dashboard)                       │            │
│  │  GET  /v1/readyz (readiness probe + lifecycle diagnostics)    │            │
│  │  backend SSE sub: one per backend URL                         │            │
│  └────────┬──────────┬──────────┬───────────────────────────────┘            │
│           │          │          │                                              │
├─── Per-DCC Backend Registration ──────────────────────────────────────────────┤
│  Maya @ :18812      Blender @ :18813      Houdini @ :18814                    │
│  dcc_type: maya     dcc_type: blender    dcc_type: houdini                    │
│  dcc_mcp_instance_type: gui / standalone / headless-worker                   │
│  dcc_mcp_server_version: core server binary version                           │
│  gateway_runtime_mode: daemon-backed                                          │
│  gateway_guardian_enabled: true                                               │
│  gateway_recovery_driver: daemon_guardian                                     │
└───────────────────────────────────────────────────────────────────────────────┘

  client_A ──▶│  talks to Maya through the same /mcp URL                      │
  client_B ──▶│  SSE subscribers: per-client broadcast sink                   │
```

**Key invariants:**

- Guardians from multiple DCC types share one `gateway-launch.lock` — at most one daemon spawn.
- `ServiceEntry.version` holds the DCC application version and
  `dcc_mcp_server_version` holds the Core server version. Admin and the instance
  API read the producer's `dcc_mcp_instance_type` tag. Missing or blank tags
  display as `unknown` in Admin and remain `null` in the instance API.
- `ServiceEntry.schema_version` owns the file-row contract. Missing versions
  are legacy schema 0, current writers emit schema 1, and a higher schema stops
  loading or mutation without quarantining or rewriting `services.json`.
- The daemon hosts the gateway plane only; DCC backends handle tool execution.
- If the daemon crashes, any surviving guardian restarts it within ~10-15 s (two probe misses + re-ensure time).
- When all routable backends exit, the daemon shuts down after `DCC_MCP_GATEWAY_IDLE_TIMEOUT_SECS` (manual CLI default 30 s; daemon auto-ensure default 300 s), unless `DCC_MCP_GATEWAY_PERSIST=1`.

## Topology recipes (issue #1366)

Four named recipes cover the supported deployment shapes. Each is a
complete, copy-pasteable command set; pick the one that matches your
constraints and read the migration guide for the path between them
([`docs/guide/migration/from-embedded-to-daemon.md`](migration/from-embedded-to-daemon.md)).

### Recipe 1 — Single workstation (daemon-backed auto-gateway)

Default zero-config flow. The first DCC ensures the machine-wide gateway
daemon is running; every DCC, including that first one, registers as a
backend behind the same gateway URL.

```bash
# Maya plugin host:
dcc-mcp-server --app maya

# Same workstation, second DCC — registers behind the same gateway daemon:
dcc-mcp-server --app blender
```

`tools/list` against `http://127.0.0.1:9765/mcp` exposes the gateway's
bounded set of discovery primitives; routing fans them out across both
DCCs.

### Recipe 2 — Multi-workstation LAN with a daemon gateway + HTTP registration

The daemon owns the gateway port on a chosen host; every DCC adapter on
every workstation registers via the HTTP API (#1361).

```bash
# Host A — runs the gateway only:
dcc-mcp-server gateway --host 0.0.0.0 --port 9765 --registry-dir /var/lib/dcc-mcp

# Host B — runs a DCC, never bids for the gateway port:
dcc-mcp-server serve --no-auto-gateway --app maya \
    --register-url http://host-a.lan:9765/v1/instances/register \
    --heartbeat-secs 5

# Host C — different DCC, same registration target:
dcc-mcp-server serve --no-auto-gateway --app photoshop \
    --register-url http://host-a.lan:9765/v1/instances/register
```

`gateway://instances` on Host A lists both Hosts B and C with
`source: "http"`.

### Recipe 3 — LAN with mDNS auto-discovery

Use when configuring a `--register-url` per host is unwieldy. Build with
`--features mdns`; the gateway browses `_dcc-mcp._tcp.local`, probes
each discovered endpoint, and surfaces the survivors as `source: "mdns"`
(#1362).

```bash
# Host A — daemon listens for advertised DCC sidecars on the LAN:
dcc-mcp-server gateway --host 0.0.0.0 --port 9765 --discover-mdns

# Host B (or C, D, …) — each DCC sidecar advertises itself:
dcc-mcp-server serve --no-auto-gateway --app blender --advertise-mdns

dcc-mcp-server serve --no-auto-gateway --app houdini --advertise-mdns
```

Security stance: mDNS is for *address discovery only*. Every discovered
endpoint must still pass the gateway's auth chain before any call is
routed through it.

### Recipe 4 — Internet-facing topology via tunnel relay

The DCC sits behind NAT / firewall. A `dcc-mcp-tunnel-agent` opens a WSS
back-channel to a publicly reachable `dcc-mcp-tunnel-relay`; the gateway
polls the relay's admin API and surfaces healthy tunnels as
`source: "relay"` (#1363).

```bash
# Public relay (e.g. fly.io, k8s ingress, …):
dcc-mcp-tunnel-relay \
    --agent-bind 0.0.0.0:9090 \
    --frontend-bind 0.0.0.0:9091 \
    --admin-bind 127.0.0.1:9092

# DCC host behind NAT:
dcc-mcp-tunnel-agent \
    --relay-url wss://relay.example.com:9090 \
    --jwt $TUNNEL_JWT \
    --dcc photoshop \
    --local-target http://127.0.0.1:8765/mcp

# Gateway pointing at the relay's admin endpoint:
dcc-mcp-server gateway --host 0.0.0.0 --port 9765 \
    --relay-source http://relay.example.com:9092=https://relay.example.com:9091
```

Auth contract: the agent leg uses the tunnel JWT; the gateway leg uses
its own auth chain. Both must pass before a call is routed end-to-end.

## Discovery Topology

All discovery sources collapse into the same `gateway://instances` and
`GET /v1/instances` row shape. Existing clients can keep reading
`instances[*].mcp_url`; newer agents should also inspect `source`,
`source_meta`, and the top-level `by_source` counts.

Read `gateway://instances/{instance_id}` or
`GET /v1/instances/{instance_id}/context` when one concrete target has been
chosen. The single-instance response adds live process and machine CPU/memory,
the backend's current scene/documents, loaded skill names and action count,
plus reusable resource/context/call routes. Admin's **Copy for Agent** button
copies the same `gateway://instances/{instance_id}` URI.

```text
Local workstation
  DCC sidecar -> FileRegistry services.json -> gateway source: "file"

Routed HTTP backend
  DCC sidecar -> POST /v1/instances/register -> gateway source: "http"

Same LAN
  DCC sidecar --mDNS/DNS-SD--> gateway --health probe--> source: "mdns"

NAT / cross-subnet
  DCC sidecar -> tunnel agent -> relay /tunnels
  gateway --relay-source ADMIN=PUBLIC--> /tunnel/<id>/mcp -> source: "relay"
```

Conflict resolution is by `instance_id`, with this precedence:

```text
http > relay > mdns > file
```

The resource payload is additive:

```json
{
  "total": 2,
  "by_source": {"file": 1, "http": 0, "mdns": 0, "relay": 1},
  "instances": [
    {
      "instance_id": "11111111-1111-4111-8111-111111111111",
      "instance_short": "11111111",
      "dcc_type": "maya",
      "mcp_url": "http://127.0.0.1:8765/mcp",
      "source": "file",
      "source_meta": {}
    },
    {
      "instance_id": "22222222-2222-4222-8222-222222222222",
      "instance_short": "22222222",
      "dcc_type": "houdini",
      "mcp_url": "https://relay.example/tunnel/tun1/mcp",
      "source": "relay",
      "source_meta": {"tunnel_id": "tun1"}
    }
  ]
}
```

## SSE multiplex (#320)

When the gateway detects a new backend it opens a persistent SSE
connection to `<backend>/mcp` (the same Streamable HTTP transport the
client uses against the gateway). Notifications emitted by the backend
are parsed as JSON-RPC messages and routed to the right client:

| MCP method | Correlation key | Source |
|------------|-----------------|--------|
| `notifications/progress` | `params.progressToken` | Set by the gateway when the outbound `tools/call` carried `_meta.progressToken` |
| `notifications/$/dcc.jobUpdated` | `params.job_id` | Set from the backend reply's `_meta.dcc.jobId` / `structuredContent.job_id` |
| `notifications/$/dcc.workflowUpdated` | `params.job_id` | Same as above |

### Pending buffer

Notifications that arrive before the correlation is known (race
between backend SSE push and the `tools/call` HTTP reply) are held in
a bounded per-backend queue: **256 events** or **30 s**, whichever
comes first. When the mapping appears the buffer is drained; stale
entries are dropped with a `warn!` log.

### Reconnect + synthetic `$/dcc.gatewayReconnect`

Each backend subscriber owns a reconnect loop with jittered
exponential backoff (100 ms → 10 s, ±25% jitter). When a broken
stream reconnects, the gateway emits a synthetic
`notifications/$/dcc.gatewayReconnect` notification to every client
that had an in-flight job on that backend:

```json
{
  "jsonrpc": "2.0",
  "method": "notifications/$/dcc.gatewayReconnect",
  "params": { "backend_url": "http://127.0.0.1:18812/mcp" }
}
```

Clients use this to re-query in-flight jobs via `jobs_get_status`.

### Session lifecycle

Per-client SSE sinks are keyed on `Mcp-Session-Id`. A `SessionCleanup`
RAII guard runs when the `GET /mcp` response body is dropped (client
disconnect): the client's sink is removed from the subscriber manager
and any `job_routes` / `progress_token_routes` bound to that session
are scrubbed. Backend subscriptions stay alive — another client might
still depend on them.

### Self-loop guard + pre-subscribe hygiene (#419)

When a DCC process (Maya, Blender, Houdini…) wins gateway election it
keeps *two* rows in `FileRegistry`: the `__gateway__` sentinel **and**
its own plain `"maya"` / `"blender"` / … row. Without filtering, the
backend SSE subscriber would open a connection to its own `/mcp`
endpoint — a self-loop that wastes a socket and floods the reconnect
logs whenever the facade blips.

Two invariants prevent this:

1. **Self-exclusion in every fan-out path.** `GatewayState::live_instances`
   skips rows whose `(host, port)` matches the gateway's own binding,
   using `is_own_instance` from `crates/dcc-mcp-gateway/src/gateway/sentinel.rs`.
   The helper normalises localhost aliases (`localhost`, `::1`,
   `0.0.0.0`, `[::]`) to `127.0.0.1` so an adapter that advertises its
   host as `"localhost"` is still filtered when the gateway is bound
   to `127.0.0.1`. The `backend_sub_handle` subscription loop and the
   `compute_tools_fingerprint_with_own` watcher apply the same filter.
2. **Synchronous hygiene before the subscriber loop starts.** Inside
   `start_gateway_tasks`, a one-shot `prune_dead_pids()` +
   `cleanup_stale()` pass runs **before** `backend_sub_handle` is
   spawned. The periodic cleanup task only ticks every 15 s; without
   the synchronous pre-pass, ghost rows left behind by a previous
   crash would eat the full exponential-backoff retry budget during
   the first ~15 s of gateway lifetime.

### Instance and Diagnostics Discovery

The gateway exposes the live DCC registry as a gateway-native MCP resource
(see also `docs/api/http.md`):

```json
{"jsonrpc":"2.0","id":1,"method":"resources/read",
 "params":{"uri":"gateway://instances"}}
```

The default payload includes only live, routable rows, matching the gateway's
`live_instances` REST/routing contract. It excludes stale, booting,
shutting-down, and unreachable rows so an agent cannot mistake an operator
diagnostic record for a usable DCC instance. Each entry already carries
`mcp_url`, so clients that have read this resource can connect directly.
Use `?include_stale=true` for owner-alive diagnostic rows,
`?include_dead=true` for owner/host-dead rows, or `?view=all` for the full
stale-and-dead operator registry;
these expanded views are for diagnosis, not routing. `resources/list`
advertises only root pointers for gateway-native
families; it does not enumerate every instance-specific URI. Backend
capability indexes refresh on demand before gateway `search` / `describe`,
so instances registered after gateway startup are picked up without a restart.

Instance detail reads (`gateway://instances/{id}` and
`GET /v1/instances/{id}/context`) fetch the backend's `/v1/context` on demand;
the Admin Instances panel polls the same data every five seconds. The backend
returns its current `LiveMeta`, so adapters must publish scene changes from a
host event or main-thread callback with `DccServerBase.update_gateway_metadata`
(and use `set_scene_resource` for the richer `scene://current` snapshot). Core
does not infer a DCC scene: without that adapter publication, `scene` remains
null and `scene://current` reports `no_scene_published`.

Rows also include a normalized `dispatch` object. For sidecars this tells
clients whether dispatch readiness has been reported (`reported`), whether the
backend is callable (`ready`), the current `status` (`ready`, `unavailable`, or
`not_reported`), and any host-RPC failure metadata. This keeps "registered" and
"callable" separate without requiring clients to parse raw metadata.

Instance rows also carry a `capabilities` projection derived from the gateway
capability index. It reports deduplicated `loaded_skills`, `loaded_skill_count`,
and a `tool_count` scoped to that `instance_id`. `source: "capability_index"`
means the values came from the indexed backend snapshot; `source: "unknown"` is
returned only for rows that have no capability projection. Skill and tool
counts exclude policy-denied, unloaded, and discovery-only records.

The additive `transport` and `dispatch_ready` fields make the two readiness
signals explicit. `transport.ready` checks the registered endpoint, service
status, and freshness; `dispatch_ready` mirrors `dispatch.ready` and remains
`null` when dispatch status was never reported. Neither signal means a skill
or tool is loaded: check the `capabilities` projection for capability readiness.

### Instance Row Metadata Fields

Every instance row in `gateway://instances` and `GET /v1/instances` carries
the structured sub-objects `gateway`, `dispatch`, `capabilities`, and
`lifecycle`. These replace ad-hoc raw metadata parsing with typed, stable
fields. The additive `transport` object and `dispatch_ready` field provide a
second, explicit projection of the existing readiness signals.

#### `gateway` object

Describes the instance's relationship to the gateway daemon lifecycle.

| Field | Type | Description |
|-------|------|-------------|
| `runtime_mode` | `string \| null` | Gateway runtime mode: `"daemon-backed"`, `"embedded-fallback"`, or `null` (not registered) |
| `guardian_enabled` | `bool` | Whether the instance runs a post-startup daemon guardian |
| `recovery_driver` | `string` | How this instance can recover the gateway: `"daemon_guardian"`, `"embedded_election"`, or `"none"` |
| `registration_refresh_mode` | `string` | How the instance row is kept alive: `"file_registry_heartbeat"`, `"http_ttl_heartbeat"`, `"relay_poll"`, or `"mdns_discovery"` |

`recovery_driver="daemon_guardian"` means the instance runs periodic `/health`
probes against the gateway daemon and can re-launch it. The `readyz` endpoint
exposes aggregate counts so launchers and admin panels can answer whether at
least one live DCC service can restart the shared daemon without scanning each
row.

#### `dispatch` object

Separates "the DCC process is registered" from "the sidecar dispatcher is
actually callable."

| Field | Type | Description |
|-------|------|-------------|
| `reported` | `bool` | Whether the sidecar has published dispatch status metadata |
| `status` | `string` | Current dispatch state: `"ready"`, `"unavailable"`, or `"not_reported"` |
| `ready` | `bool \| null` | `true` when dispatch is ready AND `mcp_url` is set AND the instance is not stale; `null` when dispatch status hasn't been reported |
| `ready_at_unix` | `int \| null` | Unix timestamp of last dispatch-ready transition |
| `host_rpc_uri` | `string \| null` | Canonical host-RPC URI (`commandport://...`, `qtserver://...`) |
| `host_rpc_scheme` | `string \| null` | Scheme portion of the host-RPC URI |
| `failure_stage` | `string \| null` | If not ready, which stage failed (`launch`, `probe`, `rpc_connect`) |
| `failure_reason` | `string \| null` | Human-readable reason for the failure |

#### `transport` object and `dispatch_ready`

| Field | Type | Description |
|-------|------|-------------|
| `transport.ready` | `bool` | `true` when an MCP endpoint is advertised, service status is `available` or `busy`, and the row is fresh |
| `transport.has_endpoint` | `bool` | Whether the row advertises a non-empty MCP endpoint |
| `transport.status` | `string` | Raw service status (`available`, `busy`, `unreachable`, `booting`, `stale`) |
| `transport.stale` | `bool` | Whether the row exceeded the gateway staleness window |
| `dispatch_ready` | `bool \| null` | Additive mirror of `dispatch.ready`; `null` when dispatch status is not reported |

#### `capabilities` object

| Field | Type | Description |
|-------|------|-------------|
| `source` | `string` | `"capability_index"` for an indexed projection, `"unknown"` when absent |
| `loaded_skills` | `string[]` | Sorted, deduplicated skill names with loaded, policy-visible capabilities on this instance |
| `loaded_skill_count` | `int` | Length of `loaded_skills` |
| `tool_count` | `int` | Number of loaded, policy-visible capability records for this instance; discovery-only records are excluded |

Transport readiness and dispatch readiness are independent of capability
readiness. An instance can be callable while its loaded skill set is empty, and
the capability counts reflect the most recent index snapshot rather than a
live query to the backend.

`dccmcp doctor` reads this projection from `GET /v1/instances` when a
gateway is reachable, and reports `gateway.capability_inventory_source = "gateway_v1_instances"` only when the response contains a valid instances array.
Otherwise it reports `"local_registry_unknown"` and uses local inventory.
Local registry rows may carry the same projection in
their `capabilities` extras for direct local inspection. Rows without either
source are counted under `unknown_instances`.

For sidecar-driven adapters, use the dispatch counters in `GET /v1/readyz`
(`dispatch_reported_instance_count`, `dispatch_ready_instance_count`,
`dispatch_not_ready_instance_count`) to distinguish "listed in registry" from
"actually callable." A `ready: false` instance with `reported: true` and
`status: "unavailable"` is a sidecar that started but whose dispatcher isn't
ready yet — wait and re-probe, don't route calls to it.

#### `lifecycle` object

| Field | Type | Description |
|-------|------|-------------|
| `pid` / `service_pid` | `int \| null` | OS process ID of the registered service owner; for a sidecar this is the sidecar process |
| `host_pid` / `dcc_pid` | `int \| null` | Explicitly bound DCC host PID; `null` for standalone services and embedded adapters whose owner sentinel already follows the DCC |
| `host_bound` | `bool` | Whether the row has a separate required DCC host lifetime |
| `instance_type` | `string \| null` | Producer-declared `gui`, `standalone`, or `headless-worker`. Future tags are preserved |
| `session` | `string \| null` | DCC session identifier (e.g. `"untitled"`) |
| `sidecar_pid` | `int \| null` | OS process ID of the sidecar process |
| `supports_safe_stop` | `bool` | Whether the instance advertises a safe-stop endpoint |
| `restartable` | `bool` | Whether the instance can be restarted (has sidecar_pid or restart/launch command) |

File-registry liveness has two independent gates. The sentinel (with legacy
`pid` fallback) proves that the registered service owner is alive. When
`host_pid` is set, the DCC host must also be alive; a surviving sidecar cannot
keep an exited Unreal, Maya, Photoshop, or custom host discoverable. A true
standalone/headless service leaves `host_pid` unset and remains valid while its
own service endpoint and heartbeat remain healthy.

#### Identity / lineage fields (RFC-0007 §3.2)

Every row may additionally carry an optional envelope describing *where the row
came from*, alongside `pid` / `host_pid` / `display_name`. Adapters that predate
the envelope keep writing the exact row shape they wrote before it existed, so
all four fields read back as `null`; a `null` is **unknown**, never "same
launch".

| Field | Type | Description |
|-------|------|-------------|
| `launch_id` | `string \| null` | Shared by every process of one launch. A launcher publishes it through the `DCC_MCP_LAUNCH_ID` environment variable and children inherit it |
| `parent_pid` | `int \| null` | PID of the process that launched this one |
| `role` | `string \| null` | `"host"` (the DCC process itself), `"launcher"`, `"sidecar"`, or any producer-defined value. The three known roles match case-insensitively; other values are preserved with their original spelling |
| `started_at` | `int \| null` | Unix seconds when the process started, which may precede the row's `registered_at` |

Two rows belong to the same launch only when both carry the same non-null
`launch_id`. Rows written before the envelope never collapse into one launch,
so folding must stay opt-in.

### Remote HTTP Instance Registration (#1361)

When a DCC adapter cannot share the gateway's local `FileRegistry` directory
(for example, a DCC process on another machine), it can register a TTL-scoped
row through the gateway REST plane:

```bash
curl -X POST http://gateway-host:9765/v1/instances/register \
  -H "content-type: application/json" \
  -d '{
    "instance_id": "11111111-1111-4111-8111-111111111111",
    "dcc_type": "maya",
    "mcp_url": "http://dcc-host:18812/mcp",
    "capabilities_fingerprint": "optional-stable-fingerprint",
    "scene": "shot.ma",
    "ttl_secs": 30
  }'
```

The response includes `heartbeat_interval_secs`; adapters should refresh before
the TTL expires:

```bash
curl -X POST http://gateway-host:9765/v1/instances/heartbeat \
  -H "content-type: application/json" \
  -d '{"instance_id":"11111111-1111-4111-8111-111111111111"}'
```

Shutdown should call `POST /v1/instances/deregister`. HTTP rows are merged into
the same `GatewayState::live_instances` view as file-backed rows, appear in
`GET /v1/instances` / `gateway://instances` with `source: "http"`, and win when
the same `instance_id` exists in both sources. Registration endpoints pass
through the same gateway router layers as the rest of `/v1/*` (body limit,
caller attribution, rate limiting, and future auth middleware), so they do not
create a separate security bypass.

### Optional mDNS / DNS-SD LAN Discovery (#1362)

Build with the `mdns` Cargo feature to enable LAN-local DNS-SD advertisement
and browsing for `_dcc-mcp._tcp.local.`. It is intentionally opt-in and
default-off: mDNS is a convenience discovery hint, not an auth boundary.

```bash
# DCC endpoint advertises its MCP URL on the local subnet.
dcc-mcp-server serve --no-auto-gateway --app maya --advertise-mdns

# Gateway daemon browses mDNS records and probes candidates before surfacing them.
dcc-mcp-server gateway --discover-mdns --remote-host 0.0.0.0 --remote-port 59765
```

Discovered rows use `source: "mdns"` in `GET /v1/instances` and
`gateway://instances`. They carry the advertised `dcc`, `instance_id`,
`version`, `adapter`, `auth`, and `mcp_path` TXT metadata, but the gateway only
adds the row after the resolved endpoint answers the HTTP health probe. Rows
expire from an in-memory registry if their DNS-SD TTL passes or the service is
removed.

Conflict order is deliberate: HTTP registration wins over mDNS, and mDNS wins
over a stale or duplicate file-backed registry row with the same `instance_id`.
For routed production traffic across subnets, prefer explicit HTTP registration
or a relay/tunnel source; use mDNS for same-LAN discovery where multicast is
allowed and operationally acceptable.

### Optional Relay-Backed Discovery (#1363)

When DCC workstations sit behind NAT or cannot receive inbound traffic, run a
tunnel agent next to each local DCC HTTP MCP server and configure the gateway to
poll the relay admin endpoint:

```bash
# Relay admin URL on the left, relay HTTP frontend URL on the right.
dcc-mcp-server gateway \
  --relay-source http://relay.example.com:9003=http://relay.example.com:9002
```

`DCC_MCP_RELAY_SOURCES` accepts the same `ADMIN_URL=PUBLIC_BASE_URL` format and
may contain comma-separated entries. The gateway polls `GET /tunnels`, maps
each active tunnel to `<PUBLIC_BASE_URL>/tunnel/<tunnel_id>/mcp`, probes the
candidate through `GET /v1/healthz`, then exposes it in `GET /v1/instances` and
`gateway://instances` with `source: "relay"`.

Relay-backed rows preserve the agent-provided `instance_id`,
`capabilities_fingerprint`, `adapter_version`, and `scene` when present. If an
agent omits `instance_id`, the gateway derives a stable UUID from the relay
source and tunnel id, so a reconnecting tunnel still appears as a normal
instance row during its lifetime.

Source precedence across duplicate `instance_id` values is:

```text
HTTP registration > relay source > mDNS > FileRegistry
```

Use HTTP registration when a backend has a routable, authenticated URL. Use
relay sources when the gateway must route through the tunnel data plane. Use
mDNS only as a same-LAN discovery hint.

HTTP registrations are untrusted routing input. The gateway rejects URL
userinfo, does not follow redirects, and fails closed before every backend
dispatch when the registered or discovery endpoint is malformed, uses a
private/link-local literal (including IPv4-mapped IPv6), or cannot be proven
safe. Such rows remain visible for diagnostics but are not contacted until
their registration is replaced with a safe endpoint.

### Federated external MCP upstreams (vendor-native bridges)

DCC applications increasingly ship their own MCP server. Autodesk Maya 2027
is the first: Preferences → MCP (or the status-bar button) starts a
Streamable HTTP bridge on `http://127.0.0.1:<port>/mcp`. Those tools are not
adapter tools — they exist only in the vendor's process, their names and
schemas change with the vendor release, and the gateway cannot enumerate them
through the capability index unless it federates the upstream.

Federation treats one external MCP server as one more capability-index slice
keyed by a deterministic UUID. Nothing else in the gateway is special-cased,
so `search`, `describe`, `call`, `/v1/call_batch`, policy filters, and the MCP
wrappers all work unchanged.

```text
vendor bridge (http://127.0.0.1:27210/mcp)
        │  initialize + tools/list (Bearer, no Origin, MCP-Protocol-Version)
        ▼
gateway upstream registry ──► capability index slice (instance = uuid5(name))
        │                              │
        │                              └─► /v1/search, /v1/describe, /v1/call
        └─► /v1/upstreams (loopback only)
```

#### Configuration and secrets

Upstreams are stored in `upstreams.json` under the platform config directory
(`dcc_mcp_paths::get_config_dir()/gateway/upstreams.json`), overridable with
`DCC_MCP_UPSTREAMS_PATH`. Writes are atomic, and on Unix the directory is
`0700` and the file `0600` because headers carry bearer credentials.

Headers are treated as secrets everywhere:

- `GET /v1/upstreams`, admin views, and CLI output print header **names** with
  masked values.
- Error bodies, JSON-RPC error messages, probe results, and log lines have
  every configured header value (any header, not only `Authorization`) and
  every `Bearer <token>` masked before they leave the process.
- Import never echoes the pasted JSON back.
- Plain `http://` is accepted only for loopback hosts (`127.0.0.1`, `::1`,
  `localhost`); any other upstream must use `https://` so credentials never
  cross the network in clear text.
- Upstream names are 1–32 of `[A-Za-z0-9_-]` (so `<upstream>__<tool>` always fits the 64-character tool-name limit) and must not contain `__`, the
  tool namespace separator.
- The file is validated when it is loaded: a hand-edited entry that the API
  would refuse (for example a non-loopback `http://` URL or a duplicate name)
  is skipped at startup, and `reload` rejects such a file as a whole while the
  previous configuration stays active.

Never paste a token into an issue, a PR, or a shared log. The bridge token is
per-open by default in Maya, so the stale-token path below is the normal case,
not an error condition to hide.

#### Import and management

Every `/v1/upstreams*` route rejects requests whose peer address is not
loopback (`403 upstream-loopback-only`, fail-closed when the peer is unknown),
even when the primary listener is bound to `0.0.0.0`; the remote listener
never mounts them at all. Requests that carry a browser `Origin` header for a
non-loopback page are rejected too (`403 upstream-cross-origin`), so a web
page open in the user's browser cannot register its own upstream through the
loopback address; CLI and agent clients send no `Origin`, and the
same-machine Admin UI sends a loopback one. The routes share the gateway's
ingress body limit and rate limit. The peer check uses the TCP peer address, so do not put a
local reverse proxy in front of the gateway that forwards `/v1/upstreams*`: every
proxied request would appear to come from loopback. Upstreams whose DCC type the
gateway policy hides are never contacted. There is no CLI in this repository — `dccmcp` lives
in `dcc-mcp/dcc-mcp-cli`, so the commands below are the REST surface it will
wrap.

```bash
# 1. User copies the client configuration JSON from the application's MCP page,
#    then pastes it (the token only exists in that blob).
curl -sS -X POST http://127.0.0.1:9765/v1/upstreams/import \
  -H 'content-type: application/json' \
  -d '{"config": "{\"mcpServers\":{\"maya\":{\"type\":\"http\",\"url\":\"http://127.0.0.1:27210/mcp\",\"headers\":{\"Authorization\":\"Bearer …\"}}}}",
       "name": "maya-2027", "dcc_type": "maya"}'

# 2. List (values masked), probe, refresh, remove.
curl -sS http://127.0.0.1:9765/v1/upstreams
curl -sS -X POST http://127.0.0.1:9765/v1/upstreams/maya-2027/test
curl -sS -X POST http://127.0.0.1:9765/v1/upstreams/maya-2027/refresh
curl -sS -X DELETE http://127.0.0.1:9765/v1/upstreams/maya-2027
```

Import accepts `mcpServers`, `servers`, `mcp.servers`, a `{"server": {…}}`
wrapper, a bare single entry, `url`/`endpoint`/`baseUrl`, and ignores `type`.
One import is one atomic write: every server in the snippet is saved or none
is. A `name` override is only accepted for a single-server snippet, and two
entries resolving to the same name reject the whole batch. Re-importing the
same name **keeps the previous headers when the new entry has none and the URL
is unchanged** (exact comparison: only scheme/host case and default ports are
normalised, so a different path, path case, or query is a different endpoint);
when the URL changes the old credential is never carried over. The import
response's `has_credentials` reports what was actually saved.

Setting `"enabled": false` (via `POST /v1/upstreams`) removes the upstream's
tools from the index immediately and the upstream is never contacted again
while disabled: describe and call of its slugs return `upstream-disabled`
(also for a call that resolved its slug just before the change), and
`POST /v1/upstreams/{name}/refresh` returns `409 upstream-disabled`. Any config change or removal
invalidates the cached snapshot, and a refresh that was in flight when the
upstream changed is discarded instead of restoring old tools.

#### Namespacing and discovery

Every upstream tool is exposed as `<upstream>__<native tool>`; for example the
Maya bridge's `execute_mel_script_maya` becomes
`maya-2027__execute_mel_script_maya`. The double underscore is the gateway's
existing skill/action separator, so adapter tools and vendor tools can never
overwrite each other. Records carry an `origin` object:

```json
{
  "tool_slug": "maya.6475dcf5.maya-2027__list_scene_objects",
  "dcc_type": "maya",
  "origin": {
    "kind": "external_mcp",
    "upstream": "maya-2027",
    "native": true,
    "linked_instance_id": "0f3c…"
  }
}
```

`origin` is only present on federated records, so adapter-only responses keep
their existing shape. `linked_instance_id` is set when a live adapter instance
reports the same bridge (see below); an `instance_id` search filter matches
either the owning or the linked instance.

#### Freshness

Vendor bridges document no SSE stream and no `listChanged` notifications, so
there is nothing to subscribe to. Tool lists are snapshot-cached per upstream
with a TTL (default 300 s, `tool_ttl_secs` per entry). Search never waits on an
upstream that already has a snapshot: a stale one is served and refreshed in
the background. Upstreams without a snapshot are discovered concurrently with
a 5 s bound, only when the search's DCC filter can match them, and a failed
discovery is retried at most every 30 s, so a switched-off bridge does not slow
every search. Describe and call refetch a stale snapshot before use.
`POST /v1/upstreams/{name}/refresh` forces a refetch immediately, which is what
to use after enabling new tools in the application.

Call dispatch applies gateway policy (for example `read_only`) and the linked
DCC instance's lease to the **same** tool definition that is dispatched, so a
vendor flipping a tool from read-only to mutating between indexing and the
call cannot bypass a read-only gateway.

#### Error mapping

| Condition | `error.kind` | Behaviour |
|-----------|--------------|-----------|
| Bridge stopped / port closed / timeout | `upstream-unavailable` | Upstream marked unavailable; other gateway features unaffected. |
| `401`/`403` (stale token) | `upstream-auth-expired` | Message tells the user to reopen the app's MCP page and re-import the copied config. |
| Script needs user approval, unknown/used/expired consent, approved script mismatch | `upstream-tool-error` | Returned **verbatim** as the tool result (`isError: true`). Never retried, never rewritten. |
| Protocol/schema problem | `upstream-protocol-error` | Upstream marked unavailable. |

`Origin`, `Content-Type`, `MCP-Protocol-Version`, and `Mcp-Session-Id` are
owned by the client: caller-supplied values for those headers are dropped, no
browser-style `Origin` is ever sent, and no session id is invented (the bridge
is stateless). `_meta`, `structuredContent`, and other unknown result fields
are preserved, including MCP Apps UI hints.

#### Instance association

Adapters may publish these metadata keys on their registry rows (Maya is the
first; the prefix is generic so Blender/Houdini bridges can reuse it):

`native_mcp_bridge` (`serving` / `stopped` / `forced_off` / `unsupported` /
`unknown`), `native_mcp_bridge_url` (set only while serving),
`native_mcp_bridge_tool_level` (`read_only` / `read_write`),
`native_mcp_bridge_token_mode` (`per_open` / `persistent`),
`native_mcp_bridge_probed_at_unix`, and `native_mcp_assistant`
(`enabled` / `disabled` / `unsupported`).

Metadata never contains a token, so it is **hint-only**: the gateway links an
upstream to the instance whose `native_mcp_bridge_url` matches the configured
URL, and `GET /v1/upstreams` reports `native_bridge_hints` for bridges that are
serving but not configured. It never synthesizes a callable upstream from
metadata alone.

#### Maya 2027 example

1. In Maya: Preferences → MCP (or the status-bar button), enable the bridge,
   and copy the client configuration JSON.
2. Import it with `name: "maya-2027"`, `dcc_type: "maya"`.
3. `GET /v1/upstreams` shows the entry with masked headers, and
   `POST /v1/upstreams/maya-2027/test` confirms the handshake and tool count.
4. Search normally: `{"query": "scene objects", "dcc_type": "maya"}` returns
   both adapter tools and `maya-2027__*` tools, with `origin.native: true`.
5. Call the vendor tools; script tools that need approval return the bridge's
   own consent error until the user approves them in Maya.
6. When the bridge restarts it rotates its token (mode 1 default): copy the
   config again and re-import with the same name. A `401` shows the remediation
   in the error message.

#### Other vendor MCP servers

Nothing above is Maya-specific. Any vendor or community MCP server that the
gateway can reach over Streamable HTTP federates the same way — import its
client configuration with its own `name` and `dcc_type` (for example
`unity`, `unreal`, `blender`, `houdini`, or a custom studio bucket). Adapter
tools and the vendor's tools then appear side by side in one search, each
namespaced and tagged with `origin`, so an agent can combine the adapter's
DCC-MCP skills with the vendor's official tools without either overwriting
the other. Tools the vendor adds later appear after the next TTL refresh or
`POST /v1/upstreams/{name}/refresh`; no gateway code changes are needed.

Choose the entry point by transport:

| Vendor server | Path |
|---------------|------|
| Streamable HTTP endpoint (optionally with headers) | Import it as an upstream (this section). |
| stdio-only server (launched as a command) | Wrap it with `dcc-mcp-server translate --stdio "<command>" --app-type <dcc>`; the bridge registers itself as a gateway instance, so its tools are searched and called like any adapter. |

An adapter that can detect its host's native server should publish the
generic `native_mcp_*` metadata keys described above, so the gateway can link
the upstream to that instance and hint when it is not configured yet.

### Optional Instance Pooling
Instances can opt into warm-pool semantics through the registry fields surfaced
under `pool` in the `gateway://instances` resource:

```json
{
  "status": "busy",
  "pool": {
    "capacity": 1,
    "lease_owner": "workflow-42",
    "current_job_id": "render-001",
    "lease_expires_at": 1770000000,
    "available": false
  }
}
```

Hidden gateway compatibility tools manage these leases; new integrations should
prefer registry resources plus REST orchestration around `/v1/call`:

| Tool | Purpose |
|------|---------|
| `lease action=acquire` / `acquire_dcc_instance` | Reserve an idle instance with a required non-empty `lease_owner` without surrounding whitespace by `dcc_type` (or a specific `instance_id`) and mark it `busy` |
| `lease action=release` / `release_dcc_instance` | Release the lease with the same required `lease_owner` and mark the instance `available` again |

Pooling is optional. Adapters that never call these tools keep the previous
single-instance behavior: entries default to `capacity: 1`, no lease owner, and
`status: "available"`.

An active lease is enforced on both gateway-routed calls and the local
`dccmcp` direct-MCP path. The lease holder must include the same owner
label on every call:

```json
{
  "tool_slug": "houdini.a1b2c3d4.houdini_scene__get_scene_info",
  "arguments": {},
  "meta": {"lease_owner": "workflow-42"}
}
```

For CLI calls, pass the owner with
`--meta-json '{"lease_owner":"workflow-42"}'`. A missing owner returns the
stable error kind `instance-leased`; a different owner returns
`lease-owner-mismatch`. The gateway rejects both before dispatching to the DCC
backend. Expired leases behave as unleased instances, and calls to instances
that were never leased remain backward compatible.

Raw MCP proxy calls use the protocol metadata field instead:
`params._meta.lease_owner`. Lease-rejected JSON-RPC requests are not forwarded;
notifications receive an empty `202 Accepted`, and rejected JSON-RPC batches
return one response per request id while omitting notification responses.

This is a cooperative exclusivity fence, not an authentication boundary.
`lease_owner` is visible in instance inventory and must not be treated as a
secret or authorization token. Use gateway authentication and network policy
to isolate untrusted clients; a client that connects directly to an adapter
endpoint is outside gateway lease enforcement.

Before the gateway routes REST traffic to a backend, it verifies that the target
responds to `GET /v1/readyz` and falls back to `GET /health` only when the
readiness surface is absent. This avoids treating non-MCP listeners such as Maya
`commandPort` as routable backends; posting MCP JSON-RPC to commandPort was a
pre-#818 failure mode that could trigger Maya's modal commandPort security
dialog and block the DCC main thread.

Gateway-native diagnostics are always available as MCP **resources**
(read via `resources/read`), even when no backend is routable:

| Resource URI | Purpose |
|------|---------|
| `gateway://diagnostics/process` | Gateway process metadata plus live/stale/unhealthy instance counts. Optional `?dcc_type=<type>` filter. |
| `gateway://diagnostics/audit` | Gateway pending-call and subscription summary |
| `gateway://diagnostics/metrics` | Gateway-local tool count, live backend count, and timeout settings |
| `gateway://experiments` | Reproducible experiment summaries; append `/{experiment_id}` for runs, Session DAG links, metrics, and evidence-only Judge results. |
| `gateway://governance` | Effective policy, capture/redaction state, quota pressure, and recent governance decisions. |

Backend diagnostics tools remain available as normal prefixed instance tools
when a DCC exposes them.

## Operations: ingress limits, `X-Forwarded-For`, resilience, metrics

These knobs apply to the **elected gateway process** (the HTTP listener on
`McpHttpConfig::gateway_port`). They are read once at process start from the
environment unless noted otherwise.

### Rate limiting and client IP

| Variable | Default | Meaning |
|----------|---------|---------|
| `DCC_MCP_GATEWAY_RATE_LIMIT_PER_MINUTE` | `0` (off) | Max HTTP requests per **client key** per rolling UTC minute. `OPTIONS` is not counted. |
| `DCC_MCP_GATEWAY_XFF_TRUSTED_DEPTH` | `0` | When `> 0`, the client key for rate limiting prefers **`X-Forwarded-For`**: treat the **rightmost** `depth` comma-separated fields as trusted reverse-proxy hops; the next field to the **left** is the client IP. If the header is missing, malformed, or shorter than `depth + 1`, the TCP peer address is used. |

**Security:** only set `DCC_MCP_GATEWAY_XFF_TRUSTED_DEPTH` when every path to the
gateway passes through that many trusted proxies that **overwrite** (not
concatenate untrusted) `X-Forwarded-For`. A client that can reach the gateway
directly could otherwise spoof the header unless your edge strips or replaces
it.

### Request body size

| Variable | Default | Meaning |
|----------|---------|---------|
| `DCC_MCP_GATEWAY_HTTP_BODY_LIMIT_BYTES` | `16777216` (16 MiB) | Hard cap on non-streaming request bodies (`tower_http::limit::RequestBodyLimitLayer`). Long-lived **`GET /mcp` SSE** streams are not subject to a short global HTTP timeout. |

### Backend retries and circuit breaker

| Variable | Default | Meaning |
|----------|---------|---------|
| `DCC_MCP_GATEWAY_READ_RETRY_MAX` | `2` | Extra attempts for **idempotent read** REST hops (`GET` and read-like `POST /v1/search`) after transport / 5xx / 429 failures, with jittered backoff. **Writes** (`POST /v1/call`, JSON-RPC `post`) are not retried. |
| `DCC_MCP_GATEWAY_CIRCUIT_FAILURE_THRESHOLD` | `5` | Consecutive transport-class failures per backend REST base before the circuit opens. |
| `DCC_MCP_GATEWAY_CIRCUIT_OPEN_SECS` | `30` | How long to short-circuit new calls to that backend base. |

### Durable admin audit / trace JSONL (optional)

When `DCC_MCP_GATEWAY_AUDIT_DIR` is set, audit rows and dispatch traces append to
JSONL files under that directory.

| Variable | Default | Meaning |
|----------|---------|---------|
| `DCC_MCP_GATEWAY_AUDIT_MAX_ROWS` | `5000` | Trim oldest lines when a file exceeds this row count. |
| `DCC_MCP_GATEWAY_AUDIT_MAX_BYTES` | `52428800` (~50 MiB) | After row trim, drop oldest lines until each JSONL is under this size. |

### Prometheus (`GET /metrics`)

Build **`dcc-mcp-http`** / **`dcc-mcp-gateway`** with the `prometheus` Cargo
feature and expose `GET /metrics` on the gateway listener (see
`attach_gateway_metrics_route` in `crates/dcc-mcp-gateway`).

Gateway → backend hop failures increment:

**`dcc_mcp_gateway_backend_errors_total{kind="…"}`**

`kind` is a **small fixed vocabulary** (low cardinality). Typical values:

| `kind` | When |
|--------|------|
| `transport` | TCP/TLS/DNS errors, timeouts on send |
| `unreachable` | Readiness probe could not reach the backend |
| `booting` | `/v1/readyz` reports not ready |
| `http_4xx` / `http_5xx` / `http_other` | Non-success HTTP from the backend REST hop |
| `read_body` | Failed to read the HTTP response body |
| `invalid_json` | Response was not valid JSON where expected |
| `jsonrpc_backend` | JSON-RPC `error` object from the backend |
| `empty_result` | JSON-RPC success without `result` |
| `circuit_open` | Local circuit breaker is open for that backend base |
| `other` | REST string errors that do not match the patterns above |

Other series on the same registry (instance gauges, request histograms, etc.)
are documented in `crates/dcc-mcp-telemetry/src/prometheus.rs`.

### Admin dashboard

`GET /admin/api/health` includes `rss_bytes`, `limits` (echoing the env-backed
values above, including `xff_trusted_depth`), and a `circuits` snapshot
(`tracked_backends`, `circuits_open`).

### Event webhooks

Set `DCC_MCP_WEBHOOKS_CONFIG` to a YAML file path to forward EventBus
envelopes (`tool.*`, `skill.*`, `trace.*`, `gateway.*`) to external HTTP
endpoints. Each webhook specifies:

- `name` — stable identifier for logs and delivery-failed events.
- `url` — `http` / `https` endpoint.
- `events` — event name patterns (e.g. `["tool.*", "trace.*"]`).
- `filters` — optional dotted-path matchers with `*`-wildcard support
  (e.g. `attributes.tool_slug: "maya.*"`).
- `delivery.attempts` — retry count (default `3`).
- `delivery.timeout_ms` — per-attempt timeout (default `2_000` ms).
- `backoff_ms` — per-retry delay sequence (default `[200, 1000, 5000]` ms).
- `kind` — optional payload adapter (`generic` by default, `wecom` for an
  Enterprise WeChat group robot markdown message).
- `payload_template` — optional template string using double-braced
  `source.dcc_type` / `attributes.*` paths. When omitted, the raw event
  envelope is POSTed as JSON.
- `message_template` — optional message body for `kind: wecom`; supports
  `$event`, `$dcc-type`, `$instance-id`, `$tool-slug`, `$skill-name`, and
  `$url`.

Example `webhooks.yaml` to forward analytics events:

```yaml
queue_capacity: 256
webhooks:
  - name: analytics-forwarder
    url: https://internal.example.com/api/dcc-analytics
    events:
      - "tool.*"
      - "skill.*"
      - "trace.*"
      - "gateway.instance.*"
    headers:
      Authorization: "Bearer ${ANALYTICS_WEBHOOK_TOKEN}"
    delivery:
      attempts: 3
      timeout_ms: 5000
    filters:
      - name: "tool.completed"
      - name: "skill.loaded"
```

The webhook runtime starts automatically when the env var points at a
valid YAML file. Headers support `${ENV_VAR}` interpolation so tokens
stay out of version control.

Enterprise WeChat message push can also be enabled without a YAML file by
setting `DCC_MCP_WECOM_WEBHOOK_URL`; use `DCC_MCP_WECOM_EVENTS` and
`DCC_MCP_WECOM_TEMPLATE` to override the default failed-tool alert route.

### Sentry error monitoring (Rust backend)

Set `DCC_MCP_SENTRY_DSN` to your Sentry project DSN. The SDK initialises
at server startup and captures panics automatically. Use
`sentry::capture_error` or `sentry::capture_message` for explicit
instrumentation points.

| Variable | Default | Purpose |
|----------|---------|---------|
| `DCC_MCP_SENTRY_DSN` | (disabled) | Sentry project DSN |
| `DCC_MCP_SENTRY_ENVIRONMENT` | `production` | Environment tag |
| `DCC_MCP_SENTRY_RELEASE` | crate version | Release identifier for source-map / commit correlation |
| `DCC_MCP_SENTRY_SAMPLE_RATE` | `1.0` | Error event sample rate (0.0–1.0) |

The feature is compiled by default and skips initialisation entirely when
`DCC_MCP_SENTRY_DSN` is absent, so zero-config deployments pay no overhead.
Build with `--no-default-features` and opt out of `sentry` to exclude the
crate from the binary entirely.

## Dynamic Capability Index and Bounded Tool Exposure (#652-#657)

For large multi-DCC deployments, the gateway **never** publishes every backend
action directly through `tools/list`. The removed `GatewayToolExposure` enum,
`McpHttpConfig.gateway_tool_exposure`, `publishes_backend_tools`, and
`--gateway-tool-exposure` switch are pre-0.15 concepts. There is now one
unconditional surface:

| Surface | What appears in `tools/list` | Agent workflow |
|---------|------------------------------|----------------|
| Gateway MCP | Fixed workflow primitives: `search`, `describe`, `load_skill`, `call`. Instance registry, diagnostics, experiments, governance, catalog, and the **agent workflow guide** are gateway-native resources read via `resources/read`, not tools | `resources/read uri=gateway://instances` (or skip it and go straight to `search` → `describe`), optional `load_skill` from `next_step.arguments`, then `call` with one `tool_slug` or an ordered `calls` batch. Read `gateway://experiments` and `gateway://governance` for agent observability. |
| Gateway REST | `/v1/search`, `/v1/load_skill`, `/v1/unload_skill`, `/v1/describe`, `/v1/call`, `/v1/call_batch`, `/v1/instances`, plus `/v1/resources*`, `/v1/prompts*`, and `/v1/jobs*` | `POST /v1/search` → optional `/v1/load_skill` from `next_step.arguments` → `/v1/describe` → `/v1/call` (or `POST /v1/call_batch` for ordered batches); use resources/prompts/jobs routes for non-tool MCP primitives |
| Direct per-DCC MCP | One DCC server's skills and loaded tools | `search_skills` → `load_skill` → tool call |

The gateway capability index stores compact records keyed by
`<dcc>.<id8>.<tool>` and refreshes on demand, so the first agent query after
startup or `load_skill` sees fresh results without a polling delay. The fixed
MCP workflow tools are cursor-safe and stable; hidden compatibility wrappers
remain callable for pinned clients but are no longer advertised:

| Tool | Purpose |
|------|---------|
| `search` | Search compact capability records by query, DCC type, tags, instance, scene hint, and pagination options; `kind=skill` searches skills |
| `describe` | Fetch the full schema, annotations, and routing record for a selected `tool_slug`, or skill detail for `skill_name` |
| `load_skill` | Load a discovered skill or activate/deactivate one progressive tool group on a target backend |
| `call` | Invoke one `tool_slug` or run an ordered `{calls:[...]}` batch, using the same max-25 guardrail as `/v1/call_batch` |

Use this four-tool dynamic-capability flow whenever an agent is connected to the gateway.
Use the per-DCC Skills-First flow (`search_skills` → `load_skill` → tool call)
when the agent is connected directly to one DCC server.

For REST-only clients, `POST /v1/search` with `loaded_only=false` returns
unloaded hits with `load_state`, `available_groups` when the backend knows
them, and a machine-executable `next_step`. POST that `next_step.arguments`
object to `/v1/load_skill`, or call MCP `load_skill` with the `next_step.mcp`
arguments, then search or describe again. Gateway `load_skill` activates all
declared groups by default (`activate_groups=true` when omitted). Pass
`activate_groups=false` for lazy loading, or use `tool_group` to activate one
group explicitly.

### Gateway call wrapper payloads

Gateway MCP `call`, hidden MCP compatibility routes (`call_tool`, `call_tools`),
and REST `POST /v1/call` / `POST /v1/call_batch` all share the same wrapper contract:

```json
{
  "tool_slug": "maya.a1b2c3d4.maya_scripting__execute_python",
  "arguments": { "code": "cmds.polySphere()" },
  "meta": { "progressToken": "session-42" }
}
```

Only `tool_slug`, `arguments`, and `meta` belong at the wrapper top level.
Backend-specific fields (`code`, `script`, `file_path`, `radius`, …) must be
inside `arguments`. Missing / `null` / empty-string arguments normalize to `{}`;
object roots pass through; object-shaped JSON strings are accepted for connector
compatibility; arrays, numbers, booleans, and non-object strings are rejected by
`dcc-mcp-wire`. Host adapters and connectors should reuse
`dcc_mcp_core.wire.normalize_tool_arguments()` / `normalize_tool_meta()` instead
of each reimplementing coercion.

## Resources and Prompts Aggregation (#731, #732, #818)

The gateway also forwards MCP resources and prompts so agents can exchange
hand-off artefacts and prompt templates across all live DCC instances without
opening per-backend sessions. Since #818 the gateway's backend hop is REST, not
backend JSON-RPC: `GET /v1/resources`, `GET /v1/resources/{uri}`,
`GET /v1/prompts`, and `GET /v1/prompts/{name}?args=<json>`.

**Resources workflow:**

1. Call `resources/list` on the gateway.
2. Treat every returned URI as opaque. Gateway-native resources use
   `gateway://instances`, `gateway://diagnostics/*`, `gateway://experiments`,
   `gateway://governance`, and `gateway://catalog`.
   Forwarded backend resources use a gateway-routable prefix so reads and
   subscriptions can find the owning backend.
3. `resources/list` only emits root pointers for gateway-native families; it
   does not enumerate every `gateway://instances/{id}` or
   `gateway://catalog/{name}`. Read those single-entry URIs directly when you
   already know the id/name.
4. Pass the exact URI returned by `resources/list` to `resources/read`,
   `resources/subscribe`, or `resources/unsubscribe`. Do not strip the
   instance prefix or rebuild URIs manually.

**Prompts workflow:** use `prompts/list` on the gateway to browse prompt
templates from all live backends, then call `prompts/get` with the returned
namespaced prompt name. Any MCP `arguments` object is forwarded through the REST
`args` query parameter and rendered by the backend prompt provider. Backend
prompt changes are surfaced through `notifications/prompts/list_changed`.

## Code pointers

| Piece | File |
|-------|------|
| Subscriber manager, reconnect loop | `crates/dcc-mcp-gateway/src/gateway/sse_subscriber.rs` |
| Per-session SSE plumbing | `crates/dcc-mcp-gateway/src/gateway/handlers/` (`handle_gateway_get`) |
| `tools/call` correlation hooks | `crates/dcc-mcp-gateway/src/gateway/aggregator.rs` / `aggregator/` |
| Subscription watcher and runtime tasks | `crates/dcc-mcp-gateway/src/gateway/tasks.rs` |

## Waiting for terminal results from the gateway (#321)

The gateway applies two separate request budgets to an outbound
`tools/call`:

| Case | Timeout | Source |
|------|---------|--------|
| Sync call (no `_meta.dcc.async`, no `progressToken`) | `backend_timeout_ms` (default 120 s) | `McpHttpConfig` |
| Async opt-in call (`_meta.dcc.async=true` or `_meta.progressToken`) | `gateway_async_dispatch_timeout_ms` (default 60 s) | `McpHttpConfig` |
| Async opt-in **with** `_meta.dcc.wait_for_terminal=true` | `gateway_wait_terminal_timeout_ms` (default 10 min) for the wait, `gateway_async_dispatch_timeout_ms` for the initial queuing step | `McpHttpConfig` |

**Why two timeouts?** An async-dispatched tool replies immediately with
`{status:"pending", job_id:"…"}` once the job has been queued on the
backend. Under cold-start conditions (Maya re-importing a heavy module,
Blender firing up a fresh Python interpreter) even that queuing step can
legitimately take >10 s, so the short sync timeout would surface a
spurious transport error while the backend is still starting the work.

### Response stitching (opt-in)

Clients that cannot consume SSE (plain `curl`, a batch script, a CI
runner) can still get the final result in a single `tools/call`
response by setting `_meta.dcc.wait_for_terminal = true` alongside
`_meta.dcc.async = true`:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "maya__bake_simulation",
    "arguments": {...},
    "_meta": {
      "dcc": {"async": true, "wait_for_terminal": true}
    }
  }
}
```

The gateway now:

1. Forwards the call to the backend with the longer
   `gateway_async_dispatch_timeout_ms` budget.
2. Receives the `{pending, job_id}` envelope and subscribes to the
   per-job broadcast bus owned by the SSE subscriber manager.
3. Blocks the HTTP response until a
   `notifications/$/dcc.jobUpdated` frame with `status in {completed,
   failed, cancelled, interrupted}` arrives over the backend's SSE
   stream, or until `gateway_wait_terminal_timeout_ms` elapses.
4. Merges the terminal status, `result`, and `error` into the original
   pending envelope's `structuredContent` and returns the resulting
   `CallToolResult`. `isError` is set for any non-`completed` status.

### Timeout semantics

If `gateway_wait_terminal_timeout_ms` elapses before a terminal event
arrives, the gateway returns the **last observed** job envelope
annotated with `_meta.dcc.timed_out = true` and leaves the job running
on the backend. Callers can either reconnect over SSE or keep polling
`jobs_get_status` to collect the eventual result.

### Backend disconnect

If the backend SSE stream drops while a waiter is blocked, the gateway
returns a JSON-RPC `-32000` error identifying the backend and the
`job_id`. The job itself is not cancelled — a subsequent restart of
the backend may surface it as `interrupted` (issue #328) when the
persisted job store rehydrates.

If the **gateway process** restarts while the backend still owns the job,
reconnect and poll the same instance-scoped `jobs_get_status` slug with the
same `job_id`. `dccmcp call --wait` does this automatically for transient
connection, 404, 429, 502, 503, and 504 responses until its total wait timeout;
it emits `control_plane_reconnecting` and never resubmits the original tool.
After recovery the final payload includes `wait_recovery`. A 410 response means
the owning DCC/sidecar exited, so the CLI returns `tracking_status=owner_exited`
instead of guessing that the worker stopped.

The in-memory `JobRoute` cache below is only for SSE/cancel correlation. It is
not required for status resumption because the durable correlation keys are
the instance slug and `job_id`. If an external renderer outlives both the DCC
and sidecar, its `job_strategy: isolated` status tool must be owned by that
worker/service; a restarted gateway cannot reconstruct a status API that no
live owner exposes.

## Job-to-backend routing cache (#322)

To forward a `notifications/cancelled { requestId }` from the client to
the backend that actually owns the job, the gateway keeps a small cache:

```rust
pub struct JobRoute {
    pub client_session_id: ClientSessionId,
    pub backend_id: BackendId,            // e.g. http://127.0.0.1:8001/mcp
    pub tool: String,                     // for logs + cancel payload
    pub created_at: DateTime<Utc>,        // GC anchor
    pub parent_job_id: Option<String>,    // #318 cascade
}
// DashMap<Uuid, JobRoute>
```

Populated when the backend reply to a `tools/call` carries a `job_id`.
Consumed by:

- `notifications/cancelled { requestId }` — the gateway resolves
  `requestId → job_id → JobRoute` and POSTs a cancel to `backend_id`.
- Parent-job cascade — if the cancelled job has a `parent_job_id`, or
  *is itself* a parent, the gateway walks the `children_of` index and
  fans the cancel out to every distinct `backend_id` (which may differ
  from the originating backend — `#318` only covered single-server
  cascade, the gateway extends this across backends).

### Lifecycle

- **Insert** — `aggregator::route_tools_call` → `SubscriberManager::bind_job_route`.
- **Auto-evict** — `deliver()` removes the route as soon as a
  `$/dcc.jobUpdated` with a terminal status (`completed`, `failed`,
  `cancelled`, `interrupted`) is observed.
- **TTL GC** — a background task sweeps routes older than
  `gateway_route_ttl_secs` (default 24 h) every 60 s, so a backend
  crash that never emits a terminal event doesn't leak the route.
- **Per-session cap** — `gateway_max_routes_per_session` (default
  1 000). When a session is already holding `cap` live routes a new
  dispatch is rejected with JSON-RPC `-32005 too_many_in_flight_jobs`.

### Python configuration

```python
from dcc_mcp_core import McpHttpConfig

cfg = McpHttpConfig(
    port=0,
    gateway_route_ttl_secs=3600,              # 1 hour
    gateway_max_routes_per_session=500,
)
```

Both fields are also accessible as getters/setters on the returned
`McpHttpConfig` instance.

## Security (issue #1365)

When the gateway runs as a standalone daemon (Recipe 2/3/4) it sits on a
boundary that the local-trust `FileRegistry` does not cover anymore.
This section is the operator-facing contract for authn / authz / TLS on
that boundary.

### Authentication: bearer tokens on the registration plane

The Rust API exposes
[`dcc_mcp_gateway::GatewayAuth`](https://docs.rs/dcc-mcp-gateway) and
[`dcc_mcp_gateway::GatewayAuthToken`](https://docs.rs/dcc-mcp-gateway).
Operators wire them into the gateway by populating
`GatewayConfig::auth` before passing the config to `GatewayRunner`:

```rust
use dcc_mcp_gateway::{GatewayAuth, GatewayAuthToken, GatewayConfig};

let auth = GatewayAuth {
    tokens: vec![
        // One master token that may register any DCC family.
        GatewayAuthToken::any_dcc(std::env::var("DCC_MCP_GATEWAY_MASTER")?),
        // A studio-scoped token confined to Maya + Blender only.
        GatewayAuthToken::for_dcc(
            std::env::var("DCC_MCP_GATEWAY_STUDIO")?,
            ["maya", "blender"],
        ),
    ],
};
let cfg = GatewayConfig { auth, ..GatewayConfig::default() };
```

By default `GatewayAuth::disabled()` is used, which preserves the
historical zero-auth behaviour and remains the safe default for the
single-workstation daemon-backed auto-gateway (Recipe 1 in the topology
section).

### Wire format

Authenticated clients must send the standard `Authorization` header on
every request the auth layer protects:

```http
POST /v1/instances/register HTTP/1.1
Authorization: Bearer dcc-mcp-studio-token-...
Content-Type: application/json

{ "instance_id": "...", "dcc_type": "maya", "mcp_url": "..." }
```

The scheme is case-insensitive (`Bearer`, `bearer`, `BEARER`); the
token is byte-exact. The token comparison uses a constant-time loop to
avoid timing leaks.

### Authorisation: per-token `allowed_dcc` scope

Every `GatewayAuthToken` may declare an `allowed_dcc` set. On
`POST /v1/instances/register`, the gateway compares the request's
`dcc_type` against this set:

- `allowed_dcc == None` — token may register any DCC type.
- `allowed_dcc == Some({"maya", "blender"})` — only registrations with
  `dcc_type ∈ {"maya", "blender"}` succeed.

Other endpoints (call, read-resources, admin) currently re-use the
trust granted at registration time; per-call scope is tracked in
follow-ups under epic #1367.

### Error envelope

When auth fails, the gateway returns a structured JSON envelope. The
shape is agent-friendly and mirrors the rest of the `/v1/*` surface:

```json
{
  "ok": false,
  "success": false,
  "error": {
    "kind": "unauthorized",
    "message": "Authorization header is required for this endpoint."
  }
}
```

`error.kind` is one of:

| Kind                  | Status | Trigger                                                                              |
|-----------------------|--------|--------------------------------------------------------------------------------------|
| `unauthorized`        | 401    | Missing `Authorization` header, non-`Bearer` scheme, or token not in the allow-list. |
| `dcc_scope_mismatch`  | 403    | Token recognised, but `dcc_type` is outside the token's `allowed_dcc`.               |

`dcc_scope_mismatch` additionally carries `error.dcc_type` with the
rejected DCC name to keep the negative path debuggable from logs.

### TLS termination

The gateway daemon **does not** terminate TLS in-binary; that
intentionally matches the stance taken by `dcc-mcp-tunnel-relay`. Run
the daemon behind a reverse proxy (nginx, Caddy, a cloud load balancer)
that owns the certificate lifecycle, HTTP/2, rate limiting, and any
mTLS requirements your environment needs. The bearer-token contract
above continues to work end-to-end as long as the proxy forwards the
`Authorization` header verbatim.

### Hardening checklist for internet-exposed deployments

- TLS terminated by a reverse proxy in front of the daemon — never bind
  the daemon directly to a public interface.
- Bearer tokens stored as secrets (env var, secrets manager, mounted
  file) and never passed via process argv.
- `allowed_dcc` scope on every token unless one truly needs a master
  token for bootstrap.
- `AuditMiddleware` enabled so register / deregister / relay-attach
  lifecycle events land in `audit.jsonl`. The negative-path VRS trace
  at `tests/vrs/traces/core-1365-gateway-auth-negative.jsonl` covers
  the rejection envelopes and can be replayed against any gateway under
  test.
- Rate-limit + WAF rules on the reverse proxy for the `/v1/instances/*`
  paths so token brute-force is bounded.

## Event webhooks

Set `DCC_MCP_WEBHOOKS_CONFIG` to a YAML file path to forward EventBus
envelopes (`tool.*`, `skill.*`, `trace.*`, `gateway.*`) to external HTTP
endpoints. Each webhook specifies:

- `name` — stable identifier for logs and delivery-failed events.
- `url` — `http` / `https` endpoint.
- `events` — event name patterns (e.g. `["tool.*", "trace.*"]`).
- `filters` — optional dotted-path matchers with `*`-wildcard support.
- `delivery.attempts` — retry count (default `3`).
- `delivery.timeout_ms` — per-attempt timeout (default `2_000` ms).
- `backoff_ms` — per-retry delay sequence (default `[200, 1000, 5000]` ms).
- `kind` — optional payload adapter (`generic` by default, `wecom` for an
  Enterprise WeChat group robot markdown message).
- `payload_template` — optional template string using double-braced paths.
- `message_template` — optional message body for `kind: wecom`; supports
  double-braced paths plus `$event`, `$dcc-type`, `$instance-id`, `$tool-slug`,
  `$skill-name`, and `$url`.

Example `webhooks.yaml`:

```yaml
queue_capacity: 256
webhooks:
  - name: analytics-forwarder
    url: https://internal.example.com/api/dcc-analytics
    events:
      - "tool.*"
      - "skill.*"
      - "trace.*"
      - "gateway.instance.*"
    headers:
      Authorization: "Bearer ${ANALYTICS_WEBHOOK_TOKEN}"
    delivery:
      attempts: 3
      timeout_ms: 5000
    filters:
      - name: "tool.completed"
      - name: "skill.loaded"
```

Headers support `${ENV_VAR}` interpolation so tokens stay out of version
control. The webhook runtime starts automatically when the env var points at a
valid YAML file.

Enterprise WeChat can be configured either in the same YAML file or through
dedicated env vars:

```yaml
webhooks:
  - name: wecom-alerts
    kind: wecom
    url: https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=${WECOM_ROBOT_KEY}
    events: ["tool.failed", "gateway.instance.*"]
    message_template: |
      DCC-MCP $event
      DCC: $dcc-type
      Tool: $tool-slug
      URL: $url
```

| Variable | Default | Purpose |
|----------|---------|---------|
| `DCC_MCP_WECOM_WEBHOOK_URL` | (disabled) | Enterprise WeChat group robot webhook URL |
| `DCC_MCP_WECOM_EVENTS` | `tool.failed, webhook.delivery_failed` | Comma or newline separated event patterns |
| `DCC_MCP_WECOM_TEMPLATE` | Built-in markdown template | Message body with `$...` variables |

## Sentry error monitoring (Rust backend)

Set `DCC_MCP_SENTRY_DSN` to your Sentry project DSN. The SDK initialises
at server startup and captures panics automatically. Use
`sentry::capture_error` or `sentry::capture_message` for explicit
instrumentation points.

| Variable | Default | Purpose |
|----------|---------|---------|
| `DCC_MCP_SENTRY_DSN` | (disabled) | Sentry project DSN |
| `DCC_MCP_SENTRY_ENVIRONMENT` | `production` | Environment tag |
| `DCC_MCP_SENTRY_RELEASE` | crate version | Release identifier for source-map / commit correlation |
| `DCC_MCP_SENTRY_SAMPLE_RATE` | `1.0` | Error event sample rate (0.0–1.0) |

The feature is compiled by default and skips initialisation entirely when
`DCC_MCP_SENTRY_DSN` is absent. Build with `--no-default-features` to
exclude the crate from the binary entirely.

See [sentry.md](sentry.md) for full reference including Python API and E2E
tests.

## Admin Integrations panel

The gateway admin dashboard exposes an editable **Integrations** panel at
`GET /admin/api/integrations` (mirrored at `GET /v1/debug/integrations` for
agent access). The panel summarises the effective configuration for Sentry,
event webhooks, WeCom message push, and OTLP tracing:

| Integration | Configuration | Panel shows |
|-------------|---------------|-------------|
| Sentry | Env vars first, then `~/dcc-mcp/etc/sentry.json` | DSN status (masked), environment, release, sample rate |
| Webhooks | `DCC_MCP_WEBHOOKS_CONFIG` first, then `~/dcc-mcp/etc/webhooks.yaml` | Active webhook count and names |
| WeCom message push | Env vars first, then local `webhooks.yaml` entry `wecom-message-push` | Masked robot URL, event patterns, template pending state |
| OTLP tracing | Env vars first, then `~/dcc-mcp/etc/otlp.json` | Endpoint URL, service name, configured headers |

Integrations are still applied at process startup, so edits made in the panel
are staged as `pending_restart` config until the gateway/server process is
restarted. Editable local config defaults to `~/dcc-mcp/etc`; set
`DCC_MCP_ETC_DIR` to choose another writable directory. Environment variables
continue to take precedence over local files. Secrets are masked in both the
JSON response and the browser preview.
See [admin-ui.md](admin-ui.md) for the full API reference.

## Non-goals

HTTP/2 multiplexing tuning and multi-backend failover for the routing
cache (routes are sticky) are out of scope for #320 / #321 / #322.
