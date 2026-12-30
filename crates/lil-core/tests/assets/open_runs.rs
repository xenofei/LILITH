//! A restore leaves the other open runs open (CORE-177; Appendix J "Restore as new version"). A run
//! whose files went into an unrecorded seal signs off only as that seal's version, and a sealed
//! folder the manifest doesn't record is no version (CORE-027, CORE-038).

use super::*;

/// Two open runs of the kite beside [`kite_versions`]' 1.0.0 and 1.1.0, as `(newer, older)`:
/// `newer` (`kite_three.png`) targets 1.2.0, the version a restore makes next; `older`
/// (`kite_four.png`) targets 1.1.0, older than that.
async fn two_open_runs(fx: &Fx) -> (String, String) {
    let newer = fx.import_run(KITE, "kite_three.png", b"kite three").await;
    let older = fx.import_run(KITE, "kite_four.png", b"kite four").await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &older)["target_version"] = json!("1.1.0");
    });
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &newer)["target_version"], "1.2.0", "{m}");
    (newer, older)
}

/// Asserts that each of `runs` is in `after` exactly as it was in `before`, open and neither
/// rejected nor pinned, and that no event in `events` names it.
fn assert_left_as_they_were(
    runs: &[&String],
    before: &Value,
    after: &Value,
    events: &[(String, Value)],
) {
    for run in runs {
        let entry = run_of(after, run);
        assert_eq!(entry["status"], "open", "{entry}");
        assert!(entry.get("rejected_at_version").is_none(), "{entry}");
        assert!(entry.get("pinned").is_none_or(|p| p == false), "{entry}");
        assert_eq!(
            entry.to_string(),
            run_of(before, run).to_string(),
            "{run} is rewritten: {after}"
        );
        let (named, folder) = (format!("\"{run}\""), format!("candidates/{run}/"));
        for (topic, data) in events {
            let text = data.to_string();
            assert!(
                !text.contains(&named) && !text.contains(&folder),
                "an event names {run}: {topic} {data}"
            );
        }
    }
}

#[tokio::test] // spec: CORE-177, CORE-032
async fn restore_leaves_two_open_runs_open() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let (newer, older) = two_open_runs(&fx).await;
    let before = fx.manifest(KITE);
    let (mut rx, topic) = kite_and_workspace(&fx).await;

    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "{r}");
    let events = events_through(&mut rx, "restored").await;
    assert_each_announced(&events, &topic);
    // `asset.get` shows both open, and the index counts both as waiting.
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    for run in [&newer, &older] {
        assert_eq!(run_of(&detail, run)["status"], "open", "{run}: {detail}");
    }
    assert_eq!(detail["runs_waiting"], 2, "{detail}");
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "1.2.0", "{m}");
    assert_eq!(open_runs(&m), [newer.clone(), older.clone()], "{m}");
    assert_left_as_they_were(&[&newer, &older], &before, &m, &events);

    // The older one signs off later by the usual rule: the version after the restored one. That
    // plain sign-off rejects the other open run as usual.
    let signed = fx
        .signoff(KITE, &older, &["kite_four.png"], json!({}))
        .await;
    assert_eq!(signed["version"], "1.3.0", "{signed}");
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &older)["status"], "selected", "{m}");
    assert_eq!(m["approved_version"], "1.3.0", "{m}");
    let rejected = run_of(&m, &newer);
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["rejected_at_version"], "1.3.0", "{rejected}");
    fx.shutdown().await;
}

/// The leftover path: a retry that finishes a restore whose Record stage failed (it adopts the
/// run the first attempt left) leaves the other open runs as they are too.
#[tokio::test] // spec: CORE-177, CORE-038
async fn a_retried_restore_leaves_other_open_runs_open() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    kite_versions(&fx).await;
    let (newer, older) = two_open_runs(&fx).await;
    let before = fx.manifest(KITE);
    // After the first seal, a stray `v1.2.0/` key in `hashes`: the Record stage's edit refuses
    // it, and the restore's run is left open with its sealed `v1.2.0/`.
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
    let leftover = open_runs(&fx.manifest(KITE));
    assert_eq!(
        leftover.len(),
        3,
        "the first attempt left its run open: {leftover:?}"
    );

    let (mut rx, topic) = kite_and_workspace(&fx).await;
    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "{r}");
    let events = events_through(&mut rx, "restored").await;
    assert_each_announced(&events, &topic);
    let m = fx.manifest(KITE);
    // The retry adopted the leftover run: one restored run, signed off as 1.2.0.
    let restored: Vec<&Value> = m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["restored_from"] == "1.0.0")
        .collect();
    assert_eq!(restored.len(), 1, "{m}");
    assert_eq!(restored[0]["signed_off"]["version"], "1.2.0", "{m}");
    assert_eq!(open_runs(&m), [newer.clone(), older.clone()], "{m}");
    assert_left_as_they_were(&[&newer, &older], &before, &m, &events);
    fx.shutdown().await;
}

/// A plain `asset.signoff` after a restore still rejects the other open runs for its version
/// and pins those in `keep_runs`.
#[tokio::test] // spec: CORE-032, CORE-177
async fn a_plain_signoff_still_rejects_and_pins_keep_runs() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let (newer, older) = two_open_runs(&fx).await;
    let kept = fx.import_run(KITE, "kite_five.png", b"kite five").await;
    fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    let m = fx.manifest(KITE);
    assert_eq!(
        open_runs(&m),
        [newer.clone(), older.clone(), kept.clone()],
        "{m}"
    );

    let signed = fx
        .signoff(
            KITE,
            &older,
            &["kite_four.png"],
            json!({"keep_runs": [kept]}),
        )
        .await;
    assert_eq!(signed["version"], "1.3.0", "{signed}");
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &older)["status"], "selected", "{m}");
    let rejected = run_of(&m, &newer);
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["rejected_at_version"], "1.3.0", "{rejected}");
    let pinned = run_of(&m, &kept);
    assert_eq!(pinned["status"], "open", "{pinned}");
    assert_eq!(pinned["pinned"], true, "{pinned}");
    assert!(pinned.get("rejected_at_version").is_none(), "{pinned}");
    fx.shutdown().await;
}

/// A `major.minor.patch` value of a manifest, as numbers to compare.
fn semver(v: &Value) -> (u64, u64, u64) {
    let parts: Vec<u64> = v
        .as_str()
        .unwrap_or_else(|| panic!("not a version: {v}"))
        .split('.')
        .map(|p| p.parse().unwrap())
        .collect();
    (parts[0], parts[1], parts[2])
}

/// A restore whose Record stage failed leaves its run open with a sealed, unrecorded `v1.2.0/`; a
/// restore of 1.1.0 with `bump: major` then seals 2.0.0 and leaves that run open. The retry of the
/// first restore must not adopt the leftover (its target is below the approved version): it makes
/// a new run and seals the next version, so the versions only ever go up.
#[tokio::test] // spec: CORE-177, CORE-027, CORE-038
async fn a_retried_restore_never_seals_below_the_approved_version() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    kite_versions(&fx).await;
    let mut seen = vec![fx.manifest(KITE)];
    // After the first seal, a stray `v1.2.0/` key in `hashes`: the Record stage's edit refuses
    // it, and the restore's run is left open with its sealed `v1.2.0/`.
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
    let m = fx.manifest(KITE);
    let leftover = open_runs(&m);
    assert_eq!(leftover.len(), 1, "{m}");
    let leftover = leftover[0].clone();
    assert_eq!(run_of(&m, &leftover)["target_version"], "1.2.0", "{m}");
    assert!(fx.path(&format!("{KITE_DIR}/v1.2.0")).is_dir());
    seen.push(m);

    // A restore of 1.1.0 as a major version: 2.0.0, and the leftover stays open.
    let mut args = restore_args("1.1.0");
    args["bump"] = json!("major");
    let r = fx.ok("asset.restore_version", args).await;
    assert_eq!(r["version"], "2.0.0", "{r}");
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &leftover)["status"], "open", "{m}");
    seen.push(m);

    // The retry of the first restore: a new run, sealed as the version after 2.0.0.
    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "2.1.0", "{r}");
    assert_eq!(r["restored_from"], "1.0.0", "{r}");
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "2.1.0", "{m}");
    let sealed = signed_run(&m, "2.1.0");
    assert_eq!(sealed["restored_from"], "1.0.0", "{m}");
    assert_ne!(sealed["run_id"], leftover.as_str(), "{m}");
    seen.push(m);
    for pair in seen.windows(2) {
        for field in ["approved_version", "version"] {
            assert!(
                semver(&pair[1][field]) >= semver(&pair[0][field]),
                "{field} went down: {} -> {}",
                pair[0][field],
                pair[1][field]
            );
        }
    }
    // The leftover it didn't adopt is as the failed restore left it: open, still targeting
    // 1.2.0, its entry unchanged. `asset.get` answers and shows it so, the index counts it as
    // waiting, and its sealed `v1.2.0/`, which no manifest entry records, is an orphan (listed,
    // never deleted), as any unrecorded seal is.
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    let run = run_of(&detail, &leftover);
    assert_eq!(run["status"], "open", "{run}");
    assert_eq!(run["target_version"], "1.2.0", "{run}");
    assert_eq!(
        run.to_string(),
        run_of(&seen[1], &leftover).to_string(),
        "{detail}"
    );
    assert_eq!(detail["runs_waiting"], 1, "{detail}");
    let orphans = fx.open().await.store.orphans().await.unwrap();
    let orphans: Vec<&str> = orphans.iter().map(WsPath::as_str).collect();
    assert_eq!(orphans, [format!("{KITE_DIR}/v1.2.0")]);
    // A later restore of 1.0.0 again doesn't adopt it either: another new run, the next version.
    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "2.2.0", "{r}");
    let m = fx.manifest(KITE);
    assert_eq!(open_runs(&m), std::slice::from_ref(&leftover), "{m}");
    fx.shutdown().await;
}

/// A leftover is adopted when the asset has no approved version yet: the fixture's legacy
/// `prop_signal_lamp` (a sealed `v1.0.0/`, no `approved_version`). A restore of 1.0.0 whose
/// Record stage fails leaves its run open with a sealed, unrecorded `v1.1.0/`; the retry adopts
/// that run and signs it off as 1.1.0 instead of making a new run as 1.2.0.
#[tokio::test] // spec: CORE-177, CORE-033, CORE-038
async fn a_leftover_is_adopted_when_nothing_is_approved_yet() {
    const LAMP: &str = "prop_signal_lamp";
    let lamp = json!({"project": "sketchbook", "asset_id": LAMP, "version": "1.0.0"});
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    assert!(fx.manifest(LAMP)["approved_version"].is_null());
    // After the first seal, a stray `v1.1.0/` key in `hashes`: the Record stage's edit refuses
    // it, and the restore's run is left open with its sealed `v1.1.0/`.
    let manifest = manifest_file(&fx.ws, LAMP);
    let armed = std::sync::atomic::AtomicBool::new(true);
    fp.on(
        "store.after_seal",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                let mut m = read_json(&manifest);
                m["hashes"]["v1.1.0/stray.png"] = json!(format!("sha256:{}", "0".repeat(64)));
                write_file(
                    &manifest,
                    serde_json::to_string_pretty(&m).unwrap().as_bytes(),
                );
            }
            Ok(())
        }),
    );
    let e = fx.err("asset.restore_version", lamp.clone()).await;
    assert_eq!(e.code, "store.hash_conflict", "{e:?}");
    edit_manifest(&fx.ws, LAMP, |m| {
        m["hashes"]
            .as_object_mut()
            .unwrap()
            .shift_remove("v1.1.0/stray.png");
    });
    let m = fx.manifest(LAMP);
    assert!(m["approved_version"].is_null(), "{m}");
    let leftover = the_restored_run(&m);
    assert_eq!(run_of(&m, &leftover)["status"], "open", "{m}");
    assert_eq!(run_of(&m, &leftover)["target_version"], "1.1.0", "{m}");

    let r = fx.ok("asset.restore_version", lamp).await;
    assert_eq!(r["version"], "1.1.0", "{r}");
    let m = fx.manifest(LAMP);
    assert_eq!(m["approved_version"], "1.1.0", "{m}");
    assert_eq!(
        the_restored_run(&m),
        leftover,
        "one restored run, the leftover: {m}"
    );
    let run = run_of(&m, &leftover);
    assert_eq!(run["status"], "selected", "{run}");
    assert_eq!(run["signed_off"]["version"], "1.1.0", "{run}");
    fx.shutdown().await;
}

/// The id of the one run of `m` restored from 1.0.0.
fn the_restored_run(m: &Value) -> String {
    let restored: Vec<&Value> = m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["restored_from"] == "1.0.0")
        .collect();
    assert_eq!(restored.len(), 1, "{m}");
    restored[0]["run_id"].as_str().unwrap().to_string()
}

/// [`kite_versions`], then a restore of 1.0.0 whose Record stage fails (a stray `v1.2.0/` key in
/// `hashes` after the seal, taken out again after): its run is left open, targeting 1.2.0, and
/// its sealed `v1.2.0/` is recorded nowhere. Returns that run's id.
async fn a_failed_restore(fx: &Fx, fp: &lil_core::store::FailPoints) -> String {
    kite_versions(fx).await;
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
    let m = fx.manifest(KITE);
    let leftover = the_restored_run(&m);
    assert_eq!(run_of(&m, &leftover)["status"], "open", "{m}");
    assert_eq!(run_of(&m, &leftover)["target_version"], "1.2.0", "{m}");
    assert_eq!(m["approved_version"], "1.1.0", "{m}");
    assert!(fx.path(&format!("{KITE_DIR}/v1.2.0")).is_dir());
    leftover
}

/// A restore of 1.1.0 as a major version: 2.0.0.
async fn restore_major(fx: &Fx) {
    let mut args = restore_args("1.1.0");
    args["bump"] = json!("major");
    let r = fx.ok("asset.restore_version", args).await;
    assert_eq!(r["version"], "2.0.0", "{r}");
}

/// The pin (Row 30 (ii)): a plain `asset.signoff` with `bump: major` of the run a failed restore left, after
/// a later approval (2.0.0), is refused before anything is sealed with an answer that names the
/// run and its unrecorded folder and is not to be retried as it is: no new folder, the manifest
/// and every file as they were.
#[tokio::test] // spec: CORE-027, CORE-177, CORE-038
async fn a_stale_leftovers_plain_signoff_is_refused_and_seals_nothing() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let leftover = a_failed_restore(&fx, &fp).await;
    restore_major(&fx).await;
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &leftover)["status"], "open", "{m}");
    let before = (m, tree(&fx.path(KITE_DIR)));

    let e = fx
        .err(
            "asset.signoff",
            json!({"project": "sketchbook", "asset_id": KITE, "run_id": leftover,
                   "takes": [1], "bump": "major"}),
        )
        .await;
    assert_eq!(e.code, "version.exists", "{e:?}");
    assert_eq!(e.retry, lil_protocol::RetryPolicy::AfterResolve, "{e:?}");
    assert!(
        e.message.contains(&format!("`{leftover}`"))
            && e.message.contains(&format!("`{KITE_DIR}/v1.2.0/`")),
        "{}",
        e.message
    );
    assert_eq!((fx.manifest(KITE), tree(&fx.path(KITE_DIR))), before);
    assert!(!fx.path(&format!("{KITE_DIR}/v3.0.0")).exists());
    fx.shutdown().await;
}

/// The other side of the pin: a plain `asset.signoff` of that leftover as its own target (no
/// `bump`, nothing approved past it yet) is not refused: the seal adopts the unrecorded folder
/// (ruling P2b-R31) and the sign-off is recorded as 1.2.0.
#[tokio::test] // spec: CORE-027, CORE-038
async fn a_leftovers_plain_signoff_as_its_target_adopts_the_folder() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let leftover = a_failed_restore(&fx, &fp).await;
    let signed = fx
        .ok(
            "asset.signoff",
            json!({"project": "sketchbook", "asset_id": KITE, "run_id": leftover,
                   "takes": [1]}),
        )
        .await;
    assert_eq!(signed["version"], "1.2.0", "{signed}");
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "1.2.0", "{m}");
    assert_eq!(run_of(&m, &leftover)["status"], "selected", "{m}");
    fx.shutdown().await;
}

/// `asset.get_version` of the same unrecorded `v1.2.0/` is `asset.unknown`, as `asset.get` and
/// a restore answer; a recorded version still reads.
#[tokio::test] // spec: CORE-177, CORE-038
async fn get_version_refuses_an_unrecorded_sealed_folder() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    a_failed_restore(&fx, &fp).await;
    let args = |v: &str| json!({"project": "sketchbook", "asset_id": KITE, "version": v});
    let e = fx.err("asset.get_version", args("1.2.0")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    assert!(e.message.contains("has no version 1.2.0"), "{}", e.message);
    let read = fx.ok("asset.get_version", args("1.1.0")).await;
    assert_eq!(read["version"], "1.1.0", "{read}");
    fx.shutdown().await;
}

/// A sealed `v1.2.0/` that the manifest doesn't record (the seal of a restore whose Record stage
/// failed) is no version: `asset.get` doesn't list it, and `asset.restore_version` of it is
/// `asset.unknown`, also once a later approval would make it restorable as the next version.
/// The folder stays, listed as an orphan.
#[tokio::test] // spec: CORE-177, CORE-038
async fn an_unrecorded_sealed_folder_is_neither_listed_nor_restorable() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    a_failed_restore(&fx, &fp).await;
    let listed = |detail: &Value| -> Vec<String> {
        detail["versions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["version"].as_str().unwrap().to_string())
            .collect()
    };
    let get = json!({"project": "sketchbook", "asset_id": KITE});
    let detail = fx.ok("asset.get", get.clone()).await;
    assert_eq!(listed(&detail), ["1.0.0", "1.1.0"], "{detail}");

    restore_major(&fx).await;
    let detail = fx.ok("asset.get", get).await;
    assert_eq!(listed(&detail), ["1.0.0", "1.1.0", "2.0.0"], "{detail}");
    let before = fx.manifest(KITE);
    let e = fx.err("asset.restore_version", restore_args("1.2.0")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    assert!(e.message.contains("has no version 1.2.0"), "{}", e.message);
    assert_eq!(fx.manifest(KITE), before);
    assert!(!fx.path(&format!("{KITE_DIR}/v2.1.0")).exists());
    let orphans = fx.open().await.store.orphans().await.unwrap();
    let orphans: Vec<&str> = orphans.iter().map(WsPath::as_str).collect();
    assert_eq!(orphans, [format!("{KITE_DIR}/v1.2.0")]);
    fx.shutdown().await;
}

/// The versions `asset.get` lists in `detail`.
fn listed_versions(detail: &Value) -> Vec<String> {
    detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["version"].as_str().unwrap().to_string())
        .collect()
}

/// A manifest that doesn't parse records nothing, so no sealed folder counts as unrecorded (as
/// `Store::orphans` reads it): `asset.get` still lists every version, and `asset.get_version` of
/// one still answers.
#[tokio::test] // spec: CORE-038, CORE-177
async fn a_broken_manifest_leaves_every_sealed_folder_a_version() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    write_file(&manifest_file(&fx.ws, KITE), b"{ not a manifest");
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    assert_eq!(listed_versions(&detail), ["1.0.0", "1.1.0"], "{detail}");
    let read = fx
        .ok(
            "asset.get_version",
            json!({"project": "sketchbook", "asset_id": KITE, "version": "1.0.0"}),
        )
        .await;
    assert_eq!(read["version"], "1.0.0", "{read}");
    fx.shutdown().await;
}

/// The approved version stays a version when no run records its sign-off (a hand edit dropped
/// the run): `asset.get` lists it.
#[tokio::test] // spec: CORE-038
async fn the_approved_version_without_its_run_is_still_listed() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    edit_manifest(&fx.ws, KITE, |m| {
        m["candidate_runs"]
            .as_array_mut()
            .unwrap()
            .retain(|r| r["signed_off"]["version"] != "1.1.0");
    });
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "1.1.0", "{m}");
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    assert_eq!(listed_versions(&detail), ["1.0.0", "1.1.0"], "{detail}");
    fx.shutdown().await;
}

/// A sign-off whose chosen file is missing is refused as unrecorded only when its run's target
/// folder is an unrecorded seal: a run that targets a recorded version (1.1.0, by a hand edit)
/// gets the seal's own answer for the missing file, not `version.exists`.
#[tokio::test] // spec: CORE-027, CORE-038
#[allow(clippy::disallowed_methods)] // the run's file is deleted as an edit outside the suite
async fn a_missing_file_beside_a_recorded_target_is_not_an_unrecorded_seal() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let run = fx.import_run(KITE, "kite.png", b"kite three").await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &run)["target_version"] = json!("1.1.0");
    });
    std::fs::remove_file(fx.path(&format!("{KITE_DIR}/candidates/{run}/kite.png"))).unwrap();
    let e = fx
        .err(
            "asset.signoff",
            json!({"project": "sketchbook", "asset_id": KITE, "run_id": run,
                   "files": ["kite.png"], "bump": "patch"}),
        )
        .await;
    assert_eq!(e.code, "store.io", "{e:?}");
    assert!(!fx.path(&format!("{KITE_DIR}/v1.1.1")).exists());
    fx.shutdown().await;
}

/// `ref.resolve` of the unrecorded `v1.2.0/` a failed restore left is `asset.unknown`, as
/// `asset.get_version` answers; a recorded version still resolves.
#[tokio::test] // spec: CORE-177, CORE-038
async fn ref_resolve_refuses_an_unrecorded_sealed_folder() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    a_failed_restore(&fx, &fp).await;
    let at = |v: &str| json!({"ref": format!("lil://{}/sketchbook/{KITE}@{v}", fx.ws_id())});
    let e = fx.err("ref.resolve", at("1.2.0")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    let r = fx.ok("ref.resolve", at("1.1.0")).await;
    assert_eq!(r["kind"], "sealed", "{r}");
    fx.shutdown().await;
}
