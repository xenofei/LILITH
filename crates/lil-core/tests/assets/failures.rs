//! Restore and sign-off failure paths (CORE-024, CORE-026, CORE-038, CORE-177).

use super::*;

/// Clears the read-only attribute of the sealed file `path` (the fixture writes past the
/// store, as an edit outside the suite would).
#[allow(clippy::disallowed_methods, clippy::permissions_set_readonly_false)]
fn unseal(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions).unwrap();
}

/// Deletes the sealed file `path`, as an edit outside the suite would.
#[allow(clippy::disallowed_methods)]
fn delete_sealed(path: &Path) {
    unseal(path);
    std::fs::remove_file(path).unwrap();
}

/// The handles left in the workspace's staging folder.
fn staging_left(fx: &Fx) -> Vec<std::ffi::OsString> {
    std::fs::read_dir(fx.path(".lilith/staging"))
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default()
}

/// A restore whose Record stage failed is finished by a plain retry: the leftover run is
/// signed off as the version its seal made, with the `restored` reason and event, and nothing
/// is left over.
#[tokio::test] // spec: CORE-177, CORE-038
async fn a_retry_finishes_a_restore_whose_record_failed() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    kite_versions(&fx).await;
    let manifest = manifest_file(&fx.ws, KITE);
    let armed = std::sync::atomic::AtomicBool::new(true);
    fp.on(
        "store.after_seal",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                let mut m = read_json(&manifest);
                m["hashes"]["v1.2.0/stray.png"] = json!(format!("sha256:{}", "0".repeat(64)));
                write_file(
                    &manifest,
                    serde_json::to_string_pretty(&m).unwrap().as_bytes(),
                );
            }
            Ok(())
        }),
    );
    let e = fx.err("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(e.code, "store.hash_conflict", "{e:?}");
    edit_manifest(&fx.ws, KITE, |m| {
        m["hashes"]
            .as_object_mut()
            .unwrap()
            .shift_remove("v1.2.0/stray.png");
    });

    let mut rx = kite_events(&fx).await;
    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "{r}");
    let m = fx.manifest(KITE);
    let newest = status_log(&m).last().cloned().unwrap();
    assert_eq!(
        newest["reason"],
        json!({"code": "restored", "ref": format!("{KITE}@1.0.0")}),
        "{m}"
    );
    let restored: Vec<&Value> = m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["restored_from"] == "1.0.0")
        .collect();
    assert_eq!(restored.len(), 1, "{m}");
    assert_eq!(restored[0]["signed_off"]["version"], "1.2.0", "{m}");
    assert_eq!(open_runs(&m), Vec::<String>::new(), "{m}");
    let orphans = fx.open().await.store.orphans().await.unwrap();
    assert_eq!(orphans, Vec::<WsPath>::new());
    let kinds = kinds_until(&mut rx, "restored", std::time::Duration::from_secs(30)).await;
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("restored"),
        "{kinds:?}"
    );
    fx.shutdown().await;
}

/// A legacy version of an asset with no `approved_version` restores, bumped from its highest
/// version folder, and leaves no extra open run.
#[tokio::test] // spec: CORE-177, CORE-033
async fn a_legacy_version_without_an_approved_version_restores() {
    let lamp = |bump: Option<&str>| {
        let mut args =
            json!({"project": "sketchbook", "asset_id": "prop_signal_lamp", "version": "1.0.0"});
        if let Some(bump) = bump {
            args["bump"] = json!(bump);
        }
        args
    };
    for (bump, want) in [(None, "1.1.0"), (Some("major"), "2.0.0")] {
        let fx = Fx::new();
        let before = open_runs(&fx.manifest("prop_signal_lamp"));
        let r = fx.ok("asset.restore_version", lamp(bump)).await;
        assert_eq!(r["version"], want, "{bump:?}: {r}");
        let m = fx.manifest("prop_signal_lamp");
        assert_eq!(m["approved_version"], want, "{m}");
        assert_eq!(open_runs(&m), before, "{bump:?}: {m}");
        fx.shutdown().await;
    }
}

/// A version whose folder doesn't hold exactly its recorded files is refused before anything
/// is staged or written: a deleted companion, an extra top-level file, an extra `source/`
/// file.
#[tokio::test] // spec: CORE-177, CORE-024
async fn a_version_folder_that_isnt_its_recorded_files_is_refused() {
    for case in ["missing", "extra", "extra source"] {
        let fx = Fx::new();
        kite_versions(&fx).await;
        let old = fx.path(&format!("{KITE_DIR}/v1.0.0"));
        let named = match case {
            "missing" => {
                delete_sealed(&old.join("kite_mask.png"));
                "kite_mask.png"
            }
            "extra" => {
                write_file(&old.join("extra.png"), b"planted");
                "extra.png"
            }
            _ => {
                write_file(&old.join("source").join("extra.txt"), b"planted");
                "source/extra.txt"
            }
        };
        let manifest = manifest_file(&fx.ws, KITE);
        let bytes = std::fs::read(&manifest).unwrap();
        let candidates = tree(&fx.path(&format!("{KITE_DIR}/candidates")));
        let e = fx.err("asset.restore_version", restore_args("1.0.0")).await;
        assert_eq!(e.code, "store.hash_conflict", "{case}: {e:?}");
        assert!(e.message.contains(named), "{case}: {e:?}");
        assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "{case}");
        assert_eq!(
            tree(&fx.path(&format!("{KITE_DIR}/candidates"))),
            candidates,
            "{case}"
        );
        assert!(
            staging_left(&fx).is_empty(),
            "{case}: {:?}",
            staging_left(&fx)
        );
        fx.shutdown().await;
    }
}

/// A record that isn't at the top of its run folder is refused before anything moves, even
/// when it lies outside the run folder.
#[tokio::test] // spec: CORE-026, CORE-024
async fn a_record_outside_the_run_folder_is_refused_before_the_seal() {
    let fx = Fx::new();
    let run = fx.import_run(KITE, "a.png", b"top a").await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &run)["files"][0]["path"] = json!("candidates/r_elsewhere/a.png");
    });
    let file = fx.path(&format!("{KITE_DIR}/candidates/{run}/a.png"));
    write_file(&file, b"edited outside");
    let e = fx
        .err(
            "asset.signoff",
            json!({"project": "sketchbook", "asset_id": KITE, "run_id": run,
                   "files": ["a.png"]}),
        )
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert!(e.message.contains("top of the run folder"), "{e:?}");
    assert!(!fx.path(&format!("{KITE_DIR}/v1.0.0")).exists());
    assert_eq!(std::fs::read(&file).unwrap(), b"edited outside");
    let orphans = fx.open().await.store.orphans().await.unwrap();
    assert_eq!(orphans, Vec::<WsPath>::new());
    fx.shutdown().await;
}

/// A refused restore leaves nothing in the staging folder: an edited sealed file (found while
/// copying) and a deprecated asset.
#[tokio::test] // spec: CORE-177, CORE-038
async fn a_refused_restore_leaves_no_staged_copies() {
    for case in ["edited", "deprecated"] {
        let fx = Fx::new();
        kite_versions(&fx).await;
        if case == "edited" {
            let sealed = fx.path(&format!("{KITE_DIR}/v1.0.0/kite.png"));
            unseal(&sealed);
            write_file(&sealed, b"edited outside");
        } else {
            fx.ok(
                "asset.deprecate",
                json!({"project": "sketchbook", "asset_id": KITE, "deprecated": true}),
            )
            .await;
        }
        let e = fx.err("asset.restore_version", restore_args("1.0.0")).await;
        assert_ne!(e.code, "", "{case}");
        assert!(
            staging_left(&fx).is_empty(),
            "{case}: {:?}",
            staging_left(&fx)
        );
        let orphans = fx.open().await.store.orphans().await.unwrap();
        assert_eq!(orphans, Vec::<WsPath>::new(), "{case}");
        fx.shutdown().await;
    }
}

/// A snapshot that is there but doesn't parse is `manifest.needs_repair` for a restore, and
/// `asset.get_version` still reads the version's files.
#[tokio::test] // spec: CORE-177, APP-141
async fn a_restore_of_a_version_whose_snapshot_doesnt_parse_needs_repair() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let snapshot = fx.path(&format!("{KITE_DIR}/v1.0.0/manifest.snapshot.json"));
    unseal(&snapshot);
    write_file(&snapshot, b"{ not json");
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let e = fx.err("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(e.code, "manifest.needs_repair", "{e:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    assert!(staging_left(&fx).is_empty(), "{:?}", staging_left(&fx));
    let v = fx
        .ok(
            "asset.get_version",
            json!({"project": "sketchbook", "asset_id": KITE, "version": "1.0.0"}),
        )
        .await;
    assert!(v["signed_off"].is_null(), "{v}");
    assert_eq!(v["files"].as_array().unwrap().len(), 3, "{v}");
    fx.shutdown().await;
}

/// `asset.get_version` checks its ids as the other asset tools do.
#[tokio::test] // spec: APP-141
async fn get_version_validates_its_ids() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    for (project, asset) in [
        ("sketchbook", "PROP_KITE"),
        ("sketchbook/assets/prop_kite/v1.0.0", KITE),
    ] {
        let e = fx
            .err(
                "asset.get_version",
                json!({"project": project, "asset_id": asset, "version": "1.0.0"}),
            )
            .await;
        assert_eq!(e.code, "params.invalid", "{project} {asset}: {e:?}");
    }
    fx.shutdown().await;
}

/// An override refuses a file its automatic version holds already, such as a derived file the
/// automatic seal copied.
#[tokio::test] // spec: CORE-052
async fn an_override_refuses_a_file_already_in_the_overridden_version() {
    let fx = Fx::new();
    let r = fx
        .import(
            KITE,
            &[
                ("a.png", b"kite a"),
                ("b.png", b"kite b"),
                ("d.png", b"derived a"),
            ],
        )
        .await;
    let run = r["run_id"].as_str().unwrap().to_string();
    edit_manifest(&fx.ws, KITE, |m| {
        let d = &mut run_mut(m, &run)["files"][2];
        d["role"] = json!("derived");
        d["from"] = json!("a.png");
    });
    fx.signoff(KITE, &run, &["a.png"], json!({})).await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &run)["signed_off"]["by"] = json!("auto");
    });
    let m = fx.manifest(KITE);
    assert!(m["hashes"].get("v1.0.0/d.png").is_some(), "{m}");
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let e = fx
        .err("asset.signoff", override_args(&run, &["d.png"], "1.0.0"))
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert!(e.message.contains("chose already"), "{e:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    fx.shutdown().await;
}
