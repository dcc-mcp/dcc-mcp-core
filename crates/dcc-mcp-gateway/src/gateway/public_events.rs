//! Public gateway event API (`GET /v1/events`).
//!
//! Gateway lifecycle points (search, skill load/unload, tool call) publish
//! structured, text-free events here. Any program can subscribe over SSE to
//! build automation, dashboards or companion UIs without changing the gateway.
//!
//! Events carry codes and data only — never display text — so each consumer
//! renders them in its own language.
//!
//! Cost: a publish is a single atomic load when nobody is subscribed; the event
//! is only built and serialized when at least one subscriber is connected.

use std::convert::Infallible;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::Query;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast;

/// Event schema version for `/v1/events` payloads.
pub const EVENTS_SCHEMA_VERSION: u32 = 1;
const CHANNEL_CAPACITY: usize = 512;

fn hub() -> &'static broadcast::Sender<String> {
    static HUB: OnceLock<broadcast::Sender<String>> = OnceLock::new();
    HUB.get_or_init(|| broadcast::channel(CHANNEL_CAPACITY).0)
}

/// True when at least one `/v1/events` subscriber is connected.
#[inline]
pub fn has_subscribers() -> bool {
    hub().receiver_count() > 0
}

/// Publish an event. `build` runs only when someone is listening.
#[inline]
pub fn publish(name: &'static str, build: impl FnOnce(&mut Map<String, Value>)) {
    if !has_subscribers() {
        return;
    }
    let mut data = Map::new();
    build(&mut data);
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let envelope = json!({
        "schema": EVENTS_SCHEMA_VERSION,
        "event": name,
        "ts_ms": ts_ms,
        "data": Value::Object(data),
    });
    let _ = hub().send(envelope.to_string());
}

/// Insert `key` only when `value` is a non-empty string.
#[inline]
pub fn put_str(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
        map.insert(key.to_owned(), Value::String(v.to_owned()));
    }
}

/// `filter` query: comma-separated names or `prefix.*` patterns (default: all).
#[derive(Debug, Default, Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub filter: Option<String>,
}

fn parse_filter(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "*")
        .map(str::to_owned)
        .collect()
}

/// Whether event `name` matches any pattern (`skill.*`, `tool.failed`, ...).
pub fn matches_filter(patterns: &[String], name: &str) -> bool {
    patterns.is_empty()
        || patterns.iter().any(|p| match p.strip_suffix(".*") {
            Some(prefix) => name.starts_with(prefix) && name[prefix.len()..].starts_with('.'),
            None => p == name,
        })
}

fn event_name(payload: &str) -> Option<String> {
    serde_json::from_str::<Value>(payload)
        .ok()?
        .get("event")?
        .as_str()
        .map(str::to_owned)
}

/// `GET /v1/events?filter=skill.*,tool.*` — Server-Sent Events stream.
pub async fn handle_v1_events(
    Query(query): Query<EventsQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let patterns = parse_filter(query.filter.as_deref());
    let rx = hub().subscribe();
    let ready = Event::default()
        .event("ready")
        .data(json!({"schema": EVENTS_SCHEMA_VERSION, "filter": patterns}).to_string());
    let events = futures::stream::unfold((rx, patterns), |(mut rx, patterns)| async move {
        loop {
            match rx.recv().await {
                Ok(payload) => {
                    let Some(name) = event_name(&payload) else {
                        continue;
                    };
                    if matches_filter(&patterns, &name) {
                        let ev = Event::default().event(name).data(payload);
                        return Some((Ok(ev), (rx, patterns)));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    let ev = Event::default()
                        .event("lagged")
                        .data(json!({"skipped": skipped}).to_string());
                    return Some((Ok(ev), (rx, patterns)));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    let stream = futures::stream::once(async move { Ok(ready) }).chain(events);
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

// ── Typed publishers for gateway lifecycle points ────────────────────────────

pub fn search_started(session: Option<&str>, query: Option<&str>, dcc_type: Option<&str>) {
    publish("gateway.search.started", |d| {
        put_str(d, "session", session);
        put_str(d, "query", query);
        put_str(d, "dcc_type", dcc_type);
    });
}

pub fn search_finished(session: Option<&str>, ok: bool, dcc_type: Option<&str>) {
    publish("gateway.search.finished", |d| {
        put_str(d, "session", session);
        d.insert("ok".into(), Value::Bool(ok));
        put_str(d, "dcc_type", dcc_type);
    });
}

pub fn skill_loading(session: Option<&str>, skill: Option<&str>, dcc_type: Option<&str>) {
    publish("skill.loading", |d| {
        put_str(d, "session", session);
        put_str(d, "skill", skill);
        put_str(d, "dcc_type", dcc_type);
    });
}

pub fn skill_loaded(session: Option<&str>, skill: Option<&str>, ok: bool, dcc_type: Option<&str>) {
    publish(
        if ok {
            "skill.loaded"
        } else {
            "skill.load_failed"
        },
        |d| {
            put_str(d, "session", session);
            put_str(d, "skill", skill);
            put_str(d, "dcc_type", dcc_type);
        },
    );
}

pub fn skill_unloaded(
    session: Option<&str>,
    skill: Option<&str>,
    ok: bool,
    dcc_type: Option<&str>,
) {
    publish(
        if ok {
            "skill.unloaded"
        } else {
            "skill.unload_failed"
        },
        |d| {
            put_str(d, "session", session);
            put_str(d, "skill", skill);
            put_str(d, "dcc_type", dcc_type);
        },
    );
}

pub fn tool_dispatched(session: Option<&str>, tool: &str, dcc_type: Option<&str>) {
    publish("tool.dispatched", |d| {
        put_str(d, "session", session);
        put_str(d, "tool", Some(tool));
        put_str(d, "dcc_type", dcc_type);
    });
}

pub fn tool_finished(session: Option<&str>, tool: &str, ok: bool, dcc_type: Option<&str>) {
    publish(if ok { "tool.completed" } else { "tool.failed" }, |d| {
        put_str(d, "session", session);
        put_str(d, "tool", Some(tool));
        put_str(d, "dcc_type", dcc_type);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matching() {
        let p = parse_filter(Some("skill.*, tool.failed"));
        assert!(matches_filter(&p, "skill.loading"));
        assert!(matches_filter(&p, "tool.failed"));
        assert!(!matches_filter(&p, "tool.completed"));
        assert!(!matches_filter(&p, "skillset.x"));
        assert!(matches_filter(&parse_filter(None), "anything"));
        assert!(matches_filter(&parse_filter(Some("*")), "anything"));
    }

    #[tokio::test]
    async fn publish_is_skipped_without_subscribers_and_delivered_with_one() {
        let mut built = false;
        // Only meaningful when no other test in the process holds a receiver.
        if !has_subscribers() {
            publish("tool.completed", |_| built = true);
            assert!(!built, "event must not be built when nobody listens");
        }
        let mut rx = hub().subscribe();
        skill_loaded(Some("s1"), Some("maya-rigging"), true, Some("maya"));
        let msg = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let m = rx.recv().await.unwrap();
                if m.contains("maya-rigging") {
                    break m;
                }
            }
        })
        .await
        .unwrap();
        let v: Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(v["event"], "skill.loaded");
        assert_eq!(v["data"]["skill"], "maya-rigging");
        assert_eq!(v["schema"], EVENTS_SCHEMA_VERSION);
        assert!(
            !msg.contains("加载"),
            "events must not contain display text"
        );
    }
}
