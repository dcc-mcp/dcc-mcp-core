use super::*;
use crate::gateway::capability::{CapabilityRecord, InstanceFingerprint, tool_slug};
use crate::gateway::http_registration::SOURCE_HTTP;
use uuid::Uuid;

#[test]
fn unsafe_http_discovery_targets_are_rejected() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 8765);
    entry.metadata.insert(
        "dcc_mcp_registry_source".to_string(),
        SOURCE_HTTP.to_string(),
    );
    assert!(!safe_discovery_target(&entry));

    entry.host = "backend.example".to_string();
    entry.metadata.insert(
        "mcp_url".to_string(),
        "https://backend.example:8765/mcp?token=secret".to_string(),
    );
    assert!(!safe_discovery_target(&entry));
}

#[test]
fn mapped_private_ipv6_discovery_target_is_rejected() {
    let mut entry = ServiceEntry::new("maya", "::ffff:127.0.0.1", 8765);
    entry.metadata.insert(
        "dcc_mcp_registry_source".to_string(),
        SOURCE_HTTP.to_string(),
    );
    entry.metadata.insert(
        "mcp_url".to_string(),
        "https://[::ffff:127.0.0.1]:8765/mcp".to_string(),
    );
    assert!(!safe_discovery_target(&entry));
    let error = ensure_safe_backend_target(&entry).expect_err("unsafe target must fail closed");
    assert_eq!(error.kind, "unsafe-backend-target");
}

#[test]
fn trusted_sidecar_accepts_same_host_discovery_on_a_dedicated_port() {
    let mut entry = ServiceEntry::new("maya", "127.0.0.1", 8765);
    entry.metadata.insert(
        "mcp_url".to_string(),
        "http://127.0.0.1:8765/mcp".to_string(),
    );
    entry.metadata.insert(
        "discovery_mcp_url".to_string(),
        "http://127.0.0.1:9876/mcp".to_string(),
    );

    assert!(safe_discovery_target(&entry));
}

#[test]
fn special_use_public_looking_ipv4_ranges_are_rejected() {
    for host in [
        "100.64.0.1",   // CGNAT
        "192.0.2.1",    // TEST-NET-1
        "198.51.100.1", // TEST-NET-2
        "203.0.113.1",  // TEST-NET-3
        "224.0.0.1",    // multicast
        "240.0.0.1",    // reserved
    ] {
        let mut entry = ServiceEntry::new("maya", host, 8765);
        entry.metadata.insert(
            "dcc_mcp_registry_source".to_string(),
            SOURCE_HTTP.to_string(),
        );
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("https://{host}:8765/mcp"));
        assert!(!safe_discovery_target(&entry), "{host} must be rejected");
    }
}

#[test]
fn public_and_non_global_ipv6_discovery_targets_are_classified() {
    let public = "2606:4700:4700::1111";
    let mut entry = ServiceEntry::new("maya", public, 8765);
    entry.metadata.insert(
        "dcc_mcp_registry_source".to_string(),
        SOURCE_HTTP.to_string(),
    );
    entry.metadata.insert(
        "mcp_url".to_string(),
        format!("https://[{public}]:8765/mcp"),
    );
    assert!(safe_discovery_target(&entry));

    for host in ["64:ff9b::808:808", "64:ff9b::101:101"] {
        entry.host = host.to_string();
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("https://[{host}]:8765/mcp"));
        assert!(safe_discovery_target(&entry), "{host} must remain public");
    }

    for host in [
        "::",
        "::1",
        "fe80::1",
        "fc00::1",
        "ff02::1",
        "fec0::1",
        "64:ff9b:1::1",
        "64:ff9b::7f00:1",
        "64:ff9b::c0a8:101",
        "100::1",
        "2001:20::1",
        "100:0:0:1::1",
        "5f00::1",
    ] {
        entry.host = host.to_string();
        entry
            .metadata
            .insert("mcp_url".to_string(), format!("https://[{host}]:8765/mcp"));
        assert!(!safe_discovery_target(&entry), "{host} must be rejected");
    }
}

fn push(index: &CapabilityIndex, dcc: &str, iid: Uuid, backend_tool: &str, loaded: bool) {
    let rec = CapabilityRecord::new(
        tool_slug(dcc, &iid, backend_tool),
        backend_tool.to_string(),
        backend_tool.to_string(),
        None,
        "",
        Vec::new(),
        dcc.to_string(),
        iid,
        false, // has_schema
        loaded,
        None,
    );
    index.upsert_instance(iid, vec![rec], InstanceFingerprint(1));
}

/// Build a record directly so tests can set `skill_name`.
fn make_record(
    dcc: &str,
    iid: Uuid,
    backend_tool: &str,
    skill_name: Option<&str>,
) -> CapabilityRecord {
    CapabilityRecord::new(
        tool_slug(dcc, &iid, backend_tool),
        backend_tool.to_string(),
        backend_tool.to_string(),
        skill_name.map(str::to_string),
        "",
        Vec::new(),
        dcc.to_string(),
        iid,
        false, // has_schema
        true,  // loaded
        None,
    )
}

#[test]
fn describe_returns_record_for_known_slug() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::from_u128(0xabcd);
    push(&idx, "maya", iid, "create_sphere", true);
    let slug = tool_slug("maya", &iid, "create_sphere");
    let rec =
        describe_service(&idx, &slug, &GatewayPolicy::default()).expect("slug should resolve");
    assert_eq!(rec.backend_tool, "create_sphere");
    assert_eq!(rec.dcc_type, "maya");
}

#[test]
fn describe_accepts_full_uuid_slug() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "create_sphere", true);
    let slug = format!("maya.{iid}.create_sphere");

    let rec = describe_service(&idx, &slug, &GatewayPolicy::default())
        .expect("full UUID slug should resolve");

    assert_eq!(rec.instance_id, iid);
    assert_eq!(rec.backend_tool, "create_sphere");
}

#[test]
fn describe_rejects_malformed_slug() {
    let idx = CapabilityIndex::new();
    let err = describe_service(&idx, "not-a-slug", &GatewayPolicy::default()).unwrap_err();
    assert_eq!(err.kind, "unknown-slug");
    // The malformed-slug error points at the expected shape so
    // the agent can fix its input instead of retrying blind.
    assert!(err.message.contains("<dcc>.<instance-id-prefix>.<tool>"));
}

#[test]
fn describe_keeps_never_registered_for_an_unindexed_instance() {
    // The index has never seen this instance at all, so the lifecycle
    // claim is accurate: there is no instance to route to.
    let idx = CapabilityIndex::new();
    let err = describe_service(
        &idx,
        "maya.abcdef01.create_sphere",
        &GatewayPolicy::default(),
    )
    .unwrap_err();
    assert_eq!(err.kind, "instance-offline");
    assert_eq!(err.previous_status.as_deref(), Some("never-registered"));
    assert_eq!(err.retryable, Some(false));
    assert_eq!(
        err.recommended_next_action.as_deref(),
        Some("Run search and use a returned tool slug.")
    );
    assert!(err.candidates.is_empty());
}

#[test]
fn describe_reports_unknown_slug_for_indexed_instance_missing_tool() {
    // The instance is registered and carries indexed capabilities, so
    // a missing tool is a capability-lookup miss and MUST NOT be
    // reported as `instance-offline` / `never-registered`. `save_scene`
    // deliberately has no `<skill>__<tool>` alias on this instance, so
    // the alias bridge has nothing to resolve either.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let err =
        describe_service(&idx, "maya.abcdef01.save_scene", &GatewayPolicy::default()).unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert_eq!(err.previous_status, None);
    assert_eq!(err.retryable, Some(false));
}

#[test]
fn unknown_slug_without_a_matching_alias_offers_no_candidate() {
    // `list_objects_bulk` is not the bare form of `list_objects`, so
    // there is no alias to bridge and nothing to suggest. The empty
    // list is the honest answer; the alias-is-surfaced case is pinned
    // by `unknown_slug_on_an_unloaded_alias_says_load_skill_not_call`
    // and `loaded_alias_is_dispatched_rather_than_advised`.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects_bulk",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    let slugs: Vec<&str> = err
        .candidates
        .iter()
        .map(|record| record.tool_slug.as_str())
        .collect();
    assert_eq!(
        slugs,
        Vec::<&str>::new(),
        "`list_objects_bulk` is not an alias of `list_objects`"
    );
}

#[test]
fn unknown_slug_next_action_does_not_just_repeat_search() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let err =
        describe_service(&idx, "maya.abcdef01.save_scene", &GatewayPolicy::default()).unwrap_err();
    let action = err.recommended_next_action.as_deref().unwrap_or_default();

    assert!(
        !action.starts_with("Run search"),
        "next action must not just repeat the search the caller already did"
    );
}

#[test]
fn unknown_slug_without_alias_suggests_loading_the_owning_skill() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "project_save", true);

    let err = describe_service(
        &idx,
        "maya.abcdef01.create_locator",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert!(err.candidates.is_empty());
    let action = err.recommended_next_action.as_deref().unwrap_or_default();
    assert!(
        action.to_ascii_lowercase().contains("load"),
        "next action must tell the caller how to make the tool dispatchable; got {action:?}"
    );
}

#[test]
fn unknown_slug_on_an_unloaded_alias_says_load_skill_not_call() {
    // The corrected root cause: the record IS in the index, under the
    // skill-qualified name, but the owning skill is not active. The
    // alias must be offered, yet the next step has to be `load_skill`
    // — pointing the caller at a direct call would just move this 404
    // into a runtime failure.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut unloaded = make_record(
        "maya",
        iid,
        "maya_primitives__create_locator",
        Some("maya-primitives"),
    );
    unloaded.loaded = false;
    idx.upsert_instance(iid, vec![unloaded], InstanceFingerprint(3));

    let err = describe_service(
        &idx,
        "maya.abcdef01.create_locator",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert_eq!(
        err.candidates
            .first()
            .map(|record| record.tool_slug.as_str()),
        Some("maya.abcdef01.maya_primitives__create_locator"),
        "the indexed alias must still be surfaced"
    );
    let action = err.recommended_next_action.as_deref().unwrap_or_default();
    assert!(
        action.contains("load_skill"),
        "an inactive alias must route the caller through load_skill; got {action:?}"
    );
    assert!(
        action.contains("maya-primitives"),
        "the next step must name the skill to load; got {action:?}"
    );
}

#[test]
fn unknown_slug_candidates_are_filtered_by_the_describe_policy() {
    // The error body is readable without ever dispatching the
    // capability, so a hidden capability must not be named in it. A
    // caller guessing the bare slug would otherwise recover the
    // metadata an allowlist deliberately withholds.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut hidden = make_record(
        "maya",
        iid,
        "maya_primitives__create_locator",
        Some("maya-primitives"),
    );
    hidden.loaded = false;
    let mut visible = make_record(
        "houdini",
        iid,
        "houdini_geo__create_locator",
        Some("houdini-geo"),
    );
    visible.loaded = false;
    let mut records = vec![hidden, visible];
    records.sort_by(|a, b| a.tool_slug.cmp(&b.tool_slug));
    idx.upsert_instance(iid, records, InstanceFingerprint(3));

    // Allow only the houdini skill. Both records alias the same bare
    // name, so without the policy gate the maya row would be serialized
    // into `candidates` (and named by `recommended_next_action`).
    let policy = GatewayPolicy {
        allowed_skill_names: vec!["houdini-geo".to_string()],
        ..GatewayPolicy::default()
    };

    let err = describe_service(&idx, "maya.abcdef01.create_locator", &policy).unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    let slugs: Vec<&str> = err
        .candidates
        .iter()
        .map(|record| record.tool_slug.as_str())
        .collect();
    assert!(
        !slugs
            .iter()
            .any(|slug| slug.contains("maya-primitives") || slug.contains("maya_primitives")),
        "a capability the policy refuses to describe must not appear in candidates; got {slugs:?}"
    );
    let action = err.recommended_next_action.as_deref().unwrap_or_default();
    assert!(
        !action.contains("maya-primitives"),
        "the next action must not name a skill the policy rejected; got {action:?}"
    );
}

#[test]
fn unknown_slug_candidates_are_filtered_by_tool_slug_prefixes() {
    // Same gate exercised through the tool-slug allowlist, so the
    // regression cannot pass by only honouring skill names.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut hidden = make_record(
        "maya",
        iid,
        "maya_primitives__create_locator",
        Some("maya-primitives"),
    );
    hidden.loaded = false;
    idx.upsert_instance(iid, vec![hidden], InstanceFingerprint(3));

    let policy = GatewayPolicy {
        allowed_tool_slug_prefixes: vec!["houdini.".to_string()],
        ..GatewayPolicy::default()
    };

    let err = describe_service(&idx, "maya.abcdef01.create_locator", &policy).unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert!(
        err.candidates.is_empty(),
        "the only alias is denied by the prefix allowlist, so no candidate may be offered; got {:?}",
        err.candidates
            .iter()
            .map(|r| r.tool_slug.as_str())
            .collect::<Vec<_>>()
    );
    let action = err.recommended_next_action.as_deref().unwrap_or_default();
    assert!(
        !action.contains("maya_primitives__create_locator"),
        "the next action must not name a denied tool slug; got {action:?}"
    );
}

#[test]
fn loaded_alias_is_dispatched_rather_than_advised() {
    // With the bridge in place a unique callable alias no longer
    // produces an error at all, so there is no advice to give: the
    // call just goes to the qualified record.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    idx.upsert_instance(
        iid,
        vec![make_record(
            "maya",
            iid,
            "maya_scene__list_objects",
            Some("maya-scene"),
        )],
        InstanceFingerprint(4),
    );

    let record = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .expect("a unique callable alias must dispatch directly");

    assert_eq!(record.callable_id, "maya_scene__list_objects");
}

#[test]
fn alias_bridge_reports_ambiguous_when_several_skills_claim_the_bare_name() {
    // Three skills each publish `<skill>__list_objects`, so the bare
    // name is genuinely ambiguous. Silently picking one would route the
    // caller to an arbitrary skill.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let skills = ["maya_scene", "maya_rig", "maya_anim"];
    let records: Vec<CapabilityRecord> = skills
        .iter()
        .map(|skill| make_record("maya", iid, &format!("{skill}__list_objects"), Some(skill)))
        .collect();
    idx.upsert_instance(iid, records, InstanceFingerprint(7));

    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(
        err.kind, "ambiguous",
        "several aliases must not be collapsed into one silent choice"
    );
    assert_eq!(
        err.candidates.len(),
        skills.len(),
        "every competing alias must be surfaced so the caller can pick"
    );
}

#[test]
fn ambiguous_candidates_are_filtered_by_the_describe_policy() {
    // Three skills claim the bare name, so the miss is ambiguous —
    // the one path that serializes up to MAX_ALIAS_CANDIDATES full
    // records. The same "guess a bare slug" probe must not recover a
    // hidden capability here either, or the gate on the single-candidate
    // unknown-slug path would be trivially bypassable.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let skills = ["maya_scene", "maya_rig", "maya_anim"];
    let records: Vec<CapabilityRecord> = skills
        .iter()
        .map(|skill| make_record("maya", iid, &format!("{skill}__list_objects"), Some(skill)))
        .collect();
    idx.upsert_instance(iid, records, InstanceFingerprint(7));

    // Allow one of the three. The other two must not be named.
    let policy = GatewayPolicy {
        allowed_skill_names: vec!["maya_rig".to_string()],
        ..GatewayPolicy::default()
    };

    let err = describe_service(&idx, "maya.abcdef01.list_objects", &policy).unwrap_err();

    assert_eq!(
        err.kind, "ambiguous",
        "policy filtering must not change the classification of the miss"
    );
    let slugs: Vec<&str> = err
        .candidates
        .iter()
        .map(|record| record.tool_slug.as_str())
        .collect();
    assert_eq!(
        slugs,
        vec!["maya.abcdef01.maya_rig__list_objects"],
        "only the allowed alias may be serialized into the error body; got {slugs:?}"
    );
    // The count keeps reporting every real match: the filter governs
    // what may be named, not how many records matched.
    assert!(
        err.message.contains("matches 3 capability records"),
        "the message must still report all 3 matches; got {:?}",
        err.message,
    );
}

#[test]
fn ambiguous_candidates_are_filtered_even_when_all_matches_are_denied() {
    // Every competing alias denied: the ambiguity is real, so the
    // error stays `ambiguous` with a true count, but the body carries
    // no capability metadata at all.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let skills = ["maya_scene", "maya_rig", "maya_anim"];
    let records: Vec<CapabilityRecord> = skills
        .iter()
        .map(|skill| make_record("maya", iid, &format!("{skill}__list_objects"), Some(skill)))
        .collect();
    idx.upsert_instance(iid, records, InstanceFingerprint(7));

    let policy = GatewayPolicy {
        allowed_tool_slug_prefixes: vec!["houdini.".to_string()],
        ..GatewayPolicy::default()
    };

    let err = describe_service(&idx, "maya.abcdef01.list_objects", &policy).unwrap_err();

    assert_eq!(err.kind, "ambiguous");
    assert!(
        err.candidates.is_empty(),
        "no denied alias may be serialized into the error body; got {:?}",
        err.candidates
            .iter()
            .map(|r| r.tool_slug.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        err.message.contains("matches 3 capability records"),
        "the count is a routing fact and must survive the filter; got {:?}",
        err.message,
    );
}

#[test]
fn alias_candidates_are_bounded() {
    // Bound applies to the suggestion list on a miss, where the call
    // cannot be completed and the list is advisory.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut records = Vec::new();
    for skill in [
        "maya_scene",
        "maya_rig",
        "maya_anim",
        "maya_render",
        "maya_model",
        "maya_fx",
    ] {
        records.push(make_record(
            "maya",
            iid,
            &format!("{skill}__list_objects"),
            Some(skill),
        ));
    }
    idx.upsert_instance(iid, records, InstanceFingerprint(7));

    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(
        err.candidates.len(),
        MAX_ALIAS_CANDIDATES,
        "a miss must not dump the whole instance slice into the error"
    );
    assert!(
        err.message.contains("matches 6 capability records"),
        "the count must report the true number of matches, not the capped \
         candidate count; got {:?}",
        err.message,
    );
}

#[test]
fn ambiguous_count_reports_every_match_not_just_the_capped_candidates() {
    // Regression guard: the count used to be read after `truncate`, so
    // six matches were reported as five and the dropped row vanished
    // without a trace.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let skills = [
        "maya_scene",
        "maya_rig",
        "maya_anim",
        "maya_render",
        "maya_model",
        "maya_fx",
    ];
    idx.upsert_instance(
        iid,
        (0..skills.len())
            .map(|n| {
                make_record(
                    "maya",
                    iid,
                    &format!("{}__list_objects", skills[n]),
                    Some(skills[n]),
                )
            })
            .collect(),
        InstanceFingerprint(11),
    );

    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "ambiguous");
    assert_eq!(err.candidates.len(), MAX_ALIAS_CANDIDATES);
    assert!(
        err.message.contains("matches 6 capability records"),
        "the envelope is capped at {} candidates but the message must still \
         report all 6 matches; got {:?}",
        MAX_ALIAS_CANDIDATES,
        err.message,
    );
}

#[test]
fn alias_bridge_ignores_short_callable_ids_in_both_directions() {
    // The length guard is symmetric: a two-character `callable_id` is no
    // more a real qualification than a two-character slug tail, so neither
    // direction may bridge it.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "ab", true);

    let err = describe_service(
        &idx,
        "maya.abcdef01.maya_scene__ab",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(
        err.kind, "unknown-slug",
        "a two-character callable_id must not be reachable through a \
         qualified slug"
    );
}

#[test]
fn unknown_slug_still_triggers_index_refresh_before_the_retry() {
    // Reclassifying the error must not lose the refresh-and-retry
    // semantics in `call_error_needs_refresh`. `save_scene` has no
    // alias here, so this exercises the miss path rather than the
    // bridge.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let err =
        describe_service(&idx, "maya.abcdef01.save_scene", &GatewayPolicy::default()).unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert!(
        super::super::tools::call_error_needs_refresh(&err),
        "unknown-slug must keep the refresh-and-retry path alive"
    );
}

// ── D1: bare <-> skill-qualified alias bridge ────────────────────────

/// The falsifiable version of the A/B determination experiment.
///
/// Pins the exact input the root-cause analysis claims: the gateway
/// index holds **only** the skill-qualified name (it is built from the
/// backend's `/v1/search` skill catalog), while the CLI inventory
/// carries the **bare** name (it reads the backend's raw
/// `tools/list`). Under that input the bare slug must dispatch.
///
/// If live evidence ever showed the gateway index carrying bare names
/// instead, the bridge would be unnecessary — and this test, which
/// asserts the bare form does NOT match exactly but DOES match by
/// alias, would fail first.
#[test]
fn falsifiable_gateway_index_holds_only_qualified_names_yet_bare_slug_dispatches() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    // Gateway side: what `/v1/search` (skill catalog) put in the index.
    // Both records go in through a single `upsert_instance` — the slice
    // is replaced wholesale, so two separate pushes would leave only
    // the second record behind.
    idx.upsert_instance(
        iid,
        vec![
            make_record("maya", iid, "maya_scene__list_objects", Some("maya-scene")),
            make_record(
                "maya",
                iid,
                "maya_primitives__create_locator",
                Some("maya-primitives"),
            ),
        ],
        InstanceFingerprint(2),
    );

    // CLI side: the bare names read from raw `tools/list`.
    for bare in ["list_objects", "create_locator"] {
        let slug = format!("maya.abcdef01.{bare}");

        // Precondition: the bare name is genuinely absent from the
        // index, so a hit can only come from the bridge.
        assert!(
            !idx.snapshot().records.iter().any(|r| r.callable_id == bare),
            "test premise broken: {bare} is indexed under its bare name"
        );

        let record = describe_service(&idx, &slug, &GatewayPolicy::default())
            .unwrap_or_else(|e| panic!("bare slug {slug} must dispatch; got {e:?}"));

        assert!(
            record.callable_id.ends_with(bare),
            "resolved record must be the qualified form of {bare}; got {:?}",
            record.callable_id
        );
        assert_eq!(record.instance_id, iid);
    }
}

#[test]
fn alias_bridge_resolves_bare_name_to_the_qualified_record() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let record = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .expect("a unique qualified alias must make the bare name dispatchable");

    assert_eq!(record.callable_id, "maya_scene__list_objects");
    assert_eq!(record.tool_slug, "maya.abcdef01.maya_scene__list_objects");
}

#[test]
fn alias_bridge_also_resolves_a_qualified_name_to_bare_record() {
    // Symmetric: an index holding the bare name must answer the
    // qualified form too, so the bridge works whichever side the
    // caller's inventory came from.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "list_objects", true);

    let record = describe_service(
        &idx,
        "maya.abcdef01.maya_scene__list_objects",
        &GatewayPolicy::default(),
    )
    .expect("the qualified form must reach the bare record");

    assert_eq!(record.callable_id, "list_objects");
}

#[test]
fn exact_match_always_wins_over_the_alias_bridge() {
    // If both forms are indexed, the exact hit must be returned — the
    // bridge must never silently redirect a slug that already resolves.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut records = vec![
        make_record("maya", iid, "list_objects", Some("maya-core")),
        make_record("maya", iid, "maya_scene__list_objects", Some("maya-scene")),
    ];
    records.sort_by(|a, b| a.tool_slug.cmp(&b.tool_slug));
    idx.upsert_instance(iid, records, InstanceFingerprint(9));

    let record = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .expect("the exact record must resolve");

    assert_eq!(
        record.callable_id, "list_objects",
        "an exact hit must not be replaced by an aliased one"
    );
}

#[test]
fn alias_bridge_never_crosses_instances() {
    // Aliasing is scoped to the instance in the slug; another instance
    // publishing the same qualified name must not capture the call.
    let idx = CapabilityIndex::new();
    let target = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let other = Uuid::parse_str("1111111123456789abcdef0123456789").unwrap();
    idx.upsert_instance(
        other,
        vec![make_record(
            "maya",
            other,
            "maya_scene__list_objects",
            Some("maya-scene"),
        )],
        InstanceFingerprint(11),
    );
    idx.upsert_instance(
        target,
        vec![make_record("maya", target, "project_save", None)],
        InstanceFingerprint(12),
    );

    // `target` is indexed but has no alias, so the bridge must not
    // borrow `other`'s record.
    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
    assert!(
        err.candidates.is_empty(),
        "the alias must not be sourced from a different instance"
    );
}

#[test]
fn alias_bridge_ignores_very_short_names() {
    // Below `MIN_ALIAS_TAIL_LEN` a `__`-suffix match is coincidence,
    // not a qualification, so the bridge must stay out of it.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__ls", true);

    let err = describe_service(&idx, "maya.abcdef01.ls", &GatewayPolicy::default()).unwrap_err();

    assert_eq!(err.kind, "unknown-slug");
}

#[test]
fn alias_bridge_does_not_apply_to_unindexed_instances() {
    // With nothing indexed for the instance there is no bridge to run,
    // and the lifecycle claim stays correct.
    let idx = CapabilityIndex::new();
    let err = describe_service(
        &idx,
        "maya.abcdef01.list_objects",
        &GatewayPolicy::default(),
    )
    .unwrap_err();

    assert_eq!(err.kind, "instance-offline");
    assert_eq!(err.previous_status.as_deref(), Some("never-registered"));
}

#[test]
fn describe_preserves_exited_houdini_instance_provenance() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("04fccb1762e24e7d88f0000000005ad0").unwrap();
    push(&idx, "houdini", iid, "get_render_job", true);
    idx.remove_instance_with_status(iid, "exited");

    let err = describe_service(
        &idx,
        "houdini.04fccb17.get_render_job",
        &GatewayPolicy::default(),
    )
    .expect_err("instance exited");

    assert_eq!(err.kind, "instance-offline");
    assert_eq!(err.previous_status.as_deref(), Some("exited"));
    assert_eq!(
        err.previous_instance_id.as_deref(),
        Some(iid.to_string().as_str())
    );
    assert_eq!(err.retryable, Some(false));
}

#[test]
fn search_service_uses_the_same_ranking_as_the_raw_helper() {
    // The REST / MCP surfaces MUST route through `search_service`;
    // this test pins that route by calling both paths and
    // checking the outputs are byte-identical.
    let idx = CapabilityIndex::new();
    let iid = Uuid::from_u128(1);
    push(&idx, "maya", iid, "create_sphere", true);
    push(&idx, "maya", iid, "open_scene", true);

    let q = SearchQuery {
        query: "sphere".into(),
        ..Default::default()
    };
    let via_service = search_service(&idx, &q);
    let via_raw = {
        let snap = idx.snapshot();
        search(&snap, &q)
    };
    let service_slugs: Vec<&str> = via_service
        .iter()
        .map(|h| h.record.tool_slug.as_str())
        .collect();
    let raw_slugs: Vec<&str> = via_raw
        .iter()
        .map(|h| h.record.tool_slug.as_str())
        .collect();
    assert_eq!(service_slugs, raw_slugs);
}

#[test]
fn search_with_generation_preserves_hits_and_generation() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::from_u128(1);
    push(&idx, "maya", iid, "create_sphere", true);
    let query = SearchQuery {
        query: "sphere".into(),
        ..Default::default()
    };

    let (hits, generation) =
        search_service_hits_for_policy_with_generation(&idx, &query, &GatewayPolicy::default());

    assert_eq!(generation, idx.generation());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].record.backend_tool, "create_sphere");
}

#[test]
fn search_service_rows_adds_executable_load_skill_next_step() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let rec = CapabilityRecord::new(
        tool_slug("maya", &iid, "maya_primitives__create_sphere"),
        "maya_primitives__create_sphere".to_string(),
        "maya_primitives__create_sphere".to_string(),
        Some("maya-primitives".to_string()),
        "Create a sphere",
        Vec::new(),
        "maya".to_string(),
        iid,
        true,
        false,
        None,
    )
    .with_available_groups(vec![crate::gateway::capability::CapabilityGroupInfo {
        name: "core".to_string(),
        description: "Default modeling primitives".to_string(),
        tools: vec!["create_sphere".to_string()],
        default_active: true,
        active: Some(false),
    }]);
    idx.upsert_instance(iid, vec![rec], InstanceFingerprint(1));

    let rows = search_service_rows(
        &idx,
        &SearchQuery {
            query: "sphere".into(),
            loaded_only: Some(false),
            ..Default::default()
        },
    );

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["load_state"], "unloaded");
    assert_eq!(rows[0]["available_groups"][0]["name"], "core");
    assert_eq!(rows[0]["next_step"]["action"], "load_skill");
    assert_eq!(
        rows[0]["next_step"]["arguments"]["skill_name"],
        "maya-primitives"
    );
    assert_eq!(rows[0]["next_step"]["mcp"]["tool"], "load_skill");
    assert_eq!(rows[0]["next_step"]["arguments"]["dcc"], "maya");
    assert_eq!(
        rows[0]["next_step"]["arguments"]["instance_id"],
        iid.to_string()
    );
    assert_eq!(
        rows[0]["next_step"]["arguments"]["target_tool_slug"],
        tool_slug("maya", &iid, "maya_primitives__create_sphere")
    );
    assert_eq!(rows[0]["next_step"]["rest"]["path"], "/v1/load_skill");
    assert_eq!(
        rows[0]["next_step"]["rest"]["body"]["instance_id"],
        iid.to_string()
    );
}

#[test]
fn search_service_rows_carry_load_state_for_two_dcc_families() {
    let idx = CapabilityIndex::new();
    let maya = Uuid::from_u128(1);
    let photoshop = Uuid::from_u128(2);
    push(&idx, "maya", maya, "maya_workflow__cube", false);
    push(
        &idx,
        "photoshop",
        photoshop,
        "photoshop_workflow__select",
        true,
    );

    let rows = search_service_rows(
        &idx,
        &SearchQuery {
            query: "workflow".to_string(),
            loaded_only: Some(false),
            ..Default::default()
        },
    );

    let states: std::collections::HashMap<_, _> = rows
        .iter()
        .filter_map(|row| {
            Some((
                row.get("dcc_type")?.as_str()?.to_string(),
                row.get("load_state")?.as_str()?.to_string(),
            ))
        })
        .collect();
    assert_eq!(states.get("maya").map(String::as_str), Some("unloaded"));
    assert_eq!(states.get("photoshop").map(String::as_str), Some("loaded"));
}

#[test]
fn envelope_classifies_a_live_instance_tool_miss_as_unknown_slug() {
    // End-to-end shape of the reported failure: a live instance with
    // indexed capabilities, addressed with a slug the index does not
    // carry and that has no alias to bridge to. The error must
    // classify as `unknown-slug` and keep the 404 status the REST
    // contract already promises.
    let idx = CapabilityIndex::new();
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    push(&idx, "maya", iid, "maya_scene__list_objects", true);

    let err =
        describe_service(&idx, "maya.abcdef01.save_scene", &GatewayPolicy::default()).unwrap_err();
    let envelope = service_error_to_json(&err);

    assert_eq!(envelope["error"]["kind"], "unknown-slug");
    assert_eq!(envelope["error"]["retryable"], false);
    assert_eq!(envelope["error"]["previous_status"], Value::Null);
}

#[test]
fn service_error_to_json_preserves_shape() {
    // The REST + MCP wrappers both serialise ServiceError through
    // this helper; the wire shape must stay stable so clients can
    // branch on `error.kind` without fuzzy matching.
    let err = ServiceError::new("unknown-slug", "x").with_candidates(Vec::new());
    let j = service_error_to_json(&err);
    assert_eq!(j["error"]["kind"], "unknown-slug");
    assert_eq!(j["error"]["message"], "x");
    assert_eq!(j["error"]["candidates"].as_array().unwrap().len(), 0);
}

#[test]
fn call_result_meta_includes_display_id() {
    let mut entry =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 8765);
    entry.instance_id = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    entry.version = Some("2026".to_string());
    let mut result = json!({"slug": "maya.test.tool", "output": {"ok": true}});

    inject_call_instance_meta(&mut result, &entry);

    assert_eq!(result["_meta"]["dcc"]["dcc_type"], "maya");
    assert_eq!(
        result["_meta"]["dcc"]["instance_id"],
        "abcdef01-2345-6789-abcd-ef0123456789"
    );
    assert_eq!(result["_meta"]["dcc"]["instance_short"], "abcdef01");
    assert_eq!(result["_meta"]["dcc"]["display_id"], "maya@2026-abcdef01");
}

#[test]
fn forwarded_meta_includes_canonical_agent_context() {
    let merged = meta_with_agent_context(
        Some(json!({"search_id": "search-1"})),
        Some(&AgentContext {
            actor_id: Some("artist-1".to_string()),
            client_platform: Some("cursor".to_string()),
            source_ip: Some("192.0.2.44".to_string()),
            forwarded_for: vec!["198.51.100.7".to_string()],
            ..AgentContext::default()
        }),
    )
    .expect("merged meta");

    assert_eq!(merged["search_id"], "search-1");
    assert_eq!(merged["agent_context"]["actor_id"], "artist-1");
    assert_eq!(merged["agent_context"]["client_platform"], "cursor");
    assert_eq!(merged["agent_context"]["source_ip"], "192.0.2.44");
    assert_eq!(
        merged["agent_context"]["forwarded_for"],
        json!(["198.51.100.7"])
    );
}

#[test]
fn backend_error_attachment_includes_readiness() {
    let mut entry =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 8765);
    entry.display_name = Some("Maya-Rig".into());
    let diag = crate::gateway::instance_diagnostics::InstanceDiagnostics {
        readiness: Some(dcc_mcp_skill_rest::ReadinessReport {
            process: true,
            dcc: true,
            skill_catalog: true,
            dispatcher: false,
            host_execution_bridge: false,
            main_thread_executor: false,
        }),
        ..Default::default()
    };
    let backend = crate::gateway::instance_diagnostics::backend_error_attachment(
        &entry,
        "http://127.0.0.1:9765/mcp",
        Some(&diag),
        None,
    );
    assert_eq!(backend["dcc_type"], "maya");
    assert_eq!(backend["gateway_mcp_url"], "http://127.0.0.1:9765/mcp");
    assert!(
        !backend["diagnostics"]["readiness"]["dispatcher"]
            .as_bool()
            .unwrap()
    );
}

#[test]
fn host_died_records_consistent_last_error_kind() {
    let entry = dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 8765);
    let store = crate::gateway::instance_diagnostics::InstanceDiagnosticsStore::new();
    let err_msg = r#"http://127.0.0.1:8765: HTTP 502: {"kind":"host-died","message":"gone"}"#;
    let kind = if is_host_died_backend_error(err_msg) {
        "host-died"
    } else {
        "backend-error"
    };
    store.record_call_error(entry.instance_id, kind, err_msg);
    let diag = store.get(&entry.instance_id).unwrap();
    assert_eq!(diag.last_error.as_ref().unwrap().kind, "host-died");
}

#[test]
fn host_died_classifier_matches_kebab_and_snake_case() {
    assert!(is_host_died_backend_error(
        r#"HTTP 502: {"error":{"kind":"host-died"}}"#
    ));
    assert!(is_host_died_backend_error("event=host_died"));
    assert!(!is_host_died_backend_error(
        "transport error: connection refused"
    ));
}

#[tokio::test]
async fn host_died_eviction_drops_index_and_registry_row() {
    let registry_dir = tempfile::TempDir::new().expect("tempdir");
    let registry = std::sync::Arc::new(FileRegistry::new(registry_dir.path()).expect("registry"));
    let http_registry = Arc::new(parking_lot::RwLock::new(HttpInstanceRegistry::default()));
    let mut entry =
        dcc_mcp_transport::discovery::types::ServiceEntry::new("maya", "127.0.0.1", 8765);
    entry.instance_id = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let key = entry.key();
    registry.register(entry.clone()).expect("register row");
    http_registry
        .write()
        .register(
            crate::gateway::http_registration::HttpInstanceRegistrationRequest {
                instance_id: entry.instance_id.to_string(),
                dcc_type: "maya".to_string(),
                mcp_url: "http://127.0.0.1:8765/mcp".to_string(),
                capabilities_fingerprint: None,
                adapter_version: None,
                scene: None,
                ttl_secs: Some(30),
            },
            std::time::SystemTime::now(),
        )
        .expect("register http row");

    let index = Arc::new(CapabilityIndex::new());
    push(
        &index,
        "maya",
        entry.instance_id,
        "maya_scene__list_objects",
        true,
    );
    assert_eq!(
        search_service(
            &index,
            &SearchQuery {
                query: "objects".into(),
                ..Default::default()
            }
        )
        .len(),
        1
    );

    let registry_cache = Arc::new(crate::gateway::state::RegistrySnapshotCache::for_runtime());
    let _warm = registry_cache.get_all_async(&registry).await;

    let eviction =
        evict_host_died_instance(&index, &registry, &registry_cache, &http_registry, &entry).await;

    assert_eq!(
        registry_cache.get_all_async(&registry).await.len(),
        0,
        "evict_host_died_instance must invalidate registry_cache"
    );

    assert_eq!(
        eviction,
        HostDiedEviction {
            capability_records_removed: true,
            file_registry_row_removed: true,
            http_registry_row_removed: true,
        }
    );
    assert!(
        registry.get(&key).is_none(),
        "host-died instance must be removed from the shared registry"
    );
    assert!(
        http_registry
            .read()
            .live_entries(std::time::SystemTime::now())
            .is_empty(),
        "host-died instance must be removed from HTTP registrations"
    );
    assert!(
        search_service(
            &index,
            &SearchQuery {
                query: "objects".into(),
                ..Default::default()
            }
        )
        .is_empty(),
        "host-died instance must be removed from the gateway capability index"
    );
}

#[test]
fn backend_failure_kind_preserves_host_busy_and_host_died() {
    assert_eq!(
        backend_failure_kind("HTTP 503", Some(&json!({"kind": "host-busy"}))),
        "host-busy"
    );
    assert_eq!(
        backend_failure_kind("HTTP 502", Some(&json!({"kind": "host-died"}))),
        "host-died"
    );
    assert_eq!(
        backend_failure_kind("queue overloaded (depth=16/16)", None),
        "host-busy"
    );
    assert_eq!(
        backend_failure_kind(
            "HTTP 409",
            Some(&json!({"kind": "thread-affinity-violation"}))
        ),
        "thread-affinity-violation"
    );
}

#[test]
fn parse_search_payload_defaults_when_fields_missing() {
    // Both REST and MCP wrappers pass the caller's JSON straight
    // in; missing fields must default rather than fail so empty
    // queries (`{}`) become a catalogue browse.
    let q = parse_search_payload(&json!({}));
    assert!(q.query.is_empty());
    assert!(q.dcc_type.is_none());
    assert!(q.tags.is_empty());
    assert!(q.scene_hint.is_none());
    assert!(q.limit.is_none());
}

#[test]
fn parse_search_payload_preserves_filters_when_instance_prefix_needs_resolution() {
    let q = parse_search_payload(&json!({
        "query": "sphere",
        "dcc_type": "maya",
        "instance_id": "abc12345",
        "limit": 5,
    }));

    assert_eq!(q.query, "sphere");
    assert_eq!(q.dcc_type.as_deref(), Some("maya"));
    assert_eq!(q.limit, Some(5));
    assert!(q.instance_id.is_none());
}

#[test]
fn parse_search_payload_accepts_full_instance_uuid() {
    let iid = Uuid::parse_str("abcdef01-2345-6789-abcd-ef0123456789").unwrap();
    let q = parse_search_payload(&json!({
        "instance_id": iid.to_string(),
    }));

    assert_eq!(q.instance_id, Some(iid));
}

// ── progressive group-aware search hit tests ──────────────────────

fn make_group_record(
    tool_slug: &str,
    skill_name: Option<&str>,
    loaded: bool,
    tool_group: Option<&str>,
    available_groups: Vec<crate::gateway::capability::CapabilityGroupInfo>,
) -> CapabilityRecord {
    make_group_record_with_schema(
        tool_slug,
        skill_name,
        loaded,
        tool_group,
        available_groups,
        false,
    )
}

fn make_group_record_with_schema(
    tool_slug: &str,
    skill_name: Option<&str>,
    loaded: bool,
    tool_group: Option<&str>,
    available_groups: Vec<crate::gateway::capability::CapabilityGroupInfo>,
    has_schema: bool,
) -> CapabilityRecord {
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    CapabilityRecord::new(
        tool_slug.to_string(),
        tool_slug
            .split('.')
            .next_back()
            .unwrap_or(tool_slug)
            .to_string(),
        tool_slug
            .split('.')
            .next_back()
            .unwrap_or(tool_slug)
            .to_string(),
        skill_name.map(str::to_string),
        "Test capability",
        Vec::new(),
        tool_slug.split('.').next().unwrap_or("maya").to_string(),
        iid,
        has_schema,
        loaded,
        tool_group.map(str::to_string),
    )
    .with_available_groups(available_groups)
}

#[test]
fn progressive_group_inactive_generates_public_load_next_step() {
    let rec = make_group_record(
        "maya.abcdef01.create_sphere",
        Some("maya-modeling"),
        true,
        Some("modeling"),
        vec![crate::gateway::capability::CapabilityGroupInfo {
            name: "modeling".to_string(),
            description: "Modeling tools".to_string(),
            tools: vec!["create_sphere".to_string()],
            default_active: false,
            active: Some(false),
        }],
    );
    let hit = SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    };
    let context = SearchResponseContext::new("search-1".into(), "generation-1".into());
    let row = search_hit_to_value_with_context(hit, Some(&context));

    assert_eq!(row["callable"], false);
    assert_eq!(row["load_state"], "loaded");
    assert_eq!(row["disabled_by_group"], "modeling");
    assert_eq!(row["next_step"]["action"], "load_skill");
    assert_eq!(row["next_step"]["arguments"]["skill_name"], "maya-modeling");
    assert_eq!(row["next_step"]["arguments"]["tool_group"], "modeling");
    assert_eq!(row["next_step"]["arguments"]["group_action"], "activate");
    assert_eq!(
        row["next_step"]["arguments"]["target_tool_slug"],
        "maya.abcdef01.create_sphere"
    );
    assert_eq!(row["next_step"]["mcp"]["tool"], "load_skill");
    assert_eq!(row["next_step"]["mcp"]["_meta"]["search_id"], "search-1");
    assert_eq!(
        row["next_step"]["mcp"]["arguments"],
        row["next_step"]["arguments"]
    );
    assert_eq!(row["next_step"]["rest"]["method"], "POST");
    assert_eq!(row["next_step"]["rest"]["path"], "/v1/load_skill");
    assert_eq!(
        row["next_step"]["rest"]["body"],
        row["next_step"]["arguments"]
    );
}

#[test]
fn progressive_group_active_generates_describe_next_step() {
    let rec = make_group_record_with_schema(
        "maya.abcdef01.create_sphere",
        Some("maya-modeling"),
        true,
        Some("modeling"),
        vec![crate::gateway::capability::CapabilityGroupInfo {
            name: "modeling".to_string(),
            description: "Modeling tools".to_string(),
            tools: vec!["create_sphere".to_string()],
            default_active: true,
            active: Some(true),
        }],
        true,
    );
    let hit = SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    };
    let row = search_hit_to_value(hit);

    assert_eq!(row["callable"], true);
    assert_eq!(row["load_state"], "loaded");
    assert!(row.get("disabled_by_group").is_none());
    assert_eq!(row["next_step"]["action"], "describe");
    assert_eq!(
        row["next_step"]["arguments"]["tool_slug"],
        "maya.abcdef01.create_sphere"
    );
    // Standard describe next_step must include both MCP and REST.
    assert_eq!(row["next_step"]["rest"]["path"], "/v1/describe");
    assert_eq!(row["next_step"]["mcp"]["tool"], "describe");
}

#[test]
fn loaded_no_group_with_schema_is_callable_with_describe_next_step() {
    let rec = make_group_record_with_schema(
        "maya.abcdef01.open_scene",
        Some("maya-scene"),
        true,
        None,
        vec![],
        true,
    );
    let hit = SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    };
    let row = search_hit_to_value(hit);

    assert_eq!(row["callable"], true);
    assert_eq!(row["load_state"], "loaded");
    assert!(row.get("disabled_by_group").is_none());
    assert_eq!(row["next_step"]["action"], "describe");
}

// ── discovery_only guard (PIP-2420) ──────────────────────────────────

#[test]
fn discovery_only_search_hit_is_not_callable_and_has_describe_next_step() {
    let iid = Uuid::parse_str("abcdef0123456789abcdef0123456789").unwrap();
    let mut rec = CapabilityRecord::new(
        "maya.abcdef0123456789abcdef0123456789.dcc_capability_manifest".into(),
        "dcc_capability_manifest".into(),
        "dcc_capability_manifest".into(),
        None,
        "DCC capability manifest",
        Vec::new(),
        "maya".into(),
        iid,
        false,
        true, // loaded
        None,
    );
    rec.discovery_only = true;
    let hit = SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    };
    let row = search_hit_to_value(hit);
    assert_eq!(
        row["callable"], false,
        "discovery_only must not be callable"
    );
    assert_eq!(row["load_state"], "loaded");
    assert_eq!(row["discovery_only"], true);
    assert_eq!(
        row["next_step"]["action"], "describe",
        "next_step should be describe, not call"
    );
}

#[test]
fn describe_service_exposes_discovery_only_record() {
    let idx = CapabilityIndex::new();
    let iid = Uuid::from_u128(0xabcd_1234);
    let mut rec = CapabilityRecord::new(
        tool_slug("maya", &iid, "dcc_capability_manifest"),
        "dcc_capability_manifest".into(),
        "dcc_capability_manifest".into(),
        None,
        "",
        Vec::new(),
        "maya".into(),
        iid,
        false,
        true,
        None,
    );
    rec.discovery_only = true;
    idx.upsert_instance(iid, vec![rec], InstanceFingerprint(1));
    let slug = tool_slug("maya", &iid, "dcc_capability_manifest");
    let found =
        describe_service(&idx, &slug, &GatewayPolicy::default()).expect("should find record");
    assert!(found.discovery_only);
    assert!(!found.is_callable());
}

#[test]
fn loaded_no_group_without_schema_is_callable_with_call_next_step() {
    let rec = make_group_record(
        "maya.abcdef01.open_scene",
        Some("maya-scene"),
        true,
        None, // no group
        vec![],
    )
    .with_surface_metadata(
        Some(crate::gateway::capability::CapabilityAnnotations {
            title: None,
            read_only_hint: Some(false),
            destructive_hint: Some(false),
            idempotent_hint: Some(false),
            open_world_hint: Some(false),
        }),
        None,
    );
    let hit = SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    };
    let row = search_hit_to_value(hit);

    assert_eq!(row["callable"], true);
    assert_eq!(row["load_state"], "loaded");
    assert!(row.get("disabled_by_group").is_none());
    assert_eq!(row["next_step"]["action"], "call");
    assert_eq!(row["next_step"]["arguments"]["arguments"], json!({}));
    assert_eq!(row["next_step"]["rest"]["path"], "/v1/call");
    assert_eq!(row["next_step"]["mcp"]["tool"], "call");
}

#[test]
fn loaded_no_arg_tool_without_complete_safety_hints_requires_describe() {
    let rec = make_group_record(
        "maya.abcdef01.reset_scene",
        Some("maya-scene"),
        true,
        None,
        vec![],
    )
    .with_surface_metadata(
        Some(crate::gateway::capability::CapabilityAnnotations {
            title: None,
            read_only_hint: Some(false),
            destructive_hint: None,
            idempotent_hint: None,
            open_world_hint: None,
        }),
        None,
    );
    let row = search_hit_to_value(SearchHit {
        record: rec,
        rank: 1,
        score: 10,
        match_reasons: vec![],
    });

    assert_eq!(row["next_step"]["action"], "describe");
}

#[test]
fn tool_failure_detection_preserves_transport_success_distinction() {
    assert!(tool_result_reports_failure(&json!({"isError": true})));
    assert!(tool_result_reports_failure(&json!({
        "success": true,
        "output": {"success": false, "message": "domain failure"}
    })));
    assert!(tool_result_reports_failure(&json!({
        "structuredContent": {"success": false}
    })));
    assert!(tool_result_reports_failure(&json!({
        "content": [{
            "type": "text",
            "text": r#"{"success":false,"message":"sidecar domain failure"}"#
        }],
        "isError": false
    })));
    assert!(!tool_result_reports_failure(&json!({
        "success": true,
        "output": {"success": true}
    })));
}

#[test]
fn hybrid_mode_never_claims_an_unwired_semantic_backend() {
    let query = SearchQuery {
        mode: SearchMode::Hybrid,
        ..SearchQuery::default()
    };

    let (query, diagnostic) = apply_search_mode_downgrade(query, true);

    assert_eq!(query.mode, SearchMode::Fuzzy);
    assert_eq!(diagnostic["active"], false);
    assert!(
        diagnostic["note"]
            .as_str()
            .unwrap()
            .contains("no production")
    );
}

#[test]
fn describe_service_live_prefix_miss_is_not_shadowed_by_exited_tombstone() {
    let idx = Arc::new(CapabilityIndex::new());
    let live_id = Uuid::parse_str("abcd0001-0000-0000-0000-000000000001").unwrap();
    let exited_id = Uuid::parse_str("abcd0002-0000-0000-0000-000000000002").unwrap();

    push(&idx, "maya", live_id, "maya_geo__create_sphere", true);
    push(&idx, "maya", exited_id, "maya_geo__create_cube", true);
    crate::gateway::capability::remove_instance_with_status(&idx, exited_id, "exited");

    // Prefix "abcd" matches live instance abcd0001 -> typo tool must report unknown-slug,
    // NOT instance-offline from exited abcd0002!
    let err = describe_service(&idx, "maya.abcd.typo_tool", &GatewayPolicy::default()).unwrap_err();
    assert_eq!(err.kind, "unknown-slug");

    // Addressing the exited instance's full UUID still reports instance-offline ("exited").
    let exited_slug = format!("maya.{exited_id}.create_cube");
    let offline_err = describe_service(&idx, &exited_slug, &GatewayPolicy::default()).unwrap_err();
    assert_eq!(offline_err.kind, "instance-offline");
    assert_eq!(offline_err.previous_status.as_deref(), Some("exited"));
}

#[tokio::test]
async fn resolve_record_for_slug_multiple_zero_tool_live_instances_returns_unknown_slug() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let id1 = Uuid::parse_str("cafe0001-0000-0000-0000-000000000001").unwrap();
    let id2 = Uuid::parse_str("cafe0002-0000-0000-0000-000000000002").unwrap();

    for (iid, port) in [(id1, 18901), (id2, 18902)] {
        let mut entry = ServiceEntry::new("maya", "127.0.0.1", port);
        entry.instance_id = iid;
        entry.status = dcc_mcp_transport::discovery::types::ServiceStatus::Available;
        reg.register(entry).unwrap();
    }

    let gs = crate::gateway::aggregator::tests::helpers::make_gateway_state(reg).await;
    let err = describe_tool_full(&gs, "maya.cafe.missing_tool")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "unknown-slug");
    assert_ne!(err.previous_status.as_deref(), Some("never-registered"));
}

#[tokio::test]
async fn resolve_record_for_slug_live_zero_tool_and_exited_tombstone_prefix_returns_unknown_slug() {
    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(FileRegistry::new(dir.path()).unwrap());
    let live_id = Uuid::parse_str("beef0001-0000-0000-0000-000000000001").unwrap();
    let exited_id = Uuid::parse_str("beef0002-0000-0000-0000-000000000002").unwrap();

    let mut live_entry = ServiceEntry::new("maya", "127.0.0.1", 18911);
    live_entry.instance_id = live_id;
    live_entry.status = dcc_mcp_transport::discovery::types::ServiceStatus::Available;
    reg.register(live_entry).unwrap();

    let gs = crate::gateway::aggregator::tests::helpers::make_gateway_state(reg).await;
    push(
        &gs.capability_index,
        "maya",
        exited_id,
        "maya_geo__create_cube",
        true,
    );
    crate::gateway::capability::remove_instance_with_status(
        &gs.capability_index,
        exited_id,
        "deregistered",
    );

    // 4-char prefix "beef" matches live zero-tool instance beef0001 -> unknown-slug,
    // NOT instance-offline from exited tombstone beef0002!
    let err = describe_tool_full(&gs, "maya.beef.missing_tool")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "unknown-slug");

    // Addressing the exited tombstone's full UUID still reports instance-offline ("deregistered").
    let exited_slug = format!("maya.{exited_id}.missing_tool");
    let offline_err = describe_tool_full(&gs, &exited_slug).await.unwrap_err();
    assert_eq!(offline_err.kind, "instance-offline");
    assert_eq!(offline_err.previous_status.as_deref(), Some("deregistered"));
}
