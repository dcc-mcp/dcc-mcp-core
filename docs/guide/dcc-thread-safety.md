# DCC Thread Safety

> **Audience**: adapter authors (`dcc-mcp-maya`, `dcc-mcp-blender`, ...) and
> skill authors who run long computations inside a DCC host.
>
> **TL;DR**: every scene-mutating call must run on the DCC's **main thread**.
> `DeferredExecutor` is the only supported bridge between Tokio HTTP workers
> and that main thread. Long-running jobs must be chunked into per-tick units
> and must use `poll_pending_bounded(max=N)`, never `poll_pending()`.
>
> For Python-side dispatch (running an entire skill *script* on the host's
> UI thread instead of just a Rust callable), see the
> [Callable Dispatcher API](../api/dispatcher.md) — it complements
> `DeferredExecutor` and is the primitive every embedded-Python adapter
> (`mayapy`, `hython`, `unreal-python`) should subclass.

## Why main-thread affinity exists

Every major DCC host enforces main-thread-only access to its scene-mutating
API. The runtime does **not** protect you with locks — calling those APIs from
a worker thread corrupts scene state, segfaults the host, or silently does
nothing. Each DCC ships a canonical "defer to the main thread" primitive:

| DCC | Main-thread-only API | Canonical defer primitive |
|------|-----------------------|---------------------------|
| Maya | `maya.cmds`, `OpenMaya`, `pymel` | `maya.utils.executeDeferred(fn)` / `maya.cmds.evalDeferred("expr")` |
| Blender | `bpy.ops`, `bpy.data`, `bpy.context` | `bpy.app.timers.register(fn, first_interval=0.0)` |
| Houdini | `hou.*` (scene graph, SOPs, HDAs) | `hou.ui.addEventLoopCallback(fn)` |
| 3ds Max | `MaxPlus`, `pymxs.runtime`, MAXScript | `pymxs.runtime.execute("...")` only from main thread (no deferred primitive; use a Qt singleshot timer) |

These primitives all share the same contract:

1. The callable is queued.
2. The DCC event loop invokes it from the main thread at the next safe tick.
3. The callable runs to completion **synchronously** and **blocks the UI**.

Point (3) is why this guide exists: the moment your callable takes more than
~16 ms, the DCC UI stutters; beyond a few hundred ms, the host appears frozen.

## How `DeferredExecutor` bridges Tokio workers to the main thread

`McpHttpServer` accepts HTTP requests on Tokio worker threads. The worker
must **not** touch the scene API directly — instead it submits a task through
`DeferredExecutor`, which parks the task on an `mpsc::channel` and returns a
future. The DCC event loop drains that channel on the main thread.

```text
   Tokio worker (HTTP handler)                DCC main thread
   ───────────────────────────                ─────────────────
   handle.execute(task) ──── mpsc::channel ──► poll_pending_bounded(max=8)
           │                      (bounded)            │
           │                                           │ run task_fn()
           ▼                                           ▼
   await oneshot ◄──────────── oneshot::channel ── send(result)
```

The Rust source of truth for this bridge is small enough to read in one sit:

```rust
// crates/dcc-mcp-http/src/executor.rs (L23-L111)
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

/// A boxed async-compatible task that runs on the DCC main thread.
pub type DccTaskFn = Box<dyn FnOnce() -> String + Send + 'static>;
// ...
impl DeferredExecutor {
    pub fn poll_pending(&mut self) -> usize { /* drain all */ }
    pub fn poll_pending_bounded(&mut self, max: usize) -> usize { /* drain <= max */ }
}
```

The job-dispatcher layer that higher-level adapters implement lives in:

```rust
// crates/dcc-mcp-process/src/dispatcher.rs (L1-L166)
pub enum ThreadAffinity { Main, Named(&'static str), Any }
pub struct JobRequest { /* request_id, affinity, timeout_ms, task */ }
pub trait HostDispatcher {
    fn submit(&self, req: JobRequest) -> oneshot::Receiver<ActionOutcome>;
    fn supported(&self) -> &[ThreadAffinity];
    fn capabilities(&self) -> HostCapabilities;
}
```

When a skill tool is marked `ThreadAffinity::Main`, the adapter routes it
through `DeferredExecutor`; `ThreadAffinity::Any` jobs run on Tokio workers
directly.

### Main-thread affinity in the async path

Starting with issue #332, `McpHttpServer`'s **async dispatch path**
(`async: true` or `async.mode: "fire_and_forget"` in a `tools/call`
request) also respects `ToolMeta.thread_affinity`. Before #332, the
async branch unconditionally ran handlers on Tokio `spawn_blocking`
workers, which was unsafe for tools that touch `maya.cmds`, `bpy.ops`,
`hou.*`, or `pymxs.runtime`.

Flow for an async `tools/call` on a `ThreadAffinity::Main` tool:

```text
HTTP request (Tokio worker)
  │
  ├─▶ JobManager creates job → status = Pending
  ├─▶ Response returned immediately: {job_id, status: "pending"}
  │
  └─▶ Driver task spawned on Tokio:
        │
        ├─▶ executor.submit_deferred(tool_name, cancel_token, task_fn)
        │     │
        │     ├─▶ tx.reserve() races against cancel_token.cancelled()
        │     │     └─▶ if cancelled first → task dropped; runner acknowledges Cancelled
        │     │
        │     └─▶ permit.send(task) → DeferredExecutor::pending queue
        │
        ▼
      DCC main thread pumps poll_pending_bounded(max=8)
        │
        ├─▶ task_fn checks is_cancelled() → skip if cancelled
        └─▶ run handler, send result via oneshot
        │
      Tokio driver awaits oneshot, then updates JobManager terminal state
```

Key invariants:

1. **Envelope is immediate.** `{job_id, status: "pending"}` is returned
   before the task reaches the DCC pump, regardless of affinity.
2. **Main-affined handler runs on the DCC main thread.** The thread ID
   of the handler closure equals the thread that called
   `poll_pending_bounded`. Any-affined handlers stay on Tokio.
3. **Cancellation before pump drops the task.** If the caller requests cancellation
   the job (via `JobManager::cancel`) before the main thread pulls it,
   the wrapper skips execution and the runner acknowledges `Cancelled`.
   An active monolithic closure remains `Running` until it returns; token
   delivery never claims that arbitrary Python or a host API call was pre-empted.
4. **Soft fence.** `submit_deferred` logs a `tracing::warn!` if the
   deferred closure runs longer than 50 ms, surfacing candidates for
   chunking (`@chunked_job`, see [issue #332][chunked]).
5. **Fallback warning.** If a `Main`-affined tool is dispatched in an
   environment without a `DeferredExecutor` (e.g. pure HTTP tests with
   no DCC host), the handler falls back to `spawn_blocking` and logs
   `tracing::warn!` so the misconfiguration is visible.

### Sync-path parity (issue #716)

The **sync** `tools/call` path follows the same rule as the async path:
routing is driven by `ToolMeta.thread_affinity`, not by whether a
`DeferredExecutor` happens to be wired. Before #716 the sync branch
always ran through the executor whenever one existed, so every
`ThreadAffinity::Any` sync tool contended with `Main`-affined tools for
the same single-slot UI dispatcher.

The invariant is now:

> **`affinity: any` tools never block the host UI thread, regardless of
> transport (sync or async) or DCC.**

Concretely:

- `ThreadAffinity::Main` + executor present → runs on DCC main thread via
  `DeferredExecutor`.
- `ThreadAffinity::Main` + explicit standalone opt-in → runs through the
  in-process standalone lane and is marked as main-affinity for enforcement.
- `ThreadAffinity::Main` + no executor → falls back to `spawn_blocking`
  with a warning, or returns `THREAD_AFFINITY_UNAVAILABLE` when the tool
  requires enforcement.
- `ThreadAffinity::Any` → always runs on a Tokio worker via
  `spawn_blocking`, even when an executor is wired.

Sync and async paths share this decision via
`use_main_thread_route(thread_affinity, executor_present)` in
`crates/dcc-mcp-http/src/handlers/tools_call/mod.rs`.

### Standalone main-thread mode

Batch interpreters such as `mayapy` or `hython` may have no GUI event loop and
no dispatcher to pump, while still being safe for DCC API calls from the
adapter-owned in-process lane. In that case, opt in explicitly:

```python
from dcc_mcp_core import DccServerBase, DccServerOptions

opts = DccServerOptions.from_env(
    "maya",
    skills_dir,
    standalone_main_thread=True,
)
server = DccServerBase(opts)
server.register_builtin_actions()
```

This mode is intentionally not automatic. It installs the inline in-process
skill executor before skill discovery and lets MCP `tools/call` plus REST
`/v1/call` satisfy `thread_affinity: main` / `enforce_thread_affinity: true`
without a `DeferredExecutor`. Do not use it for interactive GUI sessions; wire a
real dispatcher there so the DCC UI thread remains the only scene-mutating
thread.

#### Long-running async tools (cooperative contract)

If a long-running operation executes on the DCC main thread, its handler
**must** be cooperative: a 30 s hot loop freezes the UI even when submitted
as a background job. Determine routing from the actual thread affinity and
execution contract. `timeout_hint_secs` alone selects neither async execution
nor the main thread, and does not make blocking host work cooperative.
Async handlers receive the core-assigned identifier at
`params["_meta"]["dcc"]["jobId"]`; treat it as read-only and use it to
associate host-side queue entries, progress, and artefacts with the job. The
server overwrites any client-supplied value, so adapters must never mint or
trust one themselves. Metadata-driven Python `main()` functions intentionally
do not receive reserved `_meta` arguments; call `current_job_id()` instead.
`HostExecutionBridge` also installs a read-only probe backed by the same Rust
cancellation token for MCP and REST jobs.

- **Python `ChunkedRunner` / `@chunked_job`** — yield bounded callables and
  queue the runner with `HostUiDispatcherBase.submit_chunked_runner(...)`.
  The shared dispatcher advances it once per host pump tick, reports progress
  after acknowledged steps, and observes cancellation at the next checkpoint.
- **Rust `current_dispatch_job_context()`** — read the server-owned job context
  inside a custom Rust handler and call `is_cancelled()` between chunks.
  `submit_deferred` also skips a task that is cancelled before the host pump
  starts it.
- **`DccExecutorHandle::yield_frame()`** (Rust) — an `async fn` that
  parks a no-op task on the DCC main thread and awaits it, allowing the
  pump to tick the UI once. Use between chunks from a Tokio driver. The
  Python equivalent is "return control to the pump between batches"
  (i.e. do not call `poll_pending_bounded` recursively; split work
  across ticks via the DCC's own timer primitive).

```python
from dcc_mcp_core import chunked_job, current_job_id

@chunked_job(total=100)
def bake_frames():
    for frame in range(100):
        yield lambda frame=frame: bake_one_frame(frame)

dispatcher.submit_chunked_runner("bake-frames", bake_frames(), job_id=current_job_id())
```

```rust
use dcc_mcp_actions::current_dispatch_job_context;

// Inside a handler. Keep each unit bounded; an adapter-owned pump/timer must
// schedule separate ticks when the UI also needs to redraw between batches.
for batch in batches {
    if current_dispatch_job_context().is_some_and(|job| job.is_cancelled()) {
        return;
    }
    process_one_bounded_unit(batch);
}
```

This contract covers in-process Rust/Python handlers reached through MCP or
REST. Subprocess, native IPC, and remote bridge adapters must explicitly
forward the server-owned job id and cancellation signal. Cancellation cannot
safely pre-empt an already-running DCC-native call or an uncooperative hot
loop; keep each main-thread chunk short and return to the host pump.

Forbidden patterns inside a deferred closure (surfaced by soft-fence warnings):

- `time.sleep(n)` / `std::thread::sleep(n)` — blocks the DCC UI.
- `threading.Thread(...).start()` that calls scene APIs — violates the
  main-thread contract regardless of how it was scheduled.
- Blocking I/O (`requests.get`, synchronous DB calls, large file reads)
  — do these on the Tokio worker *before* calling `submit_deferred`.

See [ADR 002](../adr/002-dcc-main-thread-affinity.md) for the
architectural rationale.

[chunked]: https://github.com/dcc-mcp/dcc-mcp-core/issues/332

## Dispatcher-first server construction

Embedded adapters should create their host dispatcher before skill discovery and
pass it into `DccServerBase`:

```python
dispatcher = create_blender_dispatcher()
server = BlenderMcpServer(port=8765, dispatcher=dispatcher)
server.register_builtin_actions()
handle = server.start()
```

`DccServerBase` installs the in-process executor immediately after the inner
`McpHttpServer` is created, so any later `register_builtin_actions()` or
`load_skill()` call wires scripts through the dispatcher. This avoids the late
attachment race where a main-thread skill is discovered before the adapter has
registered its UI-thread bridge.

For plugin entry points, prefer `HostExecutionBridge(dispatcher=...)` and pass
it via `DccServerOptions.from_env(..., execution_bridge=bridge)` then
`DccServerBase(opts)` before skill loading. The
bridge also exposes `dispatch_callable(...)` for dynamic host work, so skill
scripts and direct callables share the same affinity metadata and structured
error normalization. See [Server Factory API](../api/factory.md).

### Python usage

```python
from dcc_mcp_core._core import DeferredExecutor  # not yet in public __init__

executor = DeferredExecutor(capacity=16)

# From any thread (e.g. MCP HTTP handler):
executor.execute(lambda: maya.cmds.polySphere(radius=1.0))

# In the DCC idle callback:
executor.poll_pending_bounded(max=8)  # bounded per tick — see below
```

## Rules for long-running jobs

A "long-running job" is anything that cannot complete inside one DCC tick
(~16 ms at 60 FPS, ~33 ms at 30 FPS). Examples: playblast, batch render,
thousands of scene-graph edits, USD composition, heavy geometry generation.

Three non-negotiable rules:

### 1. Chunk work into per-tick units

Render one frame per timer tick, not all frames in one call. Process
geometry in batches of N primitives, not the whole mesh. The chunk size
should leave the DCC at least 50 % of each tick for the UI.

```python
# Good: one frame per Blender timer tick
frame_iter = iter(range(1, 241))

def render_next():
    try:
        frame = next(frame_iter)
    except StopIteration:
        return None  # unregister timer
    bpy.context.scene.frame_set(frame)
    bpy.ops.render.render(write_still=True)
    return 0.0  # reschedule immediately

bpy.app.timers.register(render_next)
```

### 2. Cooperative checkpoints

Between chunks, check a cancellation flag and yield control back to the
DCC. See [issue #329 — `check_cancelled()`](https://github.com/dcc-mcp/dcc-mcp-core/issues/329)
for the planned cooperative-cancellation primitive.

```python
for batch in chunks(primitives, size=500):
    if job.check_cancelled():           # #329
        return skill_error("Cancelled by user", "cancelled")
    create_primitives(batch)
    # control returns to DCC between batches
```

### 3. Use `poll_pending_bounded(max=N)`, never `poll_pending()`

`poll_pending()` drains **every** queued task before returning — if 50 tasks
arrive simultaneously, the DCC freezes for the sum of their runtimes.
`poll_pending_bounded(max=N)` caps each pump to `N` tasks so the event loop
can redraw between batches.

```python
# ❌ bad — unbounded; a burst of tasks will freeze the UI
executor.poll_pending()

# ✅ good — bounded; up to 8 tasks per tick, worst-case latency is known
executor.poll_pending_bounded(max=8)
```

A reasonable starting value is `max=8` at 60 FPS; tune down if individual
tasks are expensive.

Use `@chunked_job` plus `HostUiDispatcherBase.submit_chunked_runner()` to
encode rules (1) and (2) without adapter-local queue pumping.

## Forbidden patterns

### `time.sleep()` inside a `DccTaskFn`

A `DccTaskFn` runs on the DCC main thread. `time.sleep(n)` blocks that
thread — the host freezes for `n` seconds.

```python
# ❌ freezes Maya for 5 seconds
executor.execute(lambda: (time.sleep(5), cmds.polySphere()))
```

If you need a delay, reschedule via the DCC's own timer primitive
(`maya.utils.executeDeferred`, `bpy.app.timers.register`, etc.) and return
control to the event loop.

### Native OS threads from a skill script for scene ops

Spawning `threading.Thread` and calling `maya.cmds` / `bpy.ops` from it
bypasses the main-thread contract entirely. Even if it appears to work in
testing, it will segfault or corrupt state under load.

```python
# ❌ Undefined behaviour — Maya API is not thread-safe
threading.Thread(target=lambda: cmds.polySphere()).start()
```

Use `DeferredExecutor.execute(...)` instead — it is the only thread-safe
path into the scene API.

### Blocking I/O on the main thread

`requests.get(url)`, `urllib.urlopen(...)`, synchronous database calls,
large file reads — none of these belong in a `DccTaskFn`. They block the
event loop exactly like `time.sleep`.

```python
# ❌ blocks the DCC UI for the duration of the HTTP round-trip
executor.execute(lambda: json.loads(requests.get(url).text))
```

Perform I/O on the Tokio worker (before submitting), then pass the
already-resolved payload into the `DccTaskFn`:

```python
# ✅ I/O on the worker; only the scene call is deferred
payload = requests.get(url).json()          # Tokio worker
executor.execute(lambda: apply_to_scene(payload))  # main thread
```

## See also

- [Writing a DCC host adapter](./host-adapter.md) — subclass
  [`dcc_mcp_core.host.HostAdapter`][HostAdapter] to wire your DCC's
  native idle primitive into the dispatcher in 3 small methods.
  Recommended entry point for new DCC integrations
  (`dcc-mcp-blender`, `dcc-mcp-maya`, `dcc-mcp-photoshop`, …).
- [ADR 002 — DCC Main-Thread Affinity](../adr/002-dcc-main-thread-affinity.md)
  — the architectural rationale for this design.
- [Getting Started → DeferredExecutor](./getting-started.md#deferredexecutor-—-dcc-main-thread-safety)
  — minimal "hello world" example.
- [agents-reference.md → DCC Integration Architectures](./agents-reference.md#dcc-integration-architectures)
  — per-DCC bridge patterns (embedded Python / WebSocket / WebView).
- [Issue #329 — `check_cancelled()`](https://github.com/dcc-mcp/dcc-mcp-core/issues/329)
  — cooperative cancellation for chunked jobs.
- [Issue #332 — `@chunked_job`](https://github.com/dcc-mcp/dcc-mcp-core/issues/332)
  — decorator that encodes the chunking + checkpoint rules.

[HostAdapter]: https://github.com/dcc-mcp/dcc-mcp-core/blob/main/python/dcc_mcp_core/host/_adapter.py
