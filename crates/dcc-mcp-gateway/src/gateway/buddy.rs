//! Optional zero-cost-when-absent `dcc-buddy` IPC hooks for `dcc-mcp-gateway`.
//!
//! When `dcc-buddy-daemon` is absent or `DCC_BUDDY_DISABLE=1` is set, every
//! helper checks `BuddyClient::is_connected()` (`Ordering::Relaxed`) first and
//! returns immediately without allocating `String` or `TargetRef` payloads.

use agent_buddy_client::BuddyClient;
use agent_buddy_protocol::{BuddyEvent, BuddyRole, BuddyStatus, OravPhase, TargetRef};
use dcc_mcp_transport::discovery::types::ServiceEntry;

const GATEWAY_SESSION_ID: &str = "gateway";

#[inline(always)]
fn resolve_session(session_id: Option<&str>) -> &str {
    session_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(GATEWAY_SESSION_ID)
}

fn target_for_dcc(dcc_type: Option<&str>) -> Option<TargetRef> {
    dcc_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|app| TargetRef {
            app: Some(app.to_owned()),
            ..Default::default()
        })
}

fn target_for_entry(entry: &ServiceEntry) -> TargetRef {
    TargetRef {
        pid: entry.host_pid.or(entry.pid),
        app: Some(entry.dcc_type.clone()),
        label: entry.display_name.clone(),
        ..Default::default()
    }
}

/// Emit `SessionStart` for the gateway lead session when connected.
#[inline]
pub(crate) fn emit_gateway_session_start(buddy: &BuddyClient) {
    if !buddy.is_connected() {
        return;
    }
    buddy.session_start(
        GATEWAY_SESSION_ID,
        BuddyRole::Lead,
        None,
        "Voxy",
        None,
        None,
    );
}

/// Emit `Status(Search)` + `Orav(Observe)` at the start of `/v1/search`.
#[inline]
pub(crate) fn emit_search_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    query: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::search_started(session_id, query, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let detail = query.map(str::trim).filter(|s| !s.is_empty());
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Search,
        detail: detail.map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Observe,
        ok: None,
        detail: detail.map(str::to_owned),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Done|Failed)` + `Orav(Observe, ok)` when `/v1/search` finishes.
#[inline]
pub(crate) fn emit_search_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    ok: bool,
    detail: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::search_finished(session_id, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let status = if ok {
        BuddyStatus::Done
    } else {
        BuddyStatus::Failed
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: detail.map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Observe,
        ok: Some(ok),
        detail: detail.map(str::to_owned),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Busy)` + `Orav(Act)` when `/v1/call` or `/v1/call_batch` begins.
#[inline]
pub(crate) fn emit_call_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    detail: &str,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::tool_dispatched(session_id, detail, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Busy,
        detail: Some(detail.to_owned()),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Act,
        ok: None,
        detail: Some(detail.to_owned()),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Done|Failed)` + `Orav(Verify, ok)` when `/v1/call` or `/v1/call_batch` ends.
#[inline]
pub(crate) fn emit_call_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    detail: &str,
    ok: bool,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::tool_finished(session_id, detail, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    let status = if ok {
        BuddyStatus::Done
    } else {
        BuddyStatus::Failed
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: Some(detail.to_owned()),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session: session.to_owned(),
        phase: OravPhase::Verify,
        ok: Some(ok),
        detail: Some(detail.to_owned()),
        target: target_for_dcc(dcc_type),
    });
}

/// Emit terminal failure events without any detail, for operations that were
/// rejected before policy-processed arguments were available.
#[inline]
pub(crate) fn emit_failed_without_detail(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    search: bool,
) {
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id).to_owned();
    let phase = if search {
        OravPhase::Observe
    } else {
        OravPhase::Verify
    };
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.clone(),
        status: BuddyStatus::Failed,
        detail: None,
        progress: None,
        target: None,
    });
    buddy.emit_with(|| BuddyEvent::Orav {
        session,
        phase,
        ok: Some(false),
        detail: None,
        target: None,
    });
}

/// Emit `Status(Connecting)` when a skill starts loading. The companion shows voxels
/// assembling into its body. `detail` carries only the skill name; display text is
/// localized by the companion / agent, never hard-coded here.
#[inline]
pub(crate) fn emit_skill_load_begin(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    skill: Option<&str>,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::skill_loading(session_id, skill, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: BuddyStatus::Connecting,
        detail: skill
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Busy|Failed)` once a skill has loaded (Busy: ready to act, not "done").
#[inline]
pub(crate) fn emit_skill_load_end(
    buddy: &BuddyClient,
    session_id: Option<&str>,
    skill: Option<&str>,
    ok: bool,
    dcc_type: Option<&str>,
) {
    crate::gateway::public_events::skill_loaded(session_id, skill, ok, dcc_type);
    if !buddy.is_connected() {
        return;
    }
    let session = resolve_session(session_id);
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status: if ok {
            BuddyStatus::Busy
        } else {
            BuddyStatus::Failed
        },
        detail: skill
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        progress: None,
        target: target_for_dcc(dcc_type),
    });
}

/// Emit `Status(Connecting|Idle)` from the instance probe loop in `tasks/health.rs`.
#[inline]
pub(crate) fn emit_instance_probe_status(
    buddy: &BuddyClient,
    session: &str,
    status: BuddyStatus,
    detail: Option<&str>,
    entry: &ServiceEntry,
) {
    if !buddy.is_connected() {
        return;
    }
    buddy.emit_with(|| BuddyEvent::Status {
        session: session.to_owned(),
        status,
        detail: detail.map(str::to_owned),
        progress: None,
        target: Some(target_for_entry(entry)),
    });
}

#[cfg(test)]
#[path = "buddy_tests.rs"]
mod tests;
