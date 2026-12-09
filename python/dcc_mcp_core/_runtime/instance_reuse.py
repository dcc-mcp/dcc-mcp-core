"""Pure instance-reuse decision rule shared by CLI, core, and adapters.

This module intentionally performs no I/O. Callers observe instances from the
registry or local process inventory, pass a snapshot to :func:`decide_instance_reuse`,
and execute the returned action. That keeps the rule testable and identical
across every DCC adapter.

The precedence is deliberate:

1. A pinned instance id must be honored or the operation is blocked; never
   silently substitute a replacement host.
2. Launch requires a confirmed zero-instance state: unroutable rows and local
   host processes are pending registration and block instead.
3. Unsaved work is protected before *any* process replacement, including a
   code-reload restart. Only an explicit ``force_discard_dirty`` may waive it.
4. Code reload is the only reason to restart a process; attaching keeps the
   scene untouched and wins over force-discard.
5. Exactly one routable instance of the requested DCC type is attached or
   given a new in-process scene, staying on the same id and pid.
"""

from __future__ import annotations

from dataclasses import dataclass

from dcc_mcp_core._runtime.instance_identity import normalize_instance_id

# Actions
ATTACH = "attach"
NEW_SCENE = "new_scene"
SAVE_FIRST = "save_first"
RESTART = "restart"
LAUNCH = "launch"
BLOCKED = "blocked"

# Block / reason markers
PINNED_UNAVAILABLE = "pinned_instance_unavailable"
AMBIGUOUS = "ambiguous_instances"
ZERO_INSTANCES = "zero_instances"
PENDING_REGISTRATION = "pending_instance_registration"
SCENE_CLEAN = "scene_clean"
SCENE_PRESERVED = "scene_preserved"
SCENE_DIRTY = "scene_dirty"
SCENE_DIRTY_FORCED = "scene_dirty_force_discarded"
CODE_RELOAD = "code_reload_required"


@dataclass(frozen=True)
class ObservedInstance:
    """One observation of a routable DCC instance.

    ``instance_id`` must be canonical UUID text; malformed ids are ignored by
    the decision rule. ``routable`` distinguishes a live registration from a
    process that could not be reached. ``scene_dirty`` is whether unsaved
    changes exist in that instance's current scene.
    """

    instance_id: str
    dcc_type: str
    pid: int = 0
    routable: bool = True
    scene_dirty: bool = False


@dataclass(frozen=True)
class ObservedProcess:
    """A local host process seen by inventory but without a live registration.

    A process that has not finished registering has no canonical instance id
    yet. Supplying it here prevents the rule from treating it as a confirmed
    zero-instance state and launching a duplicate host.
    """

    dcc_type: str
    pid: int = 0


@dataclass(frozen=True)
class ReuseDecision:
    """The action a caller should take for a task continuation.

    ``instance_id`` and ``pid`` describe the exact existing target and are
    present only for actions that operate on one. Never synthesize them from
    counts, titles, or process inventories.
    """

    action: str
    instance_id: str | None = None
    pid: int = 0
    reason: str = ""


def _matching_instances(observations, dcc_type, pinned_instance_id):
    """Select valid, routable observations of the requested DCC type."""
    normalized_pin = normalize_instance_id(pinned_instance_id)
    if pinned_instance_id is not None and normalized_pin is None:
        # A syntactically invalid pin can never be honored.
        return []
    matches = []
    for item in observations:
        if item is None or not item.routable:
            continue
        if item.dcc_type != dcc_type:
            continue
        canonical = normalize_instance_id(item.instance_id)
        if canonical is None:
            continue
        if normalized_pin is not None and canonical != normalized_pin:
            continue
        matches.append(item)
    return matches


def _has_pending_process(observations, local_processes, dcc_type):
    """Whether a host process exists but has no routable registration yet.

    Two signals count: a live local process from inventory, and a row of this
    dcc type that is currently unroutable. Both mean the caller must wait for
    or repair registration, not launch another host.
    """
    if any(process is not None and process.dcc_type == dcc_type and process.pid > 0 for process in local_processes):
        return True
    # An unroutable row of this dcc type is a known host awaiting registration;
    # its id may not be canonical yet, but the process still exists.
    return any(item is not None and not item.routable and item.dcc_type == dcc_type for item in observations)


def decide_instance_reuse(
    observations: list[ObservedInstance],
    dcc_type: str,
    *,
    pinned_instance_id: str | None = None,
    replace_scene: bool = True,
    force_discard_dirty: bool = False,
    code_reload_required: bool = False,
    local_processes: tuple[ObservedProcess, ...] = (),
) -> ReuseDecision:
    """Decide how to continue a task without launching a needless new host.

    ``observations`` is a snapshot of currently observed instances. It is read
    only. ``pinned_instance_id`` binds the task to one instance; a pin that is
    missing or not routable blocks the operation rather than replacing it.
    ``replace_scene`` selects between attaching to the existing scene and
    starting a new one in the same process. ``force_discard_dirty`` is the
    explicit opt-in required to discard unsaved work. ``code_reload_required``
    is the sole restart trigger. ``local_processes`` lists host processes seen
    by local inventory; a process without a routable registration blocks as
    pending instead of authorizing a duplicate launch.
    """
    matches = _matching_instances(observations, dcc_type, pinned_instance_id)

    if pinned_instance_id is not None and not matches:
        return ReuseDecision(BLOCKED, reason=PINNED_UNAVAILABLE)

    if not matches:
        if _has_pending_process(observations, local_processes, dcc_type):
            return ReuseDecision(BLOCKED, reason=PENDING_REGISTRATION)
        return ReuseDecision(LAUNCH, reason=ZERO_INSTANCES)

    if len(matches) > 1:
        return ReuseDecision(BLOCKED, reason=AMBIGUOUS)

    instance = matches[0]
    instance_id = normalize_instance_id(instance.instance_id)

    # Protect unsaved work before ANY process replacement, including a reload.
    if code_reload_required:
        if instance.scene_dirty and not force_discard_dirty:
            return ReuseDecision(SAVE_FIRST, instance_id=instance_id, pid=instance.pid, reason=SCENE_DIRTY)
        return ReuseDecision(RESTART, instance_id=instance_id, pid=instance.pid, reason=CODE_RELOAD)

    # Attaching never replaces the scene, so a dirty scene is safe to keep and
    # force_discard_dirty has no bearing on this branch.
    if not replace_scene:
        return ReuseDecision(ATTACH, instance_id=instance_id, pid=instance.pid, reason=SCENE_PRESERVED)

    if instance.scene_dirty:
        if not force_discard_dirty:
            return ReuseDecision(SAVE_FIRST, instance_id=instance_id, pid=instance.pid, reason=SCENE_DIRTY)
        return ReuseDecision(NEW_SCENE, instance_id=instance_id, pid=instance.pid, reason=SCENE_DIRTY_FORCED)

    return ReuseDecision(NEW_SCENE, instance_id=instance_id, pid=instance.pid, reason=SCENE_CLEAN)
