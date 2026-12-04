//! Resource-subscription routing (#732).
//!
//! Layered on top of the existing [`SubscriberManager`]: the per-backend
//! SSE subscriber already receives every notification a backend emits, so
//! no new network plumbing is required. This module adds a routing table
//! keyed by `(backend_url, backend_uri)` → set of subscribing client
//! sessions + the prefixed URI each client originally subscribed with,
//! and a `dispatch_resource_updated` helper the delivery path calls when
//! a `notifications/resources/updated` frame arrives.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use super::types::ResourceSubscriberRoute;
use super::*;
use dcc_mcp_jsonrpc::format_sse_event;

#[derive(Debug, Default, Clone)]
pub(crate) struct ResourceSubAttemptState {
    pub(crate) confirmed: bool,
    pub(crate) inflight_tokens: HashSet<u64>,
}

impl SubscriberManager {
    /// Register a `(client_session, client_uri)` subscription for the
    /// `(backend_url, backend_uri)` resource. Idempotent.
    ///
    /// Marks the route as confirmed (backward-compatible helper for direct
    /// callers/tests). Returns `true` when a new route was inserted into
    /// `resource_subscriptions`, `false` when the same route already existed.
    pub fn bind_resource_subscription(
        &self,
        backend_url: &str,
        backend_uri: &str,
        client_session_id: &str,
        client_uri: &str,
    ) -> bool {
        let key = (backend_url.to_string(), backend_uri.to_string());
        let route = ResourceSubscriberRoute {
            client_session_id: client_session_id.to_string(),
            client_uri: client_uri.to_string(),
        };
        let mut key_entry = self
            .inner
            .resource_sub_states
            .entry(key.clone())
            .or_default();
        key_entry.entry(route.clone()).or_default().confirmed = true;
        let set = self.inner.resource_subscriptions.entry(key).or_default();
        set.insert(route)
    }

    /// Begin a tracked `resources/subscribe` attempt for `(client_session,
    /// client_uri)` on `(backend_url, backend_uri)`.
    ///
    /// Ensures the route is bound in `resource_subscriptions`, inserts a unique
    /// `u64` token into `inflight_tokens`, and preserves `confirmed` as `true`
    /// if the route was already confirmed (or `false` if new).
    pub fn begin_resource_subscribe_attempt(
        &self,
        backend_url: &str,
        backend_uri: &str,
        client_session_id: &str,
        client_uri: &str,
    ) -> u64 {
        let token = self
            .inner
            .next_resource_sub_token
            .fetch_add(1, Ordering::Relaxed);
        let key = (backend_url.to_string(), backend_uri.to_string());
        let route = ResourceSubscriberRoute {
            client_session_id: client_session_id.to_string(),
            client_uri: client_uri.to_string(),
        };
        let mut key_entry = self
            .inner
            .resource_sub_states
            .entry(key.clone())
            .or_default();
        let state = key_entry.entry(route.clone()).or_default();
        state.inflight_tokens.insert(token);
        let set = self.inner.resource_subscriptions.entry(key).or_default();
        set.insert(route);
        token
    }

    /// Mark an in-flight `resources/subscribe` attempt `token` as confirmed,
    /// ensuring the route remains bound even if other overlapping attempts are
    /// later cancelled or fail.
    pub fn confirm_resource_subscribe_attempt(
        &self,
        backend_url: &str,
        backend_uri: &str,
        client_session_id: &str,
        client_uri: &str,
        token: u64,
    ) {
        let key = (backend_url.to_string(), backend_uri.to_string());
        let route = ResourceSubscriberRoute {
            client_session_id: client_session_id.to_string(),
            client_uri: client_uri.to_string(),
        };
        let mut key_entry = self
            .inner
            .resource_sub_states
            .entry(key.clone())
            .or_default();
        let state = key_entry.entry(route.clone()).or_default();
        state.confirmed = true;
        state.inflight_tokens.remove(&token);
        let set = self.inner.resource_subscriptions.entry(key).or_default();
        set.insert(route);
    }

    /// Cancel/roll back an in-flight `resources/subscribe` attempt `token`.
    ///
    /// Removes `token` from `inflight_tokens` and unbinds the route ONLY IF
    /// `!confirmed && inflight_tokens.is_empty()`.
    pub fn cancel_resource_subscribe_attempt(
        &self,
        backend_url: &str,
        backend_uri: &str,
        client_session_id: &str,
        client_uri: &str,
        token: u64,
    ) {
        let key = (backend_url.to_string(), backend_uri.to_string());
        let route = ResourceSubscriberRoute {
            client_session_id: client_session_id.to_string(),
            client_uri: client_uri.to_string(),
        };
        let dashmap::mapref::entry::Entry::Occupied(mut key_entry) =
            self.inner.resource_sub_states.entry(key.clone())
        else {
            return;
        };
        let should_unbind = if let Some(state) = key_entry.get_mut().get_mut(&route) {
            state.inflight_tokens.remove(&token);
            !state.confirmed && state.inflight_tokens.is_empty()
        } else {
            false
        };
        if should_unbind {
            key_entry.get_mut().remove(&route);
            if let Some(set_ref) = self.inner.resource_subscriptions.get(&key) {
                set_ref.remove(&route);
                let empty = set_ref.is_empty();
                drop(set_ref);
                if empty {
                    self.inner.resource_subscriptions.remove(&key);
                }
            }
        }
        if key_entry.get().is_empty() {
            key_entry.remove();
        }
    }

    /// Remove a specific `(client_session, client_uri)` subscription for
    /// the `(backend_url, backend_uri)` resource. Returns `true` when
    /// the set is now empty so the caller can decide whether to forward
    /// a `resources/unsubscribe` to the backend.
    pub fn unbind_resource_subscription(
        &self,
        backend_url: &str,
        backend_uri: &str,
        client_session_id: &str,
        client_uri: &str,
    ) -> bool {
        let key = (backend_url.to_string(), backend_uri.to_string());
        let route = ResourceSubscriberRoute {
            client_session_id: client_session_id.to_string(),
            client_uri: client_uri.to_string(),
        };
        if let dashmap::mapref::entry::Entry::Occupied(mut key_entry) =
            self.inner.resource_sub_states.entry(key.clone())
        {
            key_entry.get_mut().remove(&route);
            let state_empty = key_entry.get().is_empty();
            let routes_empty = if let Some(set_ref) = self.inner.resource_subscriptions.get(&key) {
                set_ref.remove(&route);
                let empty = set_ref.is_empty();
                drop(set_ref);
                if empty {
                    self.inner.resource_subscriptions.remove(&key);
                }
                empty
            } else {
                false
            };
            if state_empty {
                key_entry.remove();
            }
            return routes_empty;
        }
        let Some(set_ref) = self.inner.resource_subscriptions.get(&key) else {
            return false;
        };
        set_ref.remove(&route);
        let empty = set_ref.is_empty();
        drop(set_ref);
        if empty {
            self.inner.resource_subscriptions.remove(&key);
        }
        empty
    }

    /// Forward a backend `notifications/resources/updated` to every
    /// subscribing client session, with the `params.uri` rewritten back
    /// to the gateway-prefixed form each client originally subscribed
    /// with.
    ///
    /// Returns `true` when at least one subscriber was matched (used by
    /// the delivery path to decide whether the event has already been
    /// consumed and should not be buffered).
    pub(super) fn dispatch_resource_updated(&self, value: &Value, backend_url: &str) -> bool {
        let Some(backend_uri) = value
            .get("params")
            .and_then(|p| p.get("uri"))
            .and_then(Value::as_str)
        else {
            return false;
        };
        let key = (backend_url.to_string(), backend_uri.to_string());
        let Some(set_ref) = self.inner.resource_subscriptions.get(&key) else {
            return false;
        };
        let routes: Vec<ResourceSubscriberRoute> = set_ref.iter().map(|e| e.clone()).collect();
        drop(set_ref);

        let mut dispatched_any = false;
        for route in routes {
            // Rewrite the URI so each subscriber sees the prefixed form
            // it originally requested — two clients may have subscribed
            // to the same backend resource through different encodings
            // and we must honour each one's wire contract.
            let mut outbound = value.clone();
            if let Some(params) = outbound.get_mut("params").and_then(Value::as_object_mut) {
                params.insert("uri".to_string(), Value::String(route.client_uri.clone()));
            }
            if let Some(sender) = self.inner.client_sinks.get(&route.client_session_id) {
                let event = format_sse_event(&outbound, None);
                let _ = sender.send(event);
                dispatched_any = true;
            } else {
                tracing::debug!(
                    session = %route.client_session_id,
                    backend = %backend_url,
                    uri = %backend_uri,
                    "gateway SSE: resources/updated subscriber has no live sink — dropping"
                );
            }
        }
        dispatched_any
    }

    /// Drop every subscription owned by `session_id`. Returns the set
    /// of `(backend_url, backend_uri)` pairs whose subscriber list
    /// became empty — callers use this to fire trailing
    /// `resources/unsubscribe` calls at the owning backends.
    pub fn forget_client_resource_subs(&self, session_id: &str) -> Vec<(String, String)> {
        let mut keys_set: HashSet<(String, String)> = self
            .inner
            .resource_sub_states
            .iter()
            .filter(|e| e.value().keys().any(|r| r.client_session_id == session_id))
            .map(|e| e.key().clone())
            .collect();
        for entry in self.inner.resource_subscriptions.iter() {
            if entry
                .value()
                .iter()
                .any(|r| r.client_session_id == session_id)
            {
                keys_set.insert(entry.key().clone());
            }
        }

        let mut emptied: Vec<(String, String)> = Vec::new();
        for key in keys_set {
            // Acquire `resource_sub_states` shard lock before `resource_subscriptions`.
            if let dashmap::mapref::entry::Entry::Occupied(mut state_entry) =
                self.inner.resource_sub_states.entry(key.clone())
            {
                state_entry
                    .get_mut()
                    .retain(|r, _| r.client_session_id != session_id);
                let state_empty = state_entry.get().is_empty();
                if let Some(set_ref) = self.inner.resource_subscriptions.get(&key) {
                    let to_remove: Vec<ResourceSubscriberRoute> = set_ref
                        .iter()
                        .filter(|r| r.client_session_id == session_id)
                        .map(|r| r.clone())
                        .collect();
                    for route in &to_remove {
                        set_ref.remove(route);
                    }
                    let routes_empty = set_ref.is_empty();
                    drop(set_ref);
                    if routes_empty && !to_remove.is_empty() {
                        self.inner.resource_subscriptions.remove(&key);
                        emptied.push(key.clone());
                    }
                }
                if state_empty {
                    state_entry.remove();
                }
            } else if let Some(set_ref) = self.inner.resource_subscriptions.get(&key) {
                let to_remove: Vec<ResourceSubscriberRoute> = set_ref
                    .iter()
                    .filter(|r| r.client_session_id == session_id)
                    .map(|r| r.clone())
                    .collect();
                for route in &to_remove {
                    set_ref.remove(route);
                }
                let routes_empty = set_ref.is_empty();
                drop(set_ref);
                if routes_empty && !to_remove.is_empty() {
                    self.inner.resource_subscriptions.remove(&key);
                    emptied.push(key);
                }
            }
        }
        emptied
    }
}
