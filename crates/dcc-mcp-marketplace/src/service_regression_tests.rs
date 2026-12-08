use super::*;

fn write_catalog(path: &Path, entries: &[serde_json::Value]) {
    let payload = serde_json::json!({ "version": "1", "entries": entries });
    fs::write(path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
}

fn path_entry(name: &str, version: &str, source: &Path, notes: Option<&str>) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "name": name,
        "description": "regression fixture",
        "dcc": ["maya"],
        "version": version,
        "install": { "type": "path", "url": source.display().to_string() }
    });
    if let Some(summary) = notes {
        entry["releaseNotes"] = serde_json::json!({
            "summary": summary,
            "url": "https://example.com/release"
        });
    }
    entry
}

#[tokio::test]
async fn install_ignores_invalid_notes_on_unrelated_entries() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# regression\n").unwrap();
    let catalog = temp.path().join("catalog.json");
    write_catalog(
        &catalog,
        &[
            serde_json::json!({
                "name": "unrelated",
                "description": "bad notes",
                "dcc": ["maya"],
                "version": "1.0.0",
                "install": { "type": "path", "url": skill.display().to_string() },
                "releaseNotes": {
                    "summary": "x".repeat(501),
                    "url": "https://example.com/release"
                }
            }),
            path_entry("candidate", "1.0.0", &skill, None),
        ],
    );

    let service = MarketplaceService::new(temp.path().join("root"));
    let result = service
        .install(
            "candidate".into(),
            Some("maya".into()),
            vec![catalog.display().to_string()],
            false,
            false,
        )
        .await
        .expect("unrelated invalid notes must not block install");
    assert!(result.installed);
    assert_eq!(result.name, "candidate");
}

#[tokio::test]
async fn inspect_and_install_agree_on_the_selected_candidate() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# regression\n").unwrap();
    let first = temp.path().join("first.json");
    let second = temp.path().join("second.json");
    write_catalog(&first, &[path_entry("shared", "1.0.0", &skill, None)]);
    write_catalog(&second, &[path_entry("shared", "2.0.0", &skill, None)]);

    let service = MarketplaceService::new(temp.path().join("root"));
    let sources = vec![first.display().to_string(), second.display().to_string()];
    let inspected = service
        .inspect("shared".into(), sources.clone(), true)
        .await
        .expect("inspect should find the candidate");
    let expected = &inspected.matches[0];
    let result = service
        .install("shared".into(), Some("maya".into()), sources, false, true)
        .await
        .expect("install should use the inspected candidate");
    assert_eq!(result.source.url, expected.source.url);
    assert_eq!(result.entry.version, expected.entry.version);
    assert_eq!(
        result.entry.install.as_ref().and_then(|i| i.url.clone()),
        expected.entry.install.as_ref().and_then(|i| i.url.clone())
    );
}

#[tokio::test]
async fn install_uses_explicit_source_when_one_is_requested() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# regression\n").unwrap();
    let first = temp.path().join("first.json");
    let second = temp.path().join("second.json");
    write_catalog(&first, &[path_entry("picked", "1.0.0", &skill, None)]);
    write_catalog(&second, &[path_entry("picked", "2.0.0", &skill, None)]);

    let service = MarketplaceService::new(temp.path().join("root"));
    let result = service
        .install(
            "picked".into(),
            Some("maya".into()),
            vec![second.display().to_string()],
            false,
            true,
        )
        .await
        .expect("explicit source must be selected");
    assert_eq!(result.version.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn target_search_keeps_candidates_hidden_by_an_earlier_source() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# regression\n").unwrap();
    let mut wrong_target = path_entry("shared", "1.0.0", &skill, None);
    wrong_target["dcc"] = serde_json::json!(["blender"]);
    let first = temp.path().join("first.json");
    let second = temp.path().join("second.json");
    write_catalog(&first, &[wrong_target]);
    write_catalog(&second, &[path_entry("shared", "2.0.0", &skill, None)]);

    let service = MarketplaceService::new(temp.path().join("root"));
    let result = service
        .search_for_target(
            Some("shared".into()),
            CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: "maya".into(),
            },
            vec![first.display().to_string(), second.display().to_string()],
            None,
            true,
        )
        .await
        .expect("target search should look past an incompatible earlier source");
    assert_eq!(result.count, 1);
    assert_eq!(result.hits[0].entry.version.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn explicit_source_install_does_not_read_other_sources() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "# regression
",
    )
    .unwrap();
    let selected = temp.path().join("selected.json");
    write_catalog(&selected, &[path_entry("picked", "1.0.0", &skill, None)]);

    let service = MarketplaceService::new(temp.path().join("root"));
    // An explicit single-source query must resolve from that source alone;
    // unrelated sources configured elsewhere are never consulted.
    let result = service
        .install(
            "picked".into(),
            Some("maya".into()),
            vec![selected.display().to_string()],
            false,
            true,
        )
        .await
        .expect("explicit source install must not depend on other sources");
    assert_eq!(result.version.as_deref(), Some("1.0.0"));
}
