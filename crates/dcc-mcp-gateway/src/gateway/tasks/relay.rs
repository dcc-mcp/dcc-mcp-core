//! Relay discovery task and health-probe URL helpers.
//!
//! Kept in a sibling module so `tasks.rs` stays under the repository's
//! file-size gate.

use super::*;

pub(crate) fn healthz_url_from_mcp_url(mcp_url: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(mcp_url).ok()?;
    let path = url.path().trim_end_matches('/');
    let prefix = path.strip_suffix("/mcp").unwrap_or(path);
    url.set_path(&format!("{prefix}/v1/healthz"));
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

pub(crate) fn spawn_relay_discovery_task(
    relay_registry: Arc<
        parking_lot::RwLock<crate::gateway::relay_registration::RelayInstanceRegistry>,
    >,
    http_client: reqwest::Client,
    source: crate::gateway::RelaySourceConfig,
    probe_timeout: Duration,
    ttl: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let interval = source.poll_interval();
        tracing::info!(
            admin_url = %source.admin_url,
            public_base_url = %source.public_base_url,
            "Gateway: relay discovery source enabled"
        );
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(err) =
                poll_relay_source(&relay_registry, &http_client, &source, probe_timeout, ttl).await
            {
                tracing::warn!(
                    admin_url = %source.admin_url,
                    error = %err,
                    "Gateway: relay discovery poll failed"
                );
            }
        }
    })
}

pub(crate) async fn poll_relay_source(
    relay_registry: &Arc<
        parking_lot::RwLock<crate::gateway::relay_registration::RelayInstanceRegistry>,
    >,
    http_client: &reqwest::Client,
    source: &crate::gateway::RelaySourceConfig,
    probe_timeout: Duration,
    ttl: Duration,
) -> Result<(), String> {
    let tunnels_url = format!("{}/tunnels", source.admin_url.trim_end_matches('/'));
    let response = http_client
        .get(&tunnels_url)
        .timeout(probe_timeout)
        .send()
        .await
        .map_err(|err| format!("{tunnels_url}: transport error: {err}"))?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("{tunnels_url}: HTTP {status}: {body}"));
    }
    let summaries = response
        .json::<Vec<crate::gateway::relay_registration::RelayTunnelSummary>>()
        .await
        .map_err(|err| format!("{tunnels_url}: invalid JSON: {err}"))?;
    let source_key = source.source_key();
    let mut accepted_tunnels = std::collections::HashSet::new();
    let now = std::time::SystemTime::now();

    for summary in summaries {
        let tunnel_id = summary.tunnel_id.clone();
        let entry = match crate::gateway::relay_registration::entry_from_relay_tunnel(
            source, &summary, now,
        ) {
            Ok(entry) => entry,
            Err(err) => {
                tracing::debug!(
                    tunnel_id = %tunnel_id,
                    error = %err,
                    "Gateway: ignoring malformed relay tunnel row"
                );
                continue;
            }
        };
        let mcp_url = crate::gateway::http_registration::entry_mcp_url(&entry);
        if probe_relay_candidate(http_client, &mcp_url, probe_timeout).await {
            let instance_id = entry.instance_id;
            let dcc_type = entry.dcc_type.clone();
            accepted_tunnels.insert(tunnel_id.clone());
            relay_registry
                .write()
                .upsert(source_key.clone(), tunnel_id.clone(), entry, ttl, now);
            tracing::info!(
                %instance_id,
                %dcc_type,
                %tunnel_id,
                mcp_url = %mcp_url,
                "Gateway: relay tunnel accepted after health probe"
            );
        } else {
            tracing::debug!(
                %tunnel_id,
                mcp_url = %mcp_url,
                "Gateway: relay tunnel failed health probe"
            );
        }
    }

    let removed = relay_registry
        .write()
        .retain_source_tunnels(&source_key, &accepted_tunnels);
    if removed > 0 {
        tracing::info!(
            admin_url = %source.admin_url,
            removed,
            "Gateway: removed inactive relay tunnel(s)"
        );
    }
    Ok(())
}

async fn probe_relay_candidate(
    http_client: &reqwest::Client,
    mcp_url: &str,
    probe_timeout: Duration,
) -> bool {
    let Some(url) = healthz_url_from_mcp_url(mcp_url) else {
        return false;
    };
    http_client
        .get(url)
        .timeout(probe_timeout)
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}
