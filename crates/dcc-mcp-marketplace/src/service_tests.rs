use super::*;
use crate::types::entry_dcc_ids;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn installed_package(name: &str, dcc: &str) -> InstalledMarketplacePackage {
    InstalledMarketplacePackage {
        name: name.into(),
        dcc: dcc.into(),
        target: CatalogTarget {
            kind: CatalogTargetKind::Dcc,
            id: dcc.into(),
        },
        components: Vec::new(),
        package_format: None,
        version: Some("1.0.0".into()),
        path: format!("/tmp/{name}-{dcc}"),
        source_name: "local-test".into(),
        source_url: "https://example.invalid/catalog.json".into(),
        install_type: "git".into(),
        install_url: None,
        install_ref: None,
        resolved_commit: None,
        installed_at_ms: 1,
    }
}

#[test]
fn legacy_installed_state_without_target_infers_dcc_target() {
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    let state_path = temp.path().join("installed.json");
    std::fs::write(
        &state_path,
        serde_json::to_string_pretty(&serde_json::json!({
            "packages": [{
                "name": "legacy-tools",
                "dcc": "Maya",
                "version": "0.20.4",
                "path": temp.path().join("maya").join("legacy-tools"),
                "source_name": "official",
                "source_url": "https://example.invalid/marketplace.json",
                "install_type": "git",
                "install_url": null,
                "install_ref": null,
                "installed_at_ms": 1
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let installed = service.list_installed(None).unwrap();
    assert_eq!(installed.count, 1);
    assert_eq!(
        installed.packages[0].target,
        CatalogTarget {
            kind: CatalogTargetKind::Dcc,
            id: "maya".into(),
        }
    );

    service
        .upsert_installed(installed_package("blender-tools", "blender"))
        .unwrap();
    let persisted: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_path).unwrap()).unwrap();
    assert!(
        persisted["packages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|package| package.get("target").is_some())
    );
}

#[test]
fn installed_package_without_target_or_legacy_dcc_is_rejected() {
    let mut package = serde_json::to_value(installed_package("broken-tools", "maya")).unwrap();
    let package = package.as_object_mut().unwrap();
    package.remove("target");
    package.insert("dcc".into(), serde_json::Value::String("  ".into()));

    let error = serde_json::from_value::<InstalledMarketplacePackage>(serde_json::Value::Object(
        package.clone(),
    ))
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("missing field `target` and legacy `dcc` is empty")
    );
}

#[test]
fn resolve_installed_dcc_infers_the_only_matching_host() {
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    service
        .upsert_installed(installed_package("maya-tools", "maya"))
        .unwrap();

    assert_eq!(
        service.resolve_installed_dcc("maya-tools", None).unwrap(),
        "maya"
    );
}

#[test]
fn resolve_installed_dcc_requires_a_host_for_ambiguous_packages() {
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    for dcc in ["maya", "blender"] {
        service
            .upsert_installed(installed_package("shared-tools", dcc))
            .unwrap();
    }

    assert!(matches!(
        service.resolve_installed_dcc("shared-tools", None),
        Err(MarketplaceError::AmbiguousInstalledDcc { name, .. }) if name == "shared-tools"
    ));
}

#[test]
fn ambiguous_installed_dcc_lists_the_hosts_it_is_installed_under() {
    // Uninstall/update rejections must name the selectable hosts exactly like
    // the install path does, otherwise `--dcc` is a guess.
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    for dcc in ["maya", "blender"] {
        service
            .upsert_installed(installed_package("shared-tools", dcc))
            .unwrap();
    }

    let err = service
        .resolve_installed_dcc("shared-tools", None)
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("supported: blender, maya"), "{message}");
    // Same phrasing as the install-side `AmbiguousDcc`.
    assert!(message.contains("pass --dcc"), "{message}");
    assert!(message.contains("targets multiple DCCs"), "{message}");
}

#[test]
fn installed_state_keys_packages_by_name_and_generic_target() {
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    for (kind, id) in [
        (CatalogTargetKind::Game, "the-bazaar"),
        (CatalogTargetKind::Application, "microsoft-excel"),
    ] {
        let mut package = installed_package("shared-profile", "");
        package.target = CatalogTarget {
            kind,
            id: id.to_string(),
        };
        service.upsert_installed(package).unwrap();
    }

    assert_eq!(service.list_installed_for_target(None).unwrap().count, 2);
    assert!(
        service
            .resolve_installed_target("shared-profile", None)
            .is_err()
    );
}

/// Answer exactly one request on `stream` with `body`, then close cleanly.
///
/// The accept loop needs a non-blocking listener so it can observe the stop
/// flag, and on Windows an accepted socket inherits that mode: `read` can
/// return `WouldBlock` before the request bytes arrive. Answering an unread
/// request and then dropping the socket leaves those bytes unread, and closing
/// a socket with unread data makes Windows reset the connection — the client
/// then fails with `WSAECONNABORTED` (10053) or
/// `hyper::Error(Canceled, UnexpectedMessage)` instead of reading the catalog.
///
/// So this reads on a blocking socket until the request header block is
/// complete and only counts the request then, and it drains the socket before
/// closing so the response the client is still reading is never discarded by a
/// reset.
fn serve_catalog_once(mut stream: TcpStream, body: &str, request_count: &AtomicUsize) {
    use std::io::{BufRead, Read, Write};
    use std::net::Shutdown;
    use std::sync::atomic::Ordering;

    let _ = stream.set_nonblocking(false);
    // Bounds both the header read below and the teardown drain.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));

    let mut line = Vec::new();
    let mut headers_complete = false;
    {
        let mut reader = std::io::BufReader::new(&mut stream);
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                // The client closed before finishing its request — nothing to serve.
                Ok(0) => break,
                // A blank line terminates the request header block.
                Ok(_) if matches!(line.as_slice(), b"\r\n" | b"\n") => {
                    headers_complete = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    if !headers_complete {
        return;
    }
    request_count.fetch_add(1, Ordering::AcqRel);

    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    if stream.write_all(response.as_bytes()).is_err() {
        return;
    }
    let _ = stream.flush();

    // `Connection: close` only avoids a reset when the teardown is finished:
    // drop the write side and read until the client closes, so no unread bytes
    // are left to turn our FIN into an RST.
    let _ = stream.shutdown(Shutdown::Write);
    let mut drain = [0_u8; 256];
    while matches!(stream.read(&mut drain), Ok(count) if count > 0) {}
}

#[tokio::test]
async fn outdated_fetches_each_catalog_once() {
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let body = serde_json::json!({
        "version": "1",
        "entries": [
            {
                "name": "forest-assets",
                "description": "Forest assets",
                "dcc": ["blender"],
                "version": "2.0.0"
            },
            {
                "name": "rock-assets",
                "description": "Rock assets",
                "dcc": ["blender"],
                "version": "2.0.0"
            }
        ]
    })
    .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let request_count = Arc::new(AtomicUsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));
    let server_count = request_count.clone();
    let server_stopped = stopped.clone();
    let server = std::thread::spawn(move || {
        while !server_stopped.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if server_stopped.load(Ordering::Acquire) {
                        break;
                    }
                    serve_catalog_once(stream, &body, &server_count);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("catalog test server failed: {error}"),
            }
        }
    });

    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    let source_url = format!("http://{address}/marketplace.json");
    for name in ["forest-assets", "rock-assets"] {
        service
            .upsert_installed(InstalledMarketplacePackage {
                name: name.into(),
                dcc: "blender".into(),
                target: CatalogTarget {
                    kind: CatalogTargetKind::Dcc,
                    id: "blender".into(),
                },
                components: Vec::new(),
                package_format: None,
                version: Some("1.0.0".into()),
                path: temp.path().join(name).display().to_string(),
                source_name: "local-test".into(),
                source_url: source_url.clone(),
                install_type: "git".into(),
                install_url: None,
                install_ref: None,
                resolved_commit: None,
                installed_at_ms: 1,
            })
            .unwrap();
    }

    let result = service.outdated(Some("blender"), Vec::new()).await.unwrap();
    stopped.store(true, Ordering::Release);
    let _ = TcpStream::connect(address);
    server.join().unwrap();

    assert_eq!(result.count, 2);
    assert_eq!(request_count.load(Ordering::Acquire), 1);
}

#[test]
fn pinned_git_revision_marks_unchanged_version_as_outdated() {
    let entry = CatalogEntry {
        name: "test-skill".into(),
        description: "desc".into(),
        dcc: vec!["maya".into()],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec![],
        version: Some("1.0.0".into()),
        min_core_version: None,
        core_requirement: None,
        package: None,
        install: Some(CatalogInstall {
            install_type: "git".into(),
            url: Some("https://example.invalid/skill".into()),
            ref_: Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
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
        }),
        maintainer: None,
        category: None,
        release_notes: None,
        policy: None,
        requires: None,
        icon: None,
        showcase: None,
    };
    let installed = InstalledMarketplacePackage {
        name: "test-skill".into(),
        dcc: "maya".into(),
        target: CatalogTarget {
            kind: CatalogTargetKind::Dcc,
            id: "maya".into(),
        },
        components: Vec::new(),
        package_format: None,
        version: Some("1.0.0".into()),
        path: "/tmp/test".into(),
        source_name: "official".into(),
        source_url: "https://example.invalid/catalog.json".into(),
        install_type: "git".into(),
        install_url: entry
            .install
            .as_ref()
            .and_then(|install| install.url.clone()),
        install_ref: entry
            .install
            .as_ref()
            .and_then(|install| install.ref_.clone()),
        resolved_commit: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        installed_at_ms: 1,
    };

    let (outdated, latest_commit) = is_entry_outdated(Some(&entry), &installed);
    assert!(outdated);
    assert_eq!(
        latest_commit.as_deref(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
}

#[test]
fn immutable_git_commit_only_accepts_full_object_ids() {
    let mut install = CatalogInstall {
        install_type: "git".into(),
        url: Some("https://example.invalid/skill".into()),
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
    };
    assert_eq!(immutable_git_commit(&install), None);
    install.ref_ = Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into());
    assert_eq!(
        immutable_git_commit(&install).as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
}

#[test]
fn git_install_rejects_mutable_ref_before_starting_git() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("checkout");
    let install = CatalogInstall {
        install_type: "git".into(),
        url: Some("https://example.invalid/skill".into()),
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
    };

    let error = install_from_git_command(&install, &destination).unwrap_err();
    assert!(error.to_string().contains("40-character commit"));
    assert!(!destination.exists());
}

#[test]
fn git_install_checks_out_the_declared_commit_detached() {
    fn run_git(repo: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    let source = tempfile::tempdir().unwrap();
    run_git(source.path(), &["init", "--quiet"]);
    run_git(source.path(), &["config", "user.name", "Marketplace Test"]);
    run_git(
        source.path(),
        &["config", "user.email", "marketplace@example.invalid"],
    );
    std::fs::write(source.path().join("SKILL.md"), "first\n").unwrap();
    run_git(source.path(), &["add", "SKILL.md"]);
    run_git(source.path(), &["commit", "--quiet", "-m", "first"]);
    let pinned = run_git(source.path(), &["rev-parse", "HEAD"]);
    std::fs::write(source.path().join("SKILL.md"), "second\n").unwrap();
    run_git(source.path(), &["commit", "--quiet", "-am", "second"]);

    let target_root = tempfile::tempdir().unwrap();
    let destination = target_root.path().join("checkout");
    let install = CatalogInstall {
        install_type: "git".into(),
        url: Some(source.path().display().to_string()),
        ref_: Some(pinned.clone()),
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
    };

    install_from_git_command(&install, &destination).unwrap();
    assert_eq!(
        git_head_commit(&destination).as_deref(),
        Some(pinned.as_str())
    );
    assert_eq!(
        std::fs::read_to_string(destination.join("SKILL.md"))
            .unwrap()
            .trim(),
        "first"
    );
    assert_eq!(run_git(&destination, &["branch", "--show-current"]), "");
}

#[tokio::test]
async fn zip_install_rejects_missing_or_invalid_sha_before_reading_archive() {
    let temp = tempfile::tempdir().unwrap();
    let service = MarketplaceService::new(temp.path().to_path_buf());
    let mut install = CatalogInstall {
        install_type: "zip".into(),
        url: Some(temp.path().join("missing.zip").display().to_string()),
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
    };

    let error = service
        .install_from_zip(&install, &temp.path().join("missing-hash"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("requires SHA-256"));

    install.sha256 = Some("abc123".into());
    let error = service
        .install_from_zip(&install, &temp.path().join("invalid-hash"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("invalid SHA-256"));
}

#[test]
fn archive_verification_accepts_only_the_declared_bytes() {
    let bytes = b"verified marketplace package";
    let expected = service_internals::sha256_hex(bytes);
    verify_archive_sha256(bytes, &expected, "package.zip").unwrap();

    let error = verify_archive_sha256(b"tampered", &expected, "package.zip").unwrap_err();
    assert!(matches!(error, MarketplaceError::HashMismatch { .. }));
}

#[test]
fn core_version_gate_rejects_too_new_or_invalid_requirements() {
    let mut entry = CatalogEntry {
        name: "test-skill".into(),
        description: "desc".into(),
        dcc: vec!["maya".into()],
        targets: vec![],
        url: None,
        issues_url: None,
        tags: vec![],
        version: None,
        min_core_version: Some("999.0.0".into()),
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
    };

    assert!(matches!(
        ensure_entry_installable(&entry),
        Err(MarketplaceError::IncompatibleCoreVersion { .. })
    ));
    entry.min_core_version = Some("not-semver".into());
    assert!(matches!(
        ensure_entry_installable(&entry),
        Err(MarketplaceError::InvalidMinCoreVersion { .. })
    ));
    entry.min_core_version = Some("0.19.0".into());
    assert!(ensure_entry_installable(&entry).is_ok());
    entry.min_core_version = None;
    assert!(ensure_entry_installable(&entry).is_ok());
}

#[test]
fn install_policy_rejects_unavailable_entries() {
    let entry = CatalogEntry {
        name: "retired-skill".into(),
        description: "desc".into(),
        dcc: vec!["maya".into()],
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
        policy: Some(dcc_mcp_catalog::CatalogPolicy {
            installation: "not_available".into(),
            reason: None,
        }),
        requires: None,
        icon: None,
        showcase: None,
    };
    assert!(matches!(
        ensure_entry_installable(&entry),
        Err(MarketplaceError::NotAvailable(name)) if name == "retired-skill"
    ));
}

fn catalog_entry(name: &str, dcc: &[&str]) -> CatalogEntry {
    CatalogEntry {
        name: name.into(),
        description: "desc".into(),
        dcc: dcc.iter().map(|dcc| (*dcc).to_string()).collect(),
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

/// Entry builder for the `dcc` + `targets` combination the catalog schema allows.
fn catalog_entry_with_targets(
    name: &str,
    dcc: &[&str],
    targets: &[(CatalogTargetKind, &str)],
) -> CatalogEntry {
    let mut entry = catalog_entry(name, dcc);
    entry.targets = targets
        .iter()
        .map(|(kind, id)| CatalogTarget {
            kind: *kind,
            id: (*id).to_string(),
        })
        .collect();
    entry
}

#[test]
fn host_neutral_entry_installs_under_any_when_any_is_requested() {
    let entry = catalog_entry("host-neutral", &["any"]);
    assert_eq!(resolve_install_dcc(&entry, Some("any")).unwrap(), "any");
}

#[test]
fn host_neutral_entry_installs_under_any_without_an_explicit_dcc() {
    let entry = catalog_entry("host-neutral", &["any"]);
    assert_eq!(resolve_install_dcc(&entry, None).unwrap(), "any");
}

#[test]
fn host_neutral_entry_uses_the_shared_directory_for_a_concrete_dcc() {
    let entry = catalog_entry("host-neutral", &["any"]);
    assert_eq!(resolve_install_dcc(&entry, Some("Maya")).unwrap(), "any");
}

#[test]
fn multi_host_entry_installs_once_into_the_shared_directory() {
    let entry = catalog_entry("multi-host", &["maya", "blender"]);

    // No --dcc: one install serves every declared host.
    assert_eq!(resolve_install_dcc(&entry, None).unwrap(), "any");
    // `--dcc all` and `--dcc any` ask for the same shared landing spot.
    assert_eq!(resolve_install_dcc(&entry, Some("all")).unwrap(), "any");
    assert_eq!(resolve_install_dcc(&entry, Some("Any")).unwrap(), "any");
    // A concrete host selects the entry but still uses the shared directory.
    assert_eq!(resolve_install_dcc(&entry, Some("blender")).unwrap(), "any");
}

#[test]
fn a_host_named_like_the_shared_alias_keeps_its_own_name() {
    // The catalog owns its host ids, so `all` is only an alias when no host
    // claims the name.
    let entry = catalog_entry("all-host", &["all"]);
    assert_eq!(resolve_install_dcc(&entry, Some("all")).unwrap(), "all");
    assert_eq!(resolve_install_dcc(&entry, None).unwrap(), "all");
}

#[test]
fn host_specific_entry_rejects_a_shared_dcc_request() {
    let entry = catalog_entry("maya-only", &["maya"]);

    for request in ["all", "any"] {
        let err = resolve_install_dcc(&entry, Some(request)).unwrap_err();
        assert!(matches!(err, MarketplaceError::DccMismatch { .. }), "{err}");
        assert!(err.to_string().contains("maya"), "{err}");
    }
    // The entry installs into its own host directory, shared or not.
    assert_eq!(resolve_install_dcc(&entry, None).unwrap(), "maya");
    assert_eq!(resolve_install_dcc(&entry, Some("maya")).unwrap(), "maya");
}

#[test]
fn multi_host_entry_still_rejects_an_unsupported_host() {
    let entry = catalog_entry("multi-host", &["maya", "blender"]);
    let err = resolve_install_dcc(&entry, Some("houdini")).unwrap_err();

    assert!(matches!(err, MarketplaceError::DccMismatch { .. }), "{err}");
    let message = err.to_string();
    assert!(message.contains("maya, blender"), "{message}");
    // The caller already passed --dcc, so asking for it again is a dead end.
    assert!(!message.contains("pass --dcc"), "{message}");
}

#[test]
fn entry_without_any_dcc_reports_that_no_host_is_declared() {
    // "targets multiple DCCs ... (supported: none)" contradicted itself; an
    // entry with no host at all is a different failure from an ambiguous one.
    let entry = catalog_entry("unscoped", &[]);
    let err = resolve_install_dcc(&entry, None).unwrap_err();

    assert!(
        matches!(err, MarketplaceError::NoDeclaredDcc { .. }),
        "{err}"
    );
    let message = err.to_string();
    assert!(message.contains("declares no DCC"), "{message}");
    assert!(!message.contains("targets multiple DCCs"), "{message}");
    assert!(!message.contains("supported: none"), "{message}");
}

#[test]
fn entry_with_only_non_dcc_targets_points_at_the_target_it_does_declare() {
    let entry = catalog_entry_with_targets(
        "app-only",
        &[],
        &[(CatalogTargetKind::Application, "photoshop")],
    );
    let err = resolve_install_dcc(&entry, None).unwrap_err();

    assert!(
        matches!(err, MarketplaceError::NoDeclaredDcc { .. }),
        "{err}"
    );
    let message = err.to_string();
    assert!(message.contains("application:photoshop"), "{message}");
    assert!(message.contains("--target"), "{message}");
}

#[test]
fn dcc_declared_alongside_non_dcc_targets_stays_selectable() {
    // `dcc` and `targets` are independent fields: an entry may declare both.
    // Both must resolve, otherwise the error lists a host the install path
    // then refuses.
    let entry = catalog_entry_with_targets(
        "mixed",
        &["maya"],
        &[(CatalogTargetKind::Application, "photoshop")],
    );

    assert!(entry_targets_dcc(&entry, "maya"));
    assert_eq!(entry_dcc_ids(&entry), vec!["maya".to_string()]);
    assert_eq!(resolve_install_dcc(&entry, Some("maya")).unwrap(), "maya");
    assert_eq!(resolve_install_dcc(&entry, None).unwrap(), "maya");
    // The application target keeps working too.
    assert!(entry_targets(&entry).contains(&CatalogTarget {
        kind: CatalogTargetKind::Application,
        id: "photoshop".into(),
    }));
}

#[test]
fn dcc_declared_alongside_dcc_targets_is_merged_without_duplicates() {
    let entry = catalog_entry_with_targets(
        "merged",
        &["maya", "blender"],
        &[
            (CatalogTargetKind::Dcc, "blender"),
            (CatalogTargetKind::Game, "the-bazaar"),
        ],
    );

    let targets = entry_targets(&entry);
    assert_eq!(
        targets,
        vec![
            CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: "blender".into(),
            },
            CatalogTarget {
                kind: CatalogTargetKind::Game,
                id: "the-bazaar".into(),
            },
            CatalogTarget {
                kind: CatalogTargetKind::Dcc,
                id: "maya".into(),
            },
        ]
    );
    assert_eq!(entry_dcc_ids(&entry), vec!["blender", "maya"]);
}

#[tokio::test]
async fn resolve_install_hit_accepts_a_host_declared_under_dcc_but_not_targets() {
    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let entry = catalog_entry_with_targets(
        "dcc-asset-mixed",
        &["maya"],
        &[(CatalogTargetKind::Application, "photoshop")],
    );
    let catalog = serde_json::json!({ "version": "1", "entries": [entry] });
    fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).unwrap(),
    )
    .unwrap();
    let service = MarketplaceService::new(temp.path().join("root"));

    let hit = service
        .resolve_install_hit(
            "dcc-asset-mixed",
            Some("maya"),
            vec![catalog_path.display().to_string()],
            true,
        )
        .await
        .unwrap();
    assert_eq!(hit.entry.name, "dcc-asset-mixed");
}

#[tokio::test]
async fn resolve_install_hit_reports_dcc_mismatch_instead_of_not_found() {
    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let catalog = serde_json::json!({
        "version": "1",
        "entries": [catalog_entry("dcc-asset-kenney", &["maya", "blender"])],
    });
    fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).unwrap(),
    )
    .unwrap();
    let service = MarketplaceService::new(temp.path().join("root"));

    let err = service
        .resolve_install_hit(
            "dcc-asset-kenney",
            Some("openusd"),
            vec![catalog_path.display().to_string()],
            true,
        )
        .await
        .unwrap_err();

    assert!(matches!(err, MarketplaceError::DccMismatch { .. }), "{err}");
    let message = err.to_string();
    assert!(message.contains("dcc-asset-kenney"), "{message}");
    assert!(message.contains("maya, blender"), "{message}");
    assert!(!message.contains("was not found"), "{message}");
}

#[tokio::test]
async fn install_places_a_host_neutral_entry_in_the_any_directory() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# host neutral\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let entry = serde_json::json!({
        "name": "dcc-mcp-cache-inspector",
        "description": "host neutral entry",
        "dcc": ["any"],
        "install": {
            "type": "path",
            "url": skill_src.display().to_string(),
        },
    });
    let catalog = serde_json::json!({
        "version": "1",
        "entries": [entry],
    });
    fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).unwrap(),
    )
    .unwrap();
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());

    let result = service
        .install(
            "dcc-mcp-cache-inspector".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();

    assert_eq!(result.dcc, "any");
    assert_eq!(
        result.skill_search_path,
        root.join("any").display().to_string()
    );
    assert!(root.join("any").join("dcc-mcp-cache-inspector").is_dir());
}

#[tokio::test]
async fn resolve_install_hit_still_reports_not_found_for_unknown_names() {
    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let catalog = serde_json::json!({
        "version": "1",
        "entries": [catalog_entry("dcc-asset-kenney", &["maya"])],
    });
    fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).unwrap(),
    )
    .unwrap();
    let service = MarketplaceService::new(temp.path().join("root"));

    let err = service
        .resolve_install_hit(
            "does-not-exist",
            None,
            vec![catalog_path.display().to_string()],
            true,
        )
        .await
        .unwrap_err();

    assert!(matches!(err, MarketplaceError::NotFound(_)), "{err}");
}

// ── shared (host-neutral) installs for multi-host entries ────────────────────

/// Build a catalog file with a `path` install pointing at `skill_src`.
fn write_path_catalog(
    catalog_path: &std::path::Path,
    skill_src: &std::path::Path,
    name: &str,
    dcc: &[&str],
) {
    let entry = serde_json::json!({
        "name": name,
        "description": "shared install fixture",
        "dcc": dcc,
        "version": "1.0.0",
        "install": {
            "type": "path",
            "url": skill_src.display().to_string(),
        },
    });
    let catalog = serde_json::json!({ "version": "1", "entries": [entry] });
    fs::write(
        catalog_path,
        serde_json::to_string_pretty(&catalog).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn installing_a_multi_host_entry_with_explicit_host_places_one_shared_copy() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# shared\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_path_catalog(
        &catalog_path,
        &skill_src,
        "dcc-asset-polyhaven",
        &["maya", "blender", "houdini", "3dsmax"],
    );
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());
    let sources = vec![catalog_path.display().to_string()];

    let result = service
        .install(
            "dcc-asset-polyhaven".into(),
            Some("blender".into()),
            sources.clone(),
            false,
            true,
        )
        .await
        .unwrap();

    assert_eq!(result.dcc, "any");
    assert_eq!(
        result.skill_search_path,
        root.join("any").display().to_string()
    );
    assert!(root.join("any").join("dcc-asset-polyhaven").is_dir());
    // One tree, not one copy per declared host.
    for dcc in ["maya", "blender", "houdini", "3dsmax"] {
        assert!(
            !root.join(dcc).exists(),
            "{} should not receive its own copy",
            dcc
        );
    }
    assert!(result.superseded.is_empty());

    // One ledger entry, visible from every declared host.
    assert_eq!(service.list_installed(None).unwrap().count, 1);
    for dcc in ["maya", "blender", "houdini", "3dsmax"] {
        assert_eq!(
            service.list_installed(Some(dcc)).unwrap().count,
            1,
            "{} should resolve the shared install",
            dcc
        );
    }
}

#[tokio::test]
async fn shared_install_reports_the_per_host_copies_it_supersedes() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# shared\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_path_catalog(
        &catalog_path,
        &skill_src,
        "dcc-asset-polyhaven",
        &["maya", "blender"],
    );
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());
    let sources = vec![catalog_path.display().to_string()];

    // Legacy state: one copy per host, as installs before this change produced.
    for dcc in ["maya", "blender"] {
        let path = root.join(dcc).join("dcc-asset-polyhaven");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), "# legacy shared copy\n").unwrap();
        service
            .upsert_installed(InstalledMarketplacePackage {
                name: "dcc-asset-polyhaven".into(),
                dcc: dcc.into(),
                target: CatalogTarget {
                    kind: CatalogTargetKind::Dcc,
                    id: dcc.into(),
                },
                components: Vec::new(),
                package_format: Some(CatalogPackageFormat::Skill),
                version: Some("1.0.0".into()),
                path: path.display().to_string(),
                source_name: "legacy-test".into(),
                source_url: catalog_path.display().to_string(),
                install_type: "path".into(),
                install_url: Some(skill_src.display().to_string()),
                install_ref: None,
                resolved_commit: None,
                installed_at_ms: 1,
            })
            .unwrap();
    }

    let result = service
        .install(
            "dcc-asset-polyhaven".into(),
            Some("all".into()),
            sources,
            false,
            true,
        )
        .await
        .unwrap();

    assert_eq!(result.dcc, "any");
    let mut superseded = result.superseded.clone();
    superseded.sort();
    let expected = vec![
        root.join("blender")
            .join("dcc-asset-polyhaven")
            .display()
            .to_string(),
        root.join("maya")
            .join("dcc-asset-polyhaven")
            .display()
            .to_string(),
    ];
    assert_eq!(superseded, expected);
    // Reporting never deletes: the host-specific copies stay until removed.
    assert!(root.join("maya").join("dcc-asset-polyhaven").is_dir());
}

#[tokio::test]
async fn uninstall_by_host_removes_the_shared_install() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# shared\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_path_catalog(
        &catalog_path,
        &skill_src,
        "dcc-asset-polyhaven",
        &["maya", "blender"],
    );
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());

    service
        .install(
            "dcc-asset-polyhaven".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();

    let result = service.uninstall("dcc-asset-polyhaven", "maya").unwrap();

    assert!(result.uninstalled);
    assert_eq!(result.dcc, "any");
    assert!(!root.join("any").join("dcc-asset-polyhaven").exists());
    assert_eq!(service.list_installed(None).unwrap().count, 0);
}

#[tokio::test]
async fn uninstall_removes_a_skill_bundle_and_its_delivered_skills() {
    let temp = tempfile::tempdir().unwrap();
    let pack = temp.path().join("pack");
    for name in ["maya-first", "maya-second"] {
        let skill = pack.join("skill").join(name);
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), format!("# {name}\n")).unwrap();
    }
    let catalog_path = temp.path().join("marketplace.json");
    fs::write(
        &catalog_path,
        serde_json::to_string(&serde_json::json!({
            "version": "1",
            "entries": [{
                "name": "multi-skill-pack",
                "description": "Multi skill pack",
                "dcc": ["maya"],
                "tags": ["test"],
                "version": "0.1.0",
                "install": {
                    "type": "path",
                    "url": pack.display().to_string(),
                    "skillRoots": ["skill/maya-first"]
                }
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());

    service
        .install(
            "multi-skill-pack".into(),
            Some("maya".into()),
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();
    let bundle = root.join("maya").join(".packages").join("multi-skill-pack");
    assert!(bundle.is_dir());
    assert!(root.join("maya").join("maya-first").is_dir());

    let result = service.uninstall("multi-skill-pack", "maya").unwrap();

    assert!(result.uninstalled);
    assert!(result.removed_files);
    assert!(!bundle.exists(), "bundle directory must be removed");
    assert!(
        !root.join("maya").join("maya-first").exists(),
        "delivered skill must be removed"
    );
    assert_eq!(service.list_installed(None).unwrap().count, 0);
}

#[tokio::test]
async fn shared_install_survives_an_update_lookup() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# shared\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_path_catalog(
        &catalog_path,
        &skill_src,
        "dcc-asset-polyhaven",
        &["maya", "blender"],
    );
    let service = MarketplaceService::new(temp.path().join("root"));
    let sources = vec![catalog_path.display().to_string()];

    // `update` re-resolves the entry with the dcc stored in the ledger (`any`);
    // the host filter must not reject it as a mismatch.
    let hit = service
        .resolve_install_hit("dcc-asset-polyhaven", Some("any"), sources, true)
        .await
        .unwrap();
    assert_eq!(hit.entry.name, "dcc-asset-polyhaven");
}

#[tokio::test]
async fn host_specific_entry_still_installs_into_its_own_directory() {
    let temp = tempfile::tempdir().unwrap();
    let skill_src = temp.path().join("skill-src");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# maya only\n").unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_path_catalog(&catalog_path, &skill_src, "dcc-mcp-maya-skills", &["maya"]);
    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());

    let result = service
        .install(
            "dcc-mcp-maya-skills".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();

    assert_eq!(result.dcc, "maya");
    assert!(root.join("maya").join("dcc-mcp-maya-skills").is_dir());
    assert!(!root.join("any").exists());
}

fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let cursor = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn write_zip_catalog(
    catalog_path: &Path,
    package_name: &str,
    dccs: &[&str],
    zip_url: &str,
    sha256: &str,
) {
    let payload = serde_json::json!({
        "version": "1",
        "entries": [{
            "name": package_name,
            "description": format!("Test zip package {package_name}"),
            "dcc": dccs,
            "version": "1.0.0",
            "install": {
                "type": "zip",
                "url": zip_url,
                "sha256": sha256
            }
        }]
    });
    fs::write(
        catalog_path,
        serde_json::to_string_pretty(&payload).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn git_install_times_out_and_kills_lingering_process() {
    use tokio::io::AsyncReadExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel::<()>();
    let (eof_tx, eof_rx) = tokio::sync::oneshot::channel::<()>();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = accepted_tx.send(());
        let mut buf = [0u8; 512];
        let _ = socket.read(&mut buf).await;
        // Hold open without responding until client (git) is killed.
        let mut drain = [0u8; 64];
        loop {
            match tokio::time::timeout(Duration::from_secs(35), socket.read(&mut drain)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(_)) => {}
            }
        }
        let _ = eof_tx.send(());
    });

    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let payload = serde_json::json!({
        "version": "1",
        "entries": [{
            "name": "maya-slow-git",
            "description": "Slow git repo",
            "dcc": ["maya"],
            "version": "1.0.0",
            "install": {
                "type": "git",
                "url": format!("git://{addr}/slow.git"),
                "ref": commit
            }
        }]
    });
    fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&payload).unwrap(),
    )
    .unwrap();

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone()).with_git_timeout(Duration::from_secs(15));
    let started = std::time::Instant::now();
    let err = service
        .install(
            "maya-slow-git".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "git timeout took too long: {:?}",
        started.elapsed()
    );
    assert!(
        matches!(err, MarketplaceError::CommandFailed(ref msg) if msg.contains("timed out")),
        "unexpected error: {err:?}"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(15), accepted_rx)
            .await
            .is_ok(),
        "git fetch never connected to local test server"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(5), eof_rx)
            .await
            .is_ok(),
        "killed git process did not close remote socket"
    );
    let _ = server.await;
    // Staging directory should have been cleaned up.
    if root.join("maya").exists() {
        let leftover: Vec<_> = fs::read_dir(root.join("maya")).unwrap().collect();
        assert!(leftover.is_empty(), "leftover staging files: {leftover:?}");
    }
}

#[tokio::test]
async fn zip_install_rejects_oversized_content_length_before_buffering() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 512];
        let _ = socket.read(&mut buf).await;
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\nConnection: close\r\n\r\n")
            .await;
    });

    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let fake_sha = service_internals::sha256_hex(b"unused");
    write_zip_catalog(
        &catalog_path,
        "blender-oversized-cl",
        &["blender"],
        &format!("http://{addr}/archive.zip"),
        &fake_sha,
    );

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root).with_max_archive_bytes(512);
    let err = service
        .install(
            "blender-oversized-cl".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, MarketplaceError::Archive(_, ref msg) if msg.contains("max_archive_bytes")),
        "unexpected error: {err:?}"
    );
    let _ = server.await;
}

#[tokio::test]
async fn zip_install_rejects_oversized_chunked_stream_mid_download() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 512];
        let _ = socket.read(&mut buf).await;
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await;
        let chunk = vec![b'x'; 600];
        let header = format!("{:x}\r\n", chunk.len());
        for _ in 0..4 {
            if socket.write_all(header.as_bytes()).await.is_err() {
                break;
            }
            if socket.write_all(&chunk).await.is_err() {
                break;
            }
            if socket.write_all(b"\r\n").await.is_err() {
                break;
            }
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
    });

    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    let fake_sha = service_internals::sha256_hex(b"unused");
    write_zip_catalog(
        &catalog_path,
        "photoshop-oversized-chunked",
        &["photoshop"],
        &format!("http://{addr}/chunked.zip"),
        &fake_sha,
    );

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone()).with_max_archive_bytes(1024);
    let err = service
        .install(
            "photoshop-oversized-chunked".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, MarketplaceError::Archive(_, ref msg) if msg.contains("max_archive_bytes")),
        "unexpected error: {err:?}"
    );
    let _ = server.await;
    if root.join("photoshop").exists() {
        let leftover: Vec<_> = fs::read_dir(root.join("photoshop")).unwrap().collect();
        assert!(leftover.is_empty(), "leftover staging files: {leftover:?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn zip_install_verifies_sha256_and_extracts_streaming_on_single_thread_runtime() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let zip_bytes = build_test_zip(&[("nested-pkg/SKILL.md", b"# Maya Streaming Skill\n")]);
    let sha = service_internals::sha256_hex(&zip_bytes);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let zip_len = zip_bytes.len();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 512];
        let _ = socket.read(&mut buf).await;
        let head =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {zip_len}\r\nConnection: close\r\n\r\n");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&zip_bytes).await.unwrap();
    });

    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_zip_catalog(
        &catalog_path,
        "maya-streaming-zip",
        &["maya"],
        &format!("http://{addr}/pkg.zip"),
        &sha,
    );

    let ticks = Arc::new(AtomicUsize::new(0));
    let ticks_bg = Arc::clone(&ticks);
    let heartbeat = tokio::spawn(async move {
        for _ in 0..5 {
            ticks_bg.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
        }
    });

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());
    let installed = service
        .install(
            "maya-streaming-zip".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();

    heartbeat.await.unwrap();
    server.await.unwrap();
    assert_eq!(ticks.load(Ordering::SeqCst), 5);
    assert!(
        root.join("maya")
            .join("maya-streaming-zip")
            .join("SKILL.md")
            .is_file()
    );
    assert_eq!(installed.name, "maya-streaming-zip");
    assert_eq!(service.list_installed(None).unwrap().count, 1);
}

#[tokio::test]
async fn zip_install_rejects_hash_mismatch_and_cleans_staging() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let zip_bytes = build_test_zip(&[("SKILL.md", b"# Bad Hash\n")]);
    let wrong_sha = "0".repeat(64);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let zip_len = zip_bytes.len();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 512];
        let _ = socket.read(&mut buf).await;
        let head =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {zip_len}\r\nConnection: close\r\n\r\n");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&zip_bytes).await.unwrap();
    });

    let temp = tempfile::tempdir().unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_zip_catalog(
        &catalog_path,
        "houdini-bad-hash",
        &["houdini"],
        &format!("http://{addr}/bad.zip"),
        &wrong_sha,
    );

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());
    let err = service
        .install(
            "houdini-bad-hash".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap_err();
    server.await.unwrap();
    assert!(matches!(err, MarketplaceError::HashMismatch { .. }));
    if root.join("houdini").exists() {
        let leftover: Vec<_> = fs::read_dir(root.join("houdini")).unwrap().collect();
        assert!(leftover.is_empty(), "leftover staging files: {leftover:?}");
    }
}

#[tokio::test]
async fn zip_install_from_local_path_verifies_sha256_and_flattens_archive_root() {
    let zip_bytes = build_test_zip(&[
        ("local-pkg-main/SKILL.md", b"# Local Zip Skill\n"),
        ("local-pkg-main/tools.yaml", b"tools: []\n"),
    ]);
    let sha = service_internals::sha256_hex(&zip_bytes);

    let temp = tempfile::tempdir().unwrap();
    let zip_path = temp.path().join("local-pkg.zip");
    fs::write(&zip_path, &zip_bytes).unwrap();
    let catalog_path = temp.path().join("marketplace.json");
    write_zip_catalog(
        &catalog_path,
        "maya-local-zip",
        &["maya"],
        &zip_path.display().to_string(),
        &sha,
    );

    let root = temp.path().join("root");
    let service = MarketplaceService::new(root.clone());
    let installed = service
        .install(
            "maya-local-zip".into(),
            None,
            vec![catalog_path.display().to_string()],
            false,
            true,
        )
        .await
        .unwrap();

    let package_dir = root.join("maya").join("maya-local-zip");
    assert!(package_dir.join("SKILL.md").is_file());
    assert!(package_dir.join("tools.yaml").is_file());
    assert_eq!(installed.name, "maya-local-zip");
    assert_eq!(service.list_installed(None).unwrap().count, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_marketplace_installs_do_not_corrupt_installed_json() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let service = Arc::new(MarketplaceService::new(root.clone()));

    let dccs = ["maya", "blender", "photoshop", "houdini"];
    let mut handles = Vec::new();
    for i in 0..8usize {
        let svc = Arc::clone(&service);
        let dcc = dccs[i % dccs.len()];
        let pkg_name = format!("{dcc}-concurrent-{i}");
        let skill_src = temp.path().join(format!("src-{i}"));
        fs::create_dir_all(&skill_src).unwrap();
        fs::write(skill_src.join("SKILL.md"), format!("# {pkg_name}\n")).unwrap();
        let catalog_path = temp.path().join(format!("catalog-{i}.json"));
        write_path_catalog(&catalog_path, &skill_src, &pkg_name, &[dcc]);
        let src_str = catalog_path.display().to_string();
        handles.push(tokio::spawn(async move {
            svc.install(pkg_name, None, vec![src_str], false, true)
                .await
        }));
    }

    for h in handles {
        let res = h.await.unwrap().unwrap();
        assert!(res.installed);
    }
    let installed = service.list_installed(None).unwrap();
    assert_eq!(installed.count, 8);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_same_package_installs_do_not_collide_on_staging() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let service = Arc::new(MarketplaceService::new(root.clone()));

    let skill_src = temp.path().join("src-same-pkg");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "# Same Package\n").unwrap();
    let catalog_path = temp.path().join("catalog-same.json");
    write_path_catalog(&catalog_path, &skill_src, "same-pkg", &["maya"]);
    let src_str = catalog_path.display().to_string();

    let barrier = Arc::new(tokio::sync::Barrier::new(6));
    let mut handles = Vec::new();
    for _ in 0..6usize {
        let svc = Arc::clone(&service);
        let src = src_str.clone();
        let b = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            b.wait().await;
            svc.install("same-pkg".into(), None, vec![src], true, true)
                .await
        }));
    }

    for h in handles {
        let res = h
            .await
            .unwrap()
            .expect("concurrent force install of same package must succeed");
        assert!(res.installed);
        assert_eq!(res.name, "same-pkg");
    }

    assert!(
        root.join("maya")
            .join("same-pkg")
            .join("SKILL.md")
            .is_file()
    );
    let installed = service.list_installed(None).unwrap();
    assert_eq!(installed.count, 1);
    assert_eq!(installed.packages[0].name, "same-pkg");
}
