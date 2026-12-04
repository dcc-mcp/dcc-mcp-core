use super::*;
use crate::capability::record::tool_slug;
use dcc_mcp_gateway_search::SearchRecord;

fn rec(dcc: &str, iid: Uuid, callable: &str, loaded: bool) -> CapabilityRecord {
    CapabilityRecord::new(
        tool_slug(dcc, &iid, callable),
        callable.to_string(),
        callable.to_string(),
        Some(format!("{dcc}-skill")),
        &format!("{callable} description for {dcc}"),
        vec!["workflow".to_string(), dcc.to_string()],
        dcc.to_string(),
        iid,
        false,
        loaded,
        None,
    )
}

#[test]
fn o1_snapshot_lookup_indices_resolve_multi_dcc_slugs_and_prefixes() {
    let maya_id = Uuid::parse_str("abcdef01-2345-6789-abcd-ef0123456789").unwrap();
    let ps_id = Uuid::parse_str("11223344-5566-7788-99aa-bbccddeeff00").unwrap();
    let zbrush_id = Uuid::parse_str("abcdef99-0000-0000-0000-000000000001").unwrap();

    let mut state = CapabilityIndexState::default();
    assert!(
        state
            .upsert_instance(
                maya_id,
                vec![
                    rec("maya", maya_id, "create_sphere", true),
                    rec("maya", maya_id, "maya_geom__create_cube", true),
                ],
                InstanceFingerprint(1),
            )
            .1
    );
    assert!(
        state
            .upsert_instance(
                ps_id,
                vec![rec("photoshop", ps_id, "apply_lut", true)],
                InstanceFingerprint(2),
            )
            .1
    );
    assert!(
        state
            .upsert_instance(
                zbrush_id,
                vec![rec("zbrush", zbrush_id, "dynamesh", false)],
                InstanceFingerprint(3),
            )
            .1
    );

    let snap = state.snapshot();
    assert!(snap.is_instance_indexed("Maya", "abcdef01"));
    assert!(snap.is_instance_indexed("photoshop", &ps_id.to_string()));
    assert!(snap.is_instance_indexed("zbrush", "abcdef"));
    assert!(!snap.is_instance_indexed("maya", "11223344"));

    // Exact slug lookup
    let hit = snap
        .find_by_slug("photoshop.11223344.apply_lut")
        .expect("find_by_slug must resolve photoshop tool");
    assert_eq!(hit.backend_tool, "apply_lut");

    // Prefix resolution must remain scoped to DCC type (maya `abcdef` != zbrush `abcdef`)
    assert_eq!(snap.resolve_instances("maya", "abcdef"), vec![maya_id]);
    assert_eq!(snap.resolve_instances("zbrush", "abcdef"), vec![zbrush_id]);
    assert_eq!(snap.resolve_instances("photoshop", "1122"), vec![ps_id]);

    // O(1) callable lookup per instance
    let callable_matches: Vec<&CapabilityRecord> = snap
        .records_for_instance_callable(maya_id, "maya_geom__create_cube")
        .collect();
    assert_eq!(callable_matches.len(), 1);
    assert_eq!(callable_matches[0].callable_id, "maya_geom__create_cube");
    assert_eq!(snap.records_for_instance(maya_id).count(), 2);

    // Search precomputation must be warmed by upsert + preserved across clone & serde round-trip
    for record in snap.records.iter() {
        assert!(record.precomputed().is_some());
    }
    let cloned = snap.records[0].clone();
    assert!(cloned.precomputed().is_some());

    let serialized = serde_json::to_string(&snap.records[0]).unwrap();
    let deserialized: CapabilityRecord = serde_json::from_str(&serialized).unwrap();
    assert!(deserialized.precomputed().is_some());
}
