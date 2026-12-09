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

Given a snapshot of `ObservedInstance` values and a `dcc_type`:

1. **Pinned instance** — a `pinned_instance_id` must be honored. If that exact
   canonical id is missing, malformed, or not routable, the rule returns
   `blocked/pinned_instance_unavailable`. Never substitute another process.
2. **Code reload** — `code_reload_required=True` returns `restart` on the
   existing target. This is the *only* reason to restart a process. A new
   test task is not a restart reason.
3. **Dirty scene** — if the target scene has unsaved changes, the rule returns
   `save_first`. `new_scene` is in-process and never force-discards unsaved
   work; only explicit `force_discard_dirty=True` permits `new_scene` on a
   dirty scene.
4. **One routable instance** — the default `replace_scene=True` returns
   `new_scene` (in-process, same id and pid); `replace_scene=False` returns
   `attach` and leaves the current scene untouched.
5. **Zero instances** — returns `launch`. Launching still requires the
   operator authorization and launch-plan validation owned by
   `start-instance`.
6. **Several instances** — returns `blocked/ambiguous_instances`. Do not pick
   a winner from list order or process title.

Malformed instance ids, unroutable rows, and rows for another `dcc_type` are
ignored.

## Actions

| Action | Meaning |
|--------|---------|
| `attach` | Continue in the exact instance, keep its scene. |
| `new_scene` | In-process `file(new=True)`/`cmds.file(new=True)` on that instance. No new host. |
| `save_first` | Scene is dirty; save it or select a clean instance before replacing. |
| `restart` | Adapter/plugin code changed and must be reloaded. |
| `launch` | Zero matching instances; authorized `start-instance` may spawn a host. |
| `blocked` | Pinned target unavailable or reuse ambiguous; no process is touched. |

## Adapter checklist

- Stamp the project/operation binding on registration so discovery can see
  the instance (see [adapter-launch-plan-contract.md](adapter-launch-plan-contract.md)).
- Feed the rule only observations you can prove are live and routable. Never
  fabricate an instance id, PID, or scene state.
- Execute `new_scene` on the host/UI thread; it does not terminate the process.
- Treat the rule's returned `instance_id` as a routing hint to re-validate at
  dispatch time, not as an authorization grant.
- This module is in the py37-lite import-light namespace. Keep new code here
  compatible with Python 3.7 syntax (with `from __future__ import annotations`).

## Verification gap this rule does not close

The rule decides *whether* to reuse. It cannot make a remotely launched host
stay alive long enough to register. If a launched Maya exits before
registration, the process/launch path must be fixed in that adapter; until
then no same-instance PID/id comparison is possible. See the umbrella issue
for the current status of that real-machine verification.
