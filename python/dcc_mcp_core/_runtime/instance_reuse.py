"""Pure instance-reuse decision rule shared by CLI, core, and adapters.

This module intentionally performs no I/O. Callers observe instances from the
registry or local process inventory, pass a snapshot to :func:`decide_instance_reuse`,
and execute the returned action. That keeps the rule testable and identical
across every DCC adapter.

The precedence is deliberate:

1. A pinned instance id must be honored or the operation is blocked; never
   silently substitute a replacement host.
2. Code reload is the only reason to restart a process.
3. A dirty scene is saved (or blocked) before any in-process replacement;
   unsaved work is never force-discarded unless the caller is explicit.
4. Exactly one routable instance of the requested DCC type is attached and
   pinned. Zero instances authorize a launch; several are ambiguous.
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
SCENE_CLEAN = "scene_clean"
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


def decide_instance_reuse(
    observations: list[ObservedInstance],
    dcc_type: str,
    *,
    pinned_instance_id: str | None = None,
    replace_scene: bool = True,
    force_discard_dirty: bool = False,
    code_reload_required: bool = False,
) -> ReuseDecision:
    """Decide how to continue a task without launching a needless new host.

    ``observations`` is a snapshot of currently observed instances. It is read
    only. ``pinned_instance_id`` binds the task to one instance; a pin that is
    missing or not routable blocks the operation rather than replacing it.
    ``replace_scene`` selects between attaching to the existing scene and
    starting a new one in the same process. ``force_discard_dirty`` is the
    explicit opt-in required to discard unsaved work. ``code_reload_required``
    is the sole restart trigger.
    """
    matches = _matching_instances(observations, dcc_type, pinned_instance_id)

    if pinned_instance_id is not None and not matches:
        return ReuseDecision(BLOCKED, reason=PINNED_UNAVAILABLE)

    if not matches:
        return ReuseDecision(LAUNCH, reason=ZERO_INSTANCES)

    if len(matches) > 1:
        return ReuseDecision(BLOCKED, reason=AMBIGUOUS)

    instance = matches[0]
    instance_id = normalize_instance_id(instance.instance_id)
    if code_reload_required:
        return ReuseDecision(RESTART, instance_id=instance_id, pid=instance.pid, reason=CODE_RELOAD)

    if instance.scene_dirty:
        if not force_discard_dirty:
            return ReuseDecision(SAVE_FIRST, instance_id=instance_id, pid=instance.pid, reason=SCENE_DIRTY)
        return ReuseDecision(NEW_SCENE, instance_id=instance_id, pid=instance.pid, reason=SCENE_DIRTY_FORCED)

    if not replace_scene:
        return ReuseDecision(ATTACH, instance_id=instance_id, pid=instance.pid, reason=SCENE_CLEAN)
    return ReuseDecision(NEW_SCENE, instance_id=instance_id, pid=instance.pid, reason=SCENE_CLEAN)
