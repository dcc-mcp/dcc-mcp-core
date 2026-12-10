# Instance reuse rule for consecutive tasks

A new task continues in an existing DCC instance whenever one is available.
The decision is a pure function shared across CLI, core, and every adapter:
`dcc_mcp_core._runtime.instance_reuse.decide_instance_reuse`. It performs no
I/O; callers observe instances, decide, then act.

## Why a pure rule

Discovery, routing, and process control differ by host and transport. Keeping
the *decision* side-effect-free makes the same contract testable once and
identical on Maya, Blender, Houdini, and every other adapter. Do not re-implement
this precedence in a launch script or a skill.

## Precedence

Given a snapshot of `ObservedInstance` values, optional `ObservedProcess`
values from local inventory, and a `dcc_type`:

1. **Pinned instance** — a `pinned_instance_id` must be honored. If that exact
   canonical id is missing, malformed, or not routable, the rule returns
   `blocked/pinned_instance_unavailable`. Never substitute another process.
2. **Zero vs. pending** — with no routable target, the rule returns `launch`
   only when there are genuinely no instances and no host process. A known
   instance that is currently unroutable, or a `local_processes` row for this
   dcc type, returns `blocked/pending_instance_registration`: wait for or
   repair registration rather than launching a second host.
3. **Several instances** — returns `blocked/ambiguous_instances`. Do not pick
   a winner from list order or process title.
4. **Scene protection before replacement** — unsaved work is protected before
   *any* process replacement, including a code-reload restart. When the scene
   is dirty and `force_discard_dirty` is not explicitly set, the rule returns
   `save_first`. This takes priority over `code_reload_required`.
5. **Code reload** — with a clean (or explicitly force-discarded) scene,
   `code_reload_required=True` returns `restart`. This is the *only* reason to
   restart a process. A new test task is not a restart reason.
6. **One routable instance** — `replace_scene=False` returns `attach` and keeps
   the scene untouched; this wins over `force_discard_dirty`, so a dirty scene
   is preserved. With `replace_scene=True` (the default) a clean scene returns
   `new_scene` (in-process, same id and pid); a dirty scene needs either a
   save or an explicit `force_discard_dirty=True`.
7. **Zero instances** — returns `launch`. Launching still requires the
   operator authorization and launch-plan validation owned by
   `start-instance`.

Malformed instance ids and rows for another `dcc_type` are ignored. An
unroutable row of the requested type is *not* ignored — it is a pending
registration and must not trigger a launch.

## Actions

| Action | Meaning |
|--------|---------|
| `attach` | Continue in the exact instance, keep its scene. |
| `new_scene` | In-process `file(new=True)`/`cmds.file(new=True)` on that instance. No new host. |
| `save_first` | Scene is dirty; save it or select a clean instance before replacing. |
| `restart` | Adapter/plugin code changed and must be reloaded (scene clean or forced). |
| `launch` | Zero matching instances and no host process; authorized `start-instance` may spawn a host. |
| `blocked` | Pinned target unavailable, reuse ambiguous, or a host is pending registration; no process is touched. |

## Adapter checklist

- Stamp the project/operation binding on registration so discovery can see
  the instance (see [adapter-launch-plan-contract.md](adapter-launch-plan-contract.md)).
- Feed the rule only observations you can prove are live and routable. Never
  fabricate an instance id, PID, or scene state.
- Pass local host processes that have no live registration as
  `ObservedProcess` so a still-starting host is not mistaken for zero
  instances and duplicated by a launch.
- Execute `new_scene` on the host/UI thread; it does not terminate the process.
- Treat the rule's returned `instance_id` as a routing hint to re-validate at
  dispatch time, not as an authorization grant.
- This module is in the py37-lite import-light namespace. Keep new code here
  compatible with Python 3.7 syntax (with `from __future__ import annotations`).

## Wiring the rule into an entry point

The rule is intentionally I/O-free, so each caller owns observation and
execution. A correct integration follows the same stages:

1. **Observe** — read the live FileRegistry rows for `dcc_type` into
   `ObservedInstance` (canonical `instance_id`, `host_pid`/`pid`, `routable`),
   and read the local process inventory into `ObservedProcess` for hosts that
   exist but have no registration row yet. Never invent an id or pid.
2. **Decide** — call `decide_instance_reuse(snapshot, dcc_type, ...)` with the
   task's pin, scene/intent flags, and the process snapshot.
3. **Execute** — `attach`/`new_scene` pin the returned `instance_id` and route
   to that exact host; `save_first` saves or selects a clean instance;
   `restart` reloads adapter/plugin code only; `launch` calls `start-instance`
   with the operator authorization and launch-plan checks it already
   enforces; `blocked` stops without touching a process.

`start-instance` (CLI) and the adapter launch paths (for example Maya's
`gui_bootstrap.launch_maya_gui`) are the concrete callers: both must observe
existing instances/processes and pass the snapshot before spawning a host.
The acceptance comparison is a sequence of tasks carrying the same process id
and instance id, with `new_scene` staying in-process; that evidence must come
from a real host run, not from the pure rule's tests.

## Verification gap this rule does not close

The rule decides *whether* to reuse. It cannot make a remotely launched host
stay alive long enough to register. If a launched Maya exits before
registration, the process/launch path must be fixed in that adapter; until
then no same-instance PID/id comparison is possible. See the umbrella issue
for the current status of that real-machine verification.
