# Continuation and exact target identity

Continuation means resuming the same authorized application process and its
application document or scene. A new logical session, stats task ID, or UI
Control `session_id` does not create a new process and does not make a different
scene equivalent.

## Reattach

1. Recover the exact instance/process, native window, and document/scene identity
   observed by the original authorized DCC-MCP or DCC-CUA task.
2. Use `dccmcp list` on the CLI path. For MCP, read the exact instance-qualified
   inventory or resource returned by the connected server. Do not mix the CLI
   and MCP selectors in one workflow.
3. If the exact target is present, reattach and verify the document/scene before
   mutating it. Use fresh schema and operation identifiers when the process
   restarted.
4. If available behind an active DCC-CUA task, reattach its same authorized
   process/document binding. Do not manufacture a PID, native window handle,
   instance ID, session ID, or document ID from a count, title, path, or prior
   example.

## Diagnose zero registration

`live_instances: 0` or `total: 0` proves only that no matching adapter row was
found. It does not prove that the GUI application exited.

For example, observing eight real `maya.exe` processes while local registered
count is zero is a registration/readiness disagreement. Do not tell the user
that Maya is closed and do not launch a replacement application. Run bounded
adapter diagnostics such as `dccmcp doctor`, inspect the selected profile and
registry directory, and check readiness/log details. If a DCC-CUA binding was
already authorized, use bounded metadata discovery to locate the identical
process and document before requesting a fresh snapshot.

## Session identity

- The OS process ID identifies a running process only after current observation.
- A native window handle identifies a window and is not a session ID.
- A DCC-MCP instance ID identifies one adapter registration/routing target.
- A DCC-CUA UI `session_id` scopes control state.
- A stats or agent session ID provides logical workflow attribution.

None of these values is interchangeable. Preserve each exact value in
audit/readback and never invent, synthesize, or silently substitute one for
another.

## New tasks and recovery

Starting or selecting a new instance or document breaks continuation. Do that
only when the user explicitly requests an independent new task, or after the
original target is proven unrecoverable and the user agrees to replacement.
Diagnose the adapter first and report a concise blocker when reattachment cannot
be completed.
