use crate::*;

const SAMPLE_YAML: &str = r#"
version: "1"
entries:
  - name: "dcc-mcp-maya-skills"
    description: "Maya skill pack for DCC-MCP"
    dcc: ["maya"]
    url: "https://example.com/dcc-mcp-maya-skills"
    tags: ["skills", "maya", "official"]
  - name: "dcc-mcp-blender-skills"
    description: "Blender skill pack for DCC-MCP"
    dcc: ["blender"]
    url: "https://example.com/dcc-mcp-blender-skills"
    tags: ["skills", "blender", "official"]
  - name: "dcc-mcp-houdini-vfx"
    description: "Houdini VFX tools"
    dcc: ["houdini"]
    tags: ["vfx", "houdini"]
"#;

fn sample_entries() -> Vec<CatalogEntry> {
    load_from_str(SAMPLE_YAML).unwrap()
}

#[test]
fn test_load_from_str() {
    let entries = sample_entries();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].name, "dcc-mcp-maya-skills");
}

#[test]
fn test_search_by_dcc_type() {
    let entries = sample_entries();
    let results = search(&entries, "maya");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "dcc-mcp-maya-skills");
}

#[test]
fn test_search_by_tag() {
    let entries = sample_entries();
    let results = search(&entries, "official");
    assert_eq!(results.len(), 2);
}

#[test]
fn test_search_by_packaged_skill() {
    let mut entry = make_entry("maya-mgear", "Maya rigging bundle");
    entry.package = Some(CatalogPackage {
        format: CatalogPackageFormat::SkillBundle,
        skills: vec!["maya-mgear".into(), "mgear-import-to-scene".into()],
        components: vec![],
    });

    let results = search(&[entry], "mgear-import-to-scene");

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "maya-mgear");
}

#[test]
fn test_search_empty_returns_all() {
    let entries = sample_entries();
    let results = search(&entries, "");
    assert_eq!(results.len(), 3);
}

#[test]
fn test_search_case_insensitive() {
    let entries = sample_entries();
    let results = search(&entries, "MAYA");
    assert_eq!(results.len(), 1);
}

#[test]
fn test_search_hits_scored() {
    let entries = sample_entries();
    let hits = search_hits(&entries, "maya");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].index, 0);
    assert!(hits[0].score > 0);
}

#[test]
fn test_search_hits_empty_query_scores_all() {
    let entries = sample_entries();
    let hits = search_hits(&entries, "");
    assert_eq!(hits.len(), 3);
    assert!(hits.iter().all(|h| h.score == 1));
    assert_eq!(
        hits.iter().map(|hit| hit.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );

    let whitespace_hits = search_hits(&entries, "   ");
    assert_eq!(whitespace_hits.len(), 3);
    assert!(whitespace_hits.iter().all(|hit| hit.score == 1));
}

#[test]
fn test_materialise_page_respects_order() {
    let entries = sample_entries();
    let mut hits = search_hits(&entries, "");
    // Reverse: houdini (idx 2), blender (idx 1), maya (idx 0)
    hits.sort_by_key(|h| std::cmp::Reverse(h.index));
    let page = materialise_page(&entries, &hits);
    assert_eq!(page[0].name, "dcc-mcp-houdini-vfx");
    assert_eq!(page[1].name, "dcc-mcp-blender-skills");
    assert_eq!(page[2].name, "dcc-mcp-maya-skills");
}

#[test]
fn test_materialise_page_clones_only_window() {
    let entries = sample_entries();
    let mut hits = search_hits(&entries, "");
    hits.sort_by(|a, b| entries[a.index].name.cmp(&entries[b.index].name));
    // YAML order: maya(0), blender(1), houdini(2)
    // Sorted alphabetically: blender(1), houdini(2), maya(0)
    let page_hits = &hits[0..2];
    let page = materialise_page(&entries, page_hits);
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].name, "dcc-mcp-blender-skills");
    assert_eq!(page[1].name, "dcc-mcp-houdini-vfx");
}

#[test]
fn test_search_backward_compat() {
    let entries = sample_entries();
    let results = search(&entries, "blender");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "dcc-mcp-blender-skills");
}

#[test]
fn test_search_hits_score_multiple_fields() {
    // An entry where "maya" appears in name, description, dcc, AND tags
    let entries = vec![CatalogEntry {
        name: "maya-toolkit".into(),
        description: "Advanced Maya pipeline tools".into(),
        dcc: vec!["maya".into()],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec!["maya".into(), "official".into()],
        version: None,
        min_core_version: None,
        core_requirement: None,
        install: None,
        package: None,
        maintainer: None,
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        icon: None,
        showcase: None,
    }];
    let hits = search_hits(&entries, "maya");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].score > 0);
}

#[test]
fn test_search_hits_matches_natural_multiword_query_across_fields() {
    let mut entry = make_entry(
        "skin-weight-painter",
        "Paint smooth character deformation weights",
    );
    entry.dcc = vec!["maya".into()];
    entry.tags = vec!["rigging".into()];

    let hits = search_hits(&[entry], "maya rigging");

    assert_eq!(hits.len(), 1);
    assert!(hits[0].score > 0);
}

#[test]
fn test_search_hits_tolerates_spelling_error() {
    let mut entry = make_entry("character-rigging", "Build production character rigs");
    entry.tags = vec!["rigging".into()];

    let hits = search_hits(&[entry], "riggng");

    assert_eq!(hits.len(), 1);
    assert!(hits[0].score > 0);
}

#[test]
fn test_describe_not_found() {
    let entries = sample_entries();
    assert!(describe(&entries, "does-not-exist").is_none());
}

#[test]
fn test_load_from_file_missing() {
    let entries = load_from_file("/nonexistent/path/catalog.yml").unwrap();
    assert!(entries.is_empty());
}

#[test]
fn test_load_from_file_exists() {
    use std::io::Write;
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(SAMPLE_YAML.as_bytes()).unwrap();
    let entries = load_from_file(f.path()).unwrap();
    assert_eq!(entries.len(), 3);
}

#[test]
fn test_load_marketplace_json_with_install_metadata() {
    let json = r#"
{
  "version": "1",
  "entries": [{
    "name": "dcc-asset-hunyuan-download",
    "description": "Search and download Hunyuan 3D models",
    "dcc": ["maya", "blender"],
    "tags": ["asset", "hunyuan", "download"],
    "version": "0.1.0",
    "min_core_version": "0.17.0",
    "maintainer": "dcc-mcp",
    "install": {
      "type": "git",
      "url": "https://github.com/dcc-mcp/dcc-asset-hunyuan-download",
      "ref": "v0.1.0"
    }
  }]
}
"#;

    let entries = load_from_str(json).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version.as_deref(), Some("0.1.0"));
    let install = entries[0].install.as_ref().unwrap();
    assert_eq!(install.install_type, "git");
    assert_eq!(install.ref_.as_deref(), Some("v0.1.0"));
}

#[test]
fn marketplace_v1_aliases_preserve_curation_and_runtime_metadata() {
    let json = r#"
{
  "name": "dcc-mcp-official",
  "version": "1.0.0",
  "skills": [{
    "name": "maya-rig-tools",
    "description": "Rigging tools for Maya",
    "dcc": ["maya"],
    "tags": ["rigging", "domain"],
    "version": "1.2.3",
    "minCoreVersion": "0.19.0",
    "category": "Skills",
    "maintainer": "dcc-mcp",
    "source": {
      "type": "git",
      "url": "https://github.com/dcc-mcp/maya-rig-tools",
      "ref": "0123456789012345678901234567890123456789",
      "skillRoots": ["skill/maya-rig-tools"]
    },
    "package": {
      "format": "agent-plugin",
      "skills": ["maya-rig-tools", "rig-review"]
    },
    "policy": { "installation": "available" },
    "requires": {
      "env": ["RIG_TOKEN"],
      "bins": ["rigctl"],
      "python": ["MaterialX"],
      "skills": ["maya-rigging"]
    }
  }]
}
"#;

    let entries = load_from_str(json).unwrap();
    let entry = entries.first().unwrap();
    assert_eq!(entry.min_core_version.as_deref(), Some("0.19.0"));
    assert_eq!(entry.category.as_deref(), Some("Skills"));
    assert_eq!(
        entry
            .package
            .as_ref()
            .map(|package| package.skills.as_slice()),
        Some(["maya-rig-tools".to_string(), "rig-review".to_string()].as_slice())
    );
    assert_eq!(
        entry
            .policy
            .as_ref()
            .map(|policy| policy.installation.as_str()),
        Some("available")
    );
    assert_eq!(
        entry
            .requires
            .as_ref()
            .map(|requires| requires.env.as_slice()),
        Some(["RIG_TOKEN".to_string()].as_slice())
    );
    assert_eq!(
        entry
            .requires
            .as_ref()
            .map(|requires| requires.python.as_slice()),
        Some(["MaterialX".to_string()].as_slice())
    );
    assert_eq!(
        entry
            .requires
            .as_ref()
            .map(|requires| requires.skills.as_slice()),
        Some(["maya-rigging".to_string()].as_slice())
    );
    assert_eq!(
        entry
            .install
            .as_ref()
            .and_then(|install| install.ref_.as_deref()),
        Some("0123456789012345678901234567890123456789")
    );
    assert_eq!(
        entry
            .install
            .as_ref()
            .and_then(|install| install.skill_roots.as_deref()),
        Some(["skill/maya-rig-tools".to_string()].as_slice())
    );
    assert!(validate_entry(entry).is_ok());
}

// -- schema validation tests ------------------------------------------------

fn make_entry(name: &str, description: &str) -> CatalogEntry {
    CatalogEntry {
        name: name.into(),
        description: description.into(),
        dcc: vec![],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec![],
        version: None,
        min_core_version: None,
        core_requirement: None,
        install: None,
        package: None,
        maintainer: None,
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        icon: None,
        showcase: None,
    }
}

#[test]
fn test_validate_entry_minimal_valid() {
    let entry = make_entry("my-skill", "A useful skill");
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn release_notes_validate_at_the_catalog_boundary() {
    use crate::{CatalogReleaseNotes, validate_release_notes_length};

    let mut entry = make_entry("my-skill", "A useful skill");
    entry.version = Some("0.1.0".into());
    entry.release_notes = Some(CatalogReleaseNotes {
        summary: "Fixed rig import".into(),
        url: "https://github.com/dcc-mcp/demo/releases/tag/v0.1.0".into(),
    });
    assert!(validate_entry(&entry).is_ok());

    for (summary, url) in [
        ("", "https://example.com/release"),
        ("ok", "http://example.com/release"),
        ("ok", "javascript:alert(1)"),
        ("ok", "https://user@example.com/release"),
        ("ok", "https://example.com/r?x=1"),
        ("ok", "https://example.com/r#frag"),
        ("ok", "https://exa mple.com/r"),
        ("x".repeat(501).as_str(), "https://example.com/release"),
    ] {
        entry.release_notes = Some(CatalogReleaseNotes {
            summary: summary.into(),
            url: url.into(),
        });
        assert!(
            validate_entry(&entry).is_err(),
            "invalid notes ({summary:?}, {url:?}) must be rejected"
        );
        assert!(validate_release_notes_length(summary, url).is_err());
    }
}

#[test]
fn malformed_optional_notes_do_not_fail_catalog_parse() {
    // Optional presentation metadata must not break loading the package rows
    // needed for install/outdated/update. A malformed notes object is dropped
    // to None at deserialization; content validity is checked at validation.
    let json = r#"{
        "version": "1",
        "entries": [
            {
                "name": "good",
                "description": "desc",
                "version": "1.0.0",
                "releaseNotes": {"summary": "ok", "url": "https://example.com/r"}
            },
            {
                "name": "malformed-notes",
                "description": "desc",
                "version": "1.0.0",
                "releaseNotes": {"summary": 42}
            },
            {
                "name": "no-notes",
                "description": "desc",
                "version": "1.0.0"
            }
        ]
    }"#;
    let entries = load_from_str(json).expect("malformed notes must not break parsing");
    assert_eq!(entries.len(), 3);
    assert!(by_name_local(&entries, "good").release_notes.is_some());
    assert!(
        by_name_local(&entries, "malformed-notes")
            .release_notes
            .is_none()
    );
    assert!(validate_entry(by_name_local(&entries, "malformed-notes")).is_ok());

    fn by_name_local<'a>(entries: &'a [CatalogEntry], name: &str) -> &'a CatalogEntry {
        entries.iter().find(|entry| entry.name == name).unwrap()
    }
}

#[test]
fn release_notes_alias_and_round_trip() {
    use crate::CatalogReleaseNotes;

    let json = r#"{
            "name": "demo",
            "description": "desc",
            "version": "0.1.0",
            "releaseNotes": {"summary": "Hi", "url": "https://example.com/r"}
        }"#;
    let entry: CatalogEntry = serde_json::from_str(json).unwrap();
    assert_eq!(
        entry
            .release_notes
            .as_ref()
            .map(|notes| notes.summary.as_str()),
        Some("Hi")
    );
    let round = serde_json::to_value(&entry).unwrap();
    assert_eq!(round["releaseNotes"]["summary"], "Hi");
    assert!(round.get("release_notes").is_none());
}

#[test]
fn test_validate_entry_rejects_single_skill_bundle() {
    let mut entry = make_entry("my-bundle", "A bundle");
    entry.package = Some(CatalogPackage {
        format: CatalogPackageFormat::SkillBundle,
        skills: vec!["only-one".into()],
        components: vec![],
    });
    assert!(validate_entry(&entry).is_err());
}

#[test]
fn test_validate_entry_empty_name_fails() {
    let entry = make_entry("", "A useful skill");
    let err = validate_entry(&entry).unwrap_err();
    assert!(
        matches!(err, CatalogValidationError::ValidationFailed { .. }),
        "expected ValidationFailed, got {err}"
    );
}

#[test]
fn test_validate_entry_empty_description_fails() {
    let entry = make_entry("my-skill", "");
    let err = validate_entry(&entry).unwrap_err();
    assert!(
        matches!(err, CatalogValidationError::ValidationFailed { .. }),
        "expected ValidationFailed, got {err}"
    );
}

#[test]
fn test_validate_entry_with_full_install_metadata_passes() {
    let entry = CatalogEntry {
        name: "zip-skill".into(),
        description: "A zip-installed skill".into(),
        dcc: vec!["maya".into()],
        targets: vec![],
        url: Some("https://example.com/skill".into()),
        issues_url: None,
        tags: vec!["test".into()],
        version: Some("0.1.0".into()),
        min_core_version: Some("0.17.0".into()),
        core_requirement: None,
        package: None,
        maintainer: Some("dcc-mcp".into()),
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        install: Some(CatalogInstall {
            install_type: "zip".into(),
            url: Some("https://example.com/skill.zip".into()),
            ref_: Some("v0.1.0".into()),
            sha256: Some("a".repeat(64)),
            skill_roots: None,
            pip_package: None,
            pip_extras: None,
            python_path: None,
            entry_point: None,
            probe_tool: None,
            instructions_url: Some("https://example.com/install.md".into()),
            adobe: None,
            sop_version: None,
            sop_schema_digest: None,
        }),
        icon: None,
        showcase: None,
    };
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn test_validate_entry_requires_immutable_git_commit() {
    let mut entry = make_entry("git-skill", "A Git-installed skill");
    entry.install = Some(CatalogInstall {
        install_type: "git".into(),
        url: Some("https://github.com/dcc-mcp/example".into()),
        ref_: Some("main".into()),
        sha256: None,
        skill_roots: None,
        pip_package: None,
        pip_extras: None,
        python_path: None,
        entry_point: None,
        probe_tool: None,
        instructions_url: None,
        adobe: None,
        sop_version: None,
        sop_schema_digest: None,
    });

    assert!(validate_entry(&entry).is_err());
    entry.install.as_mut().unwrap().ref_ = Some("a".repeat(40));
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn test_validate_entry_requires_well_formed_zip_sha256() {
    let mut entry = make_entry("zip-skill", "A ZIP-installed skill");
    entry.install = Some(CatalogInstall {
        install_type: "zip".into(),
        url: Some("https://example.com/skill.zip".into()),
        ref_: None,
        sha256: None,
        skill_roots: None,
        pip_package: None,
        pip_extras: None,
        python_path: None,
        entry_point: None,
        probe_tool: None,
        instructions_url: None,
        adobe: None,
        sop_version: None,
        sop_schema_digest: None,
    });

    assert!(validate_entry(&entry).is_err());
    entry.install.as_mut().unwrap().sha256 = Some("abc123".into());
    assert!(validate_entry(&entry).is_err());
    entry.install.as_mut().unwrap().sha256 = Some(format!("sha256:{}", "A".repeat(64)));
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn test_validate_entry_with_pip_install_passes() {
    let entry = CatalogEntry {
            name: "pip-skill".into(),
            description: "A pip-installed skill".into(),
            dcc: vec!["maya".into()],
            targets: vec![],
            url: Some("https://pypi.org/project/dcc-mcp-maya".into()),
            issues_url: None,
            tags: vec!["pip".into(), "maya".into()],
            version: Some("0.3.0".into()),
            min_core_version: Some("0.18.0".into()),
            core_requirement: None,
            package: None,
            maintainer: Some("dcc-mcp".into()),
            category: None,
            release_notes: None,
            policy: None,
            requires: None,
            install: Some(CatalogInstall {
                install_type: "pip".into(),
                url: Some("https://files.pythonhosted.org/packages/example/dcc_mcp_maya-0.3.0-py3-none-any.whl".into()),
                ref_: None,
                sha256: Some("a".repeat(64)),
                skill_roots: None,
                pip_package: Some("dcc-mcp-maya".into()),
                pip_extras: Some(vec!["maya".into()]),
                python_path: Some("/usr/autodesk/maya2026/bin/mayapy".into()),
                entry_point: Some("dcc_mcp_maya.cli:main".into()),
                probe_tool: None,
                instructions_url: None,
                adobe: None,
                sop_version: None,
                sop_schema_digest: None,
            }),
            icon: None,
            showcase: None,
        };
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn test_load_marketplace_json_with_pip_install() {
    let json = r#"
{
  "version": "1",
  "entries": [{
    "name": "dcc-mcp-maya-pip",
    "description": "Maya adapter installed via pip",
    "dcc": ["maya"],
    "tags": ["adapter", "maya", "pip"],
    "version": "0.3.0",
    "min_core_version": "0.18.0",
    "maintainer": "dcc-mcp",
    "install": {
      "type": "pip",
      "pip_package": "dcc-mcp-maya",
      "pip_extras": ["maya"],
      "mayapy_path": "/usr/autodesk/maya2026/bin/mayapy",
      "entry_point": "dcc_mcp_maya.cli:main",
      "instructions_url": "https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-maya/main/install.md"
    }
  }]
}
"#;
    let entries = load_from_str(json).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version.as_deref(), Some("0.3.0"));
    let install = entries[0].install.as_ref().unwrap();
    assert_eq!(install.install_type, "pip");
    assert_eq!(install.pip_package.as_deref(), Some("dcc-mcp-maya"));
    assert_eq!(
        install.pip_extras.as_deref(),
        Some(vec!["maya".to_string()].as_slice())
    );
    assert_eq!(
        install.python_path.as_deref(),
        Some("/usr/autodesk/maya2026/bin/mayapy")
    );
    assert_eq!(
        install.entry_point.as_deref(),
        Some("dcc_mcp_maya.cli:main")
    );
    assert_eq!(
        install.instructions_url.as_deref(),
        Some("https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-maya/main/install.md")
    );
}

/// The digest of the frozen published `adapter-install-sop-v1` artifact.
///
/// Deliberately not derived from `INSTALL_SOP_SCHEMA_REVISION`, which
/// tracks the *current* artifact (`-v2`) rather than this frozen one.
const SOP_V1_DIGEST: &str = "2b3a8a101384a5163c7569c4a2b0de6586c672c5ee291735f94334a33b7d37a0";

#[test]
fn test_validate_entry_requires_pinned_pip_artifact() {
    let mut entry = CatalogEntry {
        name: "minimal-pip".into(),
        description: "A minimal pip-installed adapter".into(),
        dcc: vec![],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec![],
        version: None,
        min_core_version: None,
        core_requirement: None,
        package: None,
        maintainer: None,
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        install: Some(CatalogInstall {
            install_type: "pip".into(),
            url: None,
            ref_: None,
            sha256: None,
            skill_roots: None,
            pip_package: Some("dcc-mcp-core".into()),
            pip_extras: None,
            python_path: None,
            entry_point: None,
            probe_tool: None,
            instructions_url: None,
            adobe: None,
            sop_version: None,
            sop_schema_digest: None,
        }),
        icon: None,
        showcase: None,
    };
    assert!(validate_entry(&entry).is_err());
    let install = entry.install.as_mut().unwrap();
    install.url = Some(
        "https://files.pythonhosted.org/packages/example/dcc_mcp_core-0.20.8-py3-none-any.whl"
            .into(),
    );
    install.sha256 = Some("a".repeat(64));
    entry.version = Some("0.20.8".into());
    assert!(validate_entry(&entry).is_ok());
    entry.version = Some("0.20.9".into());
    assert!(validate_entry(&entry).is_err());
    entry.version = Some("0.20.8".into());
    entry.install.as_mut().unwrap().pip_package = Some("bad package".into());
    assert!(validate_entry(&entry).is_err());
}

#[test]
fn test_validate_entry_with_icon_passes() {
    let entry = CatalogEntry {
        name: "icon-skill".into(),
        description: "A skill with an icon".into(),
        dcc: vec![],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec![],
        version: None,
        min_core_version: None,
        core_requirement: None,
        install: None,
        package: None,
        maintainer: None,
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        icon: Some("icon.png".into()),
        showcase: None,
    };
    assert!(validate_entry(&entry).is_ok());
}

#[test]
fn test_load_and_validate_entry_with_showcase_passes() {
    let entries = load_from_str(
            r#"{
              "skills": [{
                "name": "showcase-skill",
                "description": "A skill with a marketplace cover",
                "showcase": "https://raw.githubusercontent.com/dcc-mcp/example/0123456789012345678901234567890123456789/docs/images/showcase.webp"
              }]
            }"#,
        )
        .unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].showcase.as_deref(),
        Some(
            "https://raw.githubusercontent.com/dcc-mcp/example/0123456789012345678901234567890123456789/docs/images/showcase.webp"
        )
    );
    assert!(validate_entry(&entries[0]).is_ok());
}

#[test]
fn test_load_and_validate_entry_with_repo_relative_gif_showcase_passes() {
    let entries = load_from_str(
        r#"{
              "entries": [{
                "name": "animated-showcase-skill",
                "description": "A skill with an animated marketplace cover",
                "showcase": "docs/showcase/procedural-demo.gif"
              }]
            }"#,
    )
    .unwrap();

    assert_eq!(
        entries[0].showcase.as_deref(),
        Some("docs/showcase/procedural-demo.gif")
    );
    assert!(validate_entry(&entries[0]).is_ok());
}

#[test]
fn test_validate_catalog_entries_all_valid() {
    let entries = vec![
        make_entry("skill-a", "First skill"),
        make_entry("skill-b", "Second skill"),
    ];
    assert!(validate_catalog_entries(&entries).is_ok());
}

#[test]
fn test_validate_catalog_entries_mixed() {
    let entries = vec![
        make_entry("valid-skill", "A valid skill"),
        make_entry("", "Missing name"),
        make_entry("valid-2", ""),
    ];
    let err = validate_catalog_entries(&entries).unwrap_err();
    match err {
        CatalogValidationError::MultipleFailures { count, failures } => {
            assert_eq!(count, 2);
            assert_eq!(failures.len(), 2);
        }
        other => panic!("expected MultipleFailures, got {other}"),
    }
}

#[test]
fn test_validate_entry_rejects_non_github_issue_tracker() {
    let mut entry = make_entry("skill-a", "First skill");
    entry.issues_url = Some("https://example.com/issues".to_string());

    assert!(validate_entry(&entry).is_err());
}

#[test]
fn bundled_adapter_catalog_matches_compatibility_matrix() {
    let entries = load_from_str(include_str!("../../../dcc-mcp-catalog.yml")).unwrap();
    let matrix = include_str!("../../../docs/guide/adapter-compatibility-matrix.md");

    let adapters: Vec<&CatalogEntry> = entries
        .iter()
        .filter(|entry| {
            entry.install.is_some()
                && entry
                    .tags
                    .iter()
                    .any(|tag| tag.eq_ignore_ascii_case("adapter"))
        })
        .collect();
    assert!(
        !adapters.is_empty(),
        "bundled catalog should contain first-party adapter entries"
    );

    for entry in adapters {
        let url = entry
            .url
            .as_deref()
            .unwrap_or_else(|| panic!("adapter {} is missing url", entry.name));
        let issues_url = entry
            .issues_url
            .as_deref()
            .unwrap_or_else(|| panic!("adapter {} is missing issues_url", entry.name));
        assert_eq!(
            issues_url,
            format!("{url}/issues"),
            "adapter {} has a mismatched issues_url",
            entry.name
        );
        let version = entry
            .version
            .as_deref()
            .unwrap_or_else(|| panic!("adapter {} is missing version", entry.name));
        let min_core = entry
            .min_core_version
            .as_deref()
            .unwrap_or_else(|| panic!("adapter {} is missing min_core_version", entry.name));
        let row = matrix
            .lines()
            .find(|line| line.contains(&format!("[{}]({url})", entry.name)))
            .unwrap_or_else(|| {
                panic!(
                    "compatibility matrix is missing adapter row for {}",
                    entry.name
                )
            });

        assert!(
            row.contains(&format!("| {version} |")),
            "compatibility matrix row for {} has stale version: {row}",
            entry.name
        );
        // The matrix records the range each released wheel actually
        // declares. The catalog's `core_requirement` is an install-time
        // constraint and may be intentionally narrower. GIMP 0.6.1 is the
        // one verified release publishing `dcc-mcp-core>=0.22.2,<1.0.0`;
        // scope the exception to it so later releases follow the updater.
        let released_core_pin = if entry.name == "dcc-mcp-gimp" && version == "0.6.1" {
            Some(format!(">={min_core},<1.0.0"))
        } else {
            None
        };
        let core_pin = released_core_pin
            .or_else(|| entry.core_requirement.clone())
            .unwrap_or_else(|| format!(">={min_core},<1.0.0"));
        assert!(
            row.contains(&format!("| {core_pin} |")),
            "compatibility matrix row for {} has stale core pin: {row}",
            entry.name
        );
    }
}

#[test]
fn bundled_pip_adapters_bind_published_wheels_and_entry_points() {
    let entries = load_from_str(include_str!("../../../dcc-mcp-catalog.yml")).unwrap();
    validate_catalog_entries(&entries).unwrap();

    let pip_entries = entries
        .iter()
        .filter(|entry| {
            entry
                .install
                .as_ref()
                .is_some_and(|install| install.install_type == "pip")
        })
        .collect::<Vec<_>>();
    // Registering a new pip adapter is a legal catalog change, so the
    // number of pip entries is not an invariant. What must hold is that
    // every pip adapter binds an immutable wheel URL and a full SHA-256.
    assert!(!pip_entries.is_empty());
    assert!(pip_entries.iter().all(|entry| {
        let install = entry.install.as_ref().unwrap();
        install
            .url
            .as_deref()
            .is_some_and(|url| url.ends_with(".whl"))
            && install.sha256.as_deref().is_some_and(|sha| sha.len() == 64)
    }));

    for (name, dcc, entry_point) in [
        (
            "dcc-mcp-aftereffects",
            "aftereffects",
            "dcc_mcp_aftereffects.cli:main",
        ),
        (
            "dcc-mcp-illustrator",
            "illustrator",
            "dcc_mcp_illustrator.cli:main",
        ),
        ("dcc-mcp-comfyui", "comfyui", "dcc_mcp_comfyui.cli:main"),
        ("dcc-mcp-obs", "obs", "dcc_mcp_obs:ObsMcpServer"),
        (
            "dcc-mcp-touchdesigner",
            "touchdesigner",
            "dcc_mcp_touchdesigner:TouchDesignerMcpServer",
        ),
        ("dcc-mcp-shogun", "shogun", "dcc_mcp_shogun:ShogunMcpServer"),
        (
            "dcc-mcp-liquigen",
            "liquigen",
            "dcc_mcp_liquigen.server:main",
        ),
        ("dcc-mcp-krita", "krita", "dcc_mcp_krita.server:main"),
        ("dcc-mcp-gimp", "gimp", "dcc_mcp_gimp.server:main"),
        ("dcc-mcp-kdenlive", "kdenlive", "dcc_mcp_kdenlive.cli:main"),
        (
            "dcc-mcp-excel",
            "excel",
            "dcc_mcp_excel._standalone_entry:main",
        ),
        (
            "dcc-mcp-word",
            "word",
            "dcc_mcp_word._standalone_entry:main",
        ),
    ] {
        let entry = entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("bundled catalog is missing {name}"));
        assert!(entry.dcc.iter().any(|candidate| candidate == dcc));

        let install = entry
            .install
            .as_ref()
            .unwrap_or_else(|| panic!("{name} is missing install metadata"));
        assert_eq!(install.pip_package.as_deref(), Some(name));
        assert_eq!(install.entry_point.as_deref(), Some(entry_point));
    }

    let kdenlive_install = entries
        .iter()
        .find(|entry| entry.name == "dcc-mcp-kdenlive")
        .and_then(|entry| entry.install.as_ref())
        .expect("dcc-mcp-kdenlive must publish install metadata");
    assert_eq!(
        kdenlive_install.instructions_url.as_deref(),
        Some(concat!(
            "https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-kdenlive/",
            "dfe3d5d1d8b7e0e3bdcc40f390dae658f8c3d859/install.md"
        ))
    );

    // Entries that adopted the Install SOP fields report them verbatim.
    for name in ["dcc-mcp-kdenlive", "dcc-mcp-maya"] {
        let install = entries
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.install.as_ref())
            .unwrap_or_else(|| panic!("{name} must publish install metadata"));
        assert_eq!(
            install.sop_version,
            Some(1),
            "{name} must report Install SOP schema version 1"
        );
        assert_eq!(
            install.sop_schema_digest.as_deref(),
            Some(SOP_V1_DIGEST),
            "{name} must pin the Install SOP schema digest"
        );
        assert!(
            validate_entry(entries.iter().find(|entry| entry.name == name).unwrap()).is_ok(),
            "{name} must validate with Install SOP metadata"
        );
    }

    // Entries that did not adopt the fields keep working unchanged.
    let legacy = entries
        .iter()
        .filter(|entry| {
            entry
                .install
                .as_ref()
                .is_some_and(|install| install.sop_version.is_none())
        })
        .count();
    assert!(
        legacy > 0,
        "the bundled catalog must keep entries that omit sop_version"
    );

    // Material Maker still has no published wheel, so the catalog must keep
    // it discoverable without advertising automatic installation.
    let material_maker = entries
        .iter()
        .find(|entry| entry.name == "dcc-mcp-material-maker")
        .expect("bundled catalog is missing dcc-mcp-material-maker");
    assert!(
        material_maker.install.is_none(),
        "dcc-mcp-material-maker must not advertise automatic installation before an artifact is published"
    );
}
