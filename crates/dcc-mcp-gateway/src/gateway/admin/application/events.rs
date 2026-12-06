//! Admin event utilities and SSE streaming endpoint.
//!
//! - `contend_event_to_admin_row`: converts contention events to admin log rows.
//! - `handle_admin_events`: `GET /admin/api/events` & `GET /v1/events` SSE stream
//!   with optional `topics`, `since_seq`, and `Last-Event-ID` replay support.

use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::{self, Stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use super::super::state::AdminState;
use crate::gateway::event_log::{ContendEvent, EventKind};

const MAX_SSE_REPLAY: usize = 128;

/// Query parameters for `/admin/api/events` and `/v1/events`.
#[derive(Debug, Default, Deserialize)]
pub struct EventsStreamQuery {
    /// Comma-separated topic filter (e.g. `node.transition,contention`). Empty = all.
    pub topics: Option<String>,
    /// Replay missed node transition events strictly after this sequence number.
    pub since_seq: Option<u64>,
}

pub(crate) fn contend_event_to_admin_row(e: ContendEvent) -> Value {
    if matches!(e.event, EventKind::OperatorNote) {
        let message = e
            .reason
            .clone()
            .unwrap_or_else(|| "operator note".to_string());
        return json!({
            "timestamp": e.timestamp,
            "level": "info",
            "message": message,
            "source": "admin",
            "event": e.event,
            "dcc_type": e.dcc_type,
            "instance_id": e.instance_id,
            "reason": e.reason,
        });
    }
    let label = e.event.as_label();
    let mut message = format!("{label} dcc_type={} instance={}", e.dcc_type, e.instance_id);
    if let Some(r) = &e.reason {
        message.push_str(" - ");
        message.push_str(r);
    }
    json!({
        "timestamp": e.timestamp,
        "level": "info",
        "message": message,
        "source": "contention",
        "event": e.event,
        "dcc_type": e.dcc_type,
        "instance_id": e.instance_id,
        "reason": e.reason,
    })
}

/// SSE event wrapper sent to admin UI and SDK clients.
#[derive(Debug, Clone, serde::Serialize)]
struct AdminSseEvent {
    #[serde(rename = "type")]
    event_type: String,
    topic: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replayed: Option<bool>,
    data: Value,
}

fn parse_topics(topics: Option<&str>) -> Option<HashSet<String>> {
    let set: HashSet<String> = topics?
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if set.is_empty() { None } else { Some(set) }
}

fn topic_allowed(filter: &Option<HashSet<String>>, topic: &str) -> bool {
    match filter {
        None => true,
        Some(allowed) => {
            topic == "lag"
                || allowed.contains(topic)
                || allowed.iter().any(|p| {
                    p.strip_suffix(".*").is_some_and(|prefix| {
                        topic.starts_with(prefix) && topic[prefix.len()..].starts_with('.')
                    })
                })
        }
    }
}

fn replay_cursor(query: &EventsStreamQuery, headers: &HeaderMap) -> Option<u64> {
    query.since_seq.or_else(|| {
        headers
            .get("last-event-id")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
    })
}

/// `GET /admin/api/events` & `GET /v1/events` — Server-Sent Events stream for real-time updates.
///
/// Streams gateway events (`node.transition`, contention, health/instance updates) to clients
/// with optional `topics` filtering and `since_seq` / `Last-Event-ID` replay of recent
/// `node.transition` events. Includes a keep-alive heartbeat every 15 seconds.
pub async fn handle_admin_events(
    State(s): State<AdminState>,
    headers: HeaderMap,
    Query(query): Query<EventsStreamQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let topic_filter = parse_topics(query.topics.as_deref());
    let cursor = replay_cursor(&query, &headers);

    let replayed: Vec<Result<Event, Infallible>> = if let Some(since_seq) = cursor
        && topic_allowed(&topic_filter, "node.transition")
    {
        s.gateway
            .node_state()
            .recent_transitions(Some(since_seq), MAX_SSE_REPLAY)
            .into_iter()
            .filter_map(|ev| {
                let id_str = ev.seq.to_string();
                let data = serde_json::to_string(&AdminSseEvent {
                    event_type: "node.transition".to_string(),
                    topic: "node.transition".to_string(),
                    id: Some(id_str.clone()),
                    seq: Some(ev.seq),
                    replayed: Some(true),
                    data: json!(ev),
                })
                .ok()?;
                Some(Ok(Event::default()
                    .event("node.transition")
                    .id(id_str)
                    .data(data)))
            })
            .collect()
    } else {
        Vec::new()
    };

    let rx = s.gateway.events_tx.subscribe();
    // Lifecycle hooks (search/skill/tool) share this stream so automation has
    // one subscription point; `topics=skill.*,tool.*` selects them.
    let hooks = BroadcastStream::new(crate::gateway::public_events::subscribe());
    let live_stream = BroadcastStream::new(rx)
        .merge(hooks)
        .filter_map(move |result| {
            let json_str = match result {
                Ok(s) => s,
                Err(_lagged_or_closed) => {
                    return Some(Ok(Event::default()
                        .event("lag")
                        .data(json!({"note": "event stream interrupted"}).to_string())));
                }
            };

            let parsed: Value = match serde_json::from_str(&json_str) {
                Ok(v) => v,
                Err(_) => {
                    if !topic_allowed(&topic_filter, "message") {
                        return None;
                    }
                    return Some(Ok(Event::default().event("message").data(json_str)));
                }
            };

            let event_type = parsed
                .get("event")
                .or_else(|| parsed.get("method"))
                .and_then(|v| v.as_str())
                .unwrap_or("message")
                .to_string();

            if !topic_allowed(&topic_filter, &event_type) {
                return None;
            }

            let id = parsed
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let seq = parsed
                .get("transition")
                .and_then(|t| t.get("seq"))
                .and_then(Value::as_u64)
                .or_else(|| id.as_deref().and_then(|s| s.parse::<u64>().ok()));

            let data = serde_json::to_string(&AdminSseEvent {
                event_type: event_type.clone(),
                topic: event_type.clone(),
                id: id.clone(),
                seq,
                replayed: None,
                data: parsed,
            })
            .unwrap_or(json_str);

            Some(Ok(Event::default()
                .event(event_type)
                .id(id.unwrap_or_default())
                .data(data)))
        });

    let combined = stream::iter(replayed).chain(live_stream);

    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}
