//! Restore as new version, version detail, and the automatic pick's record and its override
//! (CORE-052, CORE-177, APP-141; P4b-R18, P4b-R38).

use super::*;

/// The files under `dir` by their path inside it, `manifest.snapshot.json` left out.
fn version_tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    tree(dir)
        .into_iter()
        .map(|(p, b)| (p.strip_prefix(dir).unwrap().to_path_buf(), b))
        .filter(|(p, _)| p != Path::new("manifest.snapshot.json"))
        .collect()
}

#[tokio::test] // spec: CORE-177, CORE-156
async fn restore_version_seals_a_copy_as_the_next_version() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let old = fx.path(&format!("{KITE_DIR}/v1.0.0"));
    let before = tree(&old);
    let entries = status_log(&fx.manifest(KITE)).len();
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    fx.events.attach(9, tx);
    let topic = format!("asset:lil://{}/sketchbook/{KITE}", fx.ws_id());
    fx.events
        .subscribe(9, std::slice::from_ref(&topic), &Default::default())
        .await;

    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "a minor bump by default: {r}");
    assert_eq!(r["restored_from"], "1.0.0", "{r}");
    assert!(
        r["ref"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("/sketchbook/{KITE}@1.2.0#sha256="))),
        "{r}"
    );
    assert_handoff(&r);

    // The files, the companion and `source/`, byte-equal and read-only; the old version as
    // it was.
    let new = fx.path(&format!("{KITE_DIR}/v1.2.0"));
    let copied = version_tree(&new);
    assert_eq!(
        copied.keys().cloned().collect::<Vec<_>>(),
        [
            PathBuf::from("kite.png"),
            PathBuf::from("kite_mask.png"),
            Path::new("source").join("kite.kra"),
        ]
    );
    assert_eq!(copied, version_tree(&old));
    for path in tree(&new).keys() {
        assert!(
            std::fs::metadata(path).unwrap().permissions().readonly(),
            "{}",
            path.display()
        );
    }
    assert_eq!(tree(&old), before, "the old version is unchanged");

    // A new run, signed off through the normal path with the old version's takes.
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "1.2.0", "{m}");
    let run = signed_run(&m, "1.2.0");
    assert_eq!(run["restored_from"], "1.0.0", "{run}");
    assert_eq!(run["status"], "selected", "{run}");
    assert_eq!(
        run["selected"],
        json!(["kite.png", "kite_mask.png"]),
        "{run}"
    );
    assert_eq!(run["signed_off"]["takes"], json!([1]), "{run}");
    assert_eq!(
        run["signed_off"]["companions"],
        json!(["kite_mask.png"]),
        "{run}"
    );
    assert_eq!(run["signed_off"]["by"], "cli", "{run}");
    assert_eq!(run["actor"]["kind"], "cli", "{run}");
    assert_eq!(
        m["hashes"]["v1.2.0/source/kite.kra"],
        format!("sha256:{}", sha256_bytes(b"layered source")),
        "{m}"
    );

    // One status-log entry, `restored`.
    let log = status_log(&m);
    assert_eq!(log.len(), entries + 1, "{m}");
    let newest = log.last().unwrap();
    assert_eq!(
        (&newest["from"], &newest["to"], &newest["by"]),
        (&json!("approved"), &json!("approved"), &json!("cli")),
        "{newest}"
    );
    assert_eq!(
        newest["reason"],
        json!({"code": "restored", "ref": format!("{KITE}@1.0.0")}),
        "{newest}"
    );

    // The staging handles were given back.
    let left: Vec<_> = std::fs::read_dir(fx.path(".lilith/staging"))
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "staging still holds {left:?}");

    // The event.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut restored = None;
    while restored.is_none() && tokio::time::Instant::now() < deadline {
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["params"]["data"]["kind"] == "restored" {
                restored = Some(v["params"].clone());
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let restored = restored.expect("a restored event");
    assert_eq!(restored["topic"], topic, "{restored}");
    assert_eq!(
        restored["data"],
        json!({"kind": "restored", "version": "1.2.0", "restored_from": "1.0.0"}),
        "{restored}"
    );
    fx.shutdown().await;
}

/// `restored` goes out once the Record stage has recorded the sign-off: after its
/// `version_sealed`.
#[tokio::test] // spec: CORE-177
async fn restored_goes_out_after_the_version_is_recorded() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let mut rx = kite_events(&fx).await;
    fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    let kinds = kinds_until(&mut rx, "restored", std::time::Duration::from_secs(30)).await;
    let at = |kind: &str| kinds.iter().position(|k| k == kind);
    assert!(
        at("version_sealed").is_some() && at("version_sealed") < at("restored"),
        "{kinds:?}"
    );
    fx.shutdown().await;
}

/// The data of the first event of kind `kind` that reaches `rx` within `wait`, with the kinds
/// before it.
async fn first_of(
    rx: &mut tokio::sync::mpsc::Receiver<String>,
    kind: &str,
    wait: std::time::Duration,
) -> (Option<Value>, Vec<String>) {
    let deadline = tokio::time::Instant::now() + wait;
    let mut kinds = Vec::new();
    while tokio::time::Instant::now() < deadline {
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let data = v["params"]["data"].clone();
            let k = data["kind"].as_str().unwrap_or_default().to_string();
            if k == kind {
                return (Some(data), kinds);
            }
            kinds.push(k);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    (None, kinds)
}

/// A restore that fails once its asset is found says so on the asset's
/// topic, with the version asked for and the error's code only, so an app that lost the call's
/// answer learns it. One that succeeds publishes none.
#[tokio::test] // spec: CORE-177
async fn a_failed_restore_publishes_restore_failed() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let mut rx = kite_events(&fx).await;
    let e = fx.err("asset.restore_version", restore_args("9.9.9")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    let (data, kinds) =
        first_of(&mut rx, "restore_failed", std::time::Duration::from_secs(5)).await;
    assert_eq!(
        data,
        Some(
            json!({"kind": "restore_failed", "version": "9.9.9", "error": {"code": "asset.unknown"}})
        ),
        "{kinds:?}"
    );
    fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    let kinds = kinds_until(&mut rx, "restored", std::time::Duration::from_secs(30)).await;
    assert!(kinds.iter().any(|k| k == "restored"), "{kinds:?}");
    assert!(!kinds.iter().any(|k| k == "restore_failed"), "{kinds:?}");
    fx.shutdown().await;
}

/// A restore whose Record stage fails publishes no `restored`, and `restore_failed` with the
/// Record stage's code.
#[tokio::test] // spec: CORE-177
async fn a_restore_whose_record_fails_publishes_no_restored() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    kite_versions(&fx).await;
    let mut rx = kite_events(&fx).await;
    // After the seal, a stray `v1.2.0/` key in `hashes`: the Record stage's edit refuses it.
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
    let (data, kinds) =
        first_of(&mut rx, "restore_failed", std::time::Duration::from_secs(5)).await;
    assert_eq!(
        data,
        Some(
            json!({"kind": "restore_failed", "version": "1.0.0", "error": {"code": "store.hash_conflict"}})
        ),
        "{kinds:?}"
    );
    let kinds = kinds_until(&mut rx, "restored", std::time::Duration::from_secs(2)).await;
    assert!(!kinds.iter().any(|k| k == "restored"), "{kinds:?}");
    fx.shutdown().await;
}

/// The restore holds the asset's version lock from its staging to its seal: paused while it
/// commits its run, a sign-off of the same asset waits, and runs once the restore is recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: CORE-177, CORE-026
async fn restore_holds_the_version_lock() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Arc::new(Fx::build_with(
        |_| {},
        |_| Arc::new(SystemProbe),
        fp.clone(),
    ));
    kite_versions(&fx).await;
    let waiting = fx.import_run(KITE, "kite.png", b"kite three").await;
    let lock = fx.open().await.store.version_lock("sketchbook", KITE);

    // From here, the first commit (the restore's run) reports whether the lock is held and
    // waits for `go`; every seal reports too.
    let (at_tx, at_rx) = std::sync::mpsc::channel::<bool>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let (at_tx, go_rx) = (Mutex::new(at_tx), Mutex::new(go_rx));
    let armed = std::sync::atomic::AtomicBool::new(true);
    let at_commit = lock.clone();
    fp.on(
        "store.after_output",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                let held = at_commit.try_lock().is_err();
                at_tx.lock().unwrap().send(held).unwrap();
                go_rx.lock().unwrap().recv().unwrap();
            }
            Ok(())
        }),
    );
    let at_seal = Arc::new(Mutex::new(Vec::new()));
    let (seen, at_seal_lock) = (at_seal.clone(), lock.clone());
    fp.on(
        "store.after_seal",
        Box::new(move || {
            seen.lock().unwrap().push(at_seal_lock.try_lock().is_err());
            Ok(())
        }),
    );

    let restore = {
        let fx = fx.clone();
        tokio::spawn(async move { fx.ok("asset.restore_version", restore_args("1.0.0")).await })
    };
    let held =
        tokio::task::spawn_blocking(move || at_rx.recv_timeout(std::time::Duration::from_secs(30)))
            .await
            .unwrap();
    let held = match held {
        Ok(held) => held,
        Err(e) => {
            let result = if restore.is_finished() {
                format!("{:?}", restore.await)
            } else {
                "still running".to_string()
            };
            panic!("the restore never reached its commit ({e}): {result}");
        }
    };
    assert!(held, "the restore commits its run under the version lock");
    let signoff = {
        let fx = fx.clone();
        let run = waiting.clone();
        tokio::spawn(async move {
            fx.call_as(
                CallerKind::Cli,
                true,
                "asset.signoff",
                json!({"project": "sketchbook", "asset_id": KITE, "run_id": run,
                       "files": ["kite.png"]}),
            )
            .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!signoff.is_finished(), "the sign-off waits for the restore");
    go_tx.send(()).unwrap();
    let restored = restore.await.unwrap();
    assert_eq!(restored["version"], "1.2.0", "{restored}");
    // The sign-off ran after the restore was recorded. The restore left the waiting run open
    // (CORE-177), so it signs off as the version after the restored one.
    let signed = match signoff.await.unwrap() {
        Outcome::Ok(out) => out.structured,
        other => panic!("the waiting sign-off should succeed: {other:?}"),
    };
    assert_eq!(signed["version"], "1.3.0", "{signed}");
    let m = fx.manifest(KITE);
    assert_eq!(run_of(&m, &waiting)["status"], "selected", "{m}");
    assert_eq!(m["approved_version"], "1.3.0", "{m}");
    let at_seal = at_seal.lock().unwrap().clone();
    assert_eq!(at_seal, [true, true], "both seals run under the lock");
    drop(lock);
    let Ok(fx) = Arc::try_unwrap(fx) else {
        panic!("the fixture is still shared");
    };
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-177, ARCH-060
async fn restore_copies_trust_records() {
    let fx = Fx::new();
    let first = fx.import_run(KITE, "kite.png", b"kite one").await;
    fx.signoff(KITE, &first, &["kite.png"], json!({})).await;
    let record = json!({"state": "untrusted", "sources": [{"kind": "import", "ref": "kite.png"}]});
    edit_manifest(&fx.ws, KITE, |m| {
        m["trust"] = json!({"v1.0.0/kite.png": record});
    });
    let second = fx.import_run(KITE, "kite.png", b"kite two").await;
    fx.signoff(KITE, &second, &["kite.png"], json!({})).await;

    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "{r}");
    let m = fx.manifest(KITE);
    assert_eq!(m["trust"]["v1.2.0/kite.png"], record, "{m}");
    assert_eq!(m["trust"]["v1.0.0/kite.png"], record, "{m}");
    // Every sign-off's carry: the run's record stays on its path, and goes on to the version
    // (the second import's to v1.1.0, the restored run's to v1.2.0).
    let restored = signed_run(&m, "1.2.0")["run_id"]
        .as_str()
        .unwrap()
        .to_string();
    let keys: BTreeSet<&str> = m["trust"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let second_key = format!("candidates/{second}/kite.png");
    let restored_key = format!("candidates/{restored}/kite.png");
    assert_eq!(
        keys,
        BTreeSet::from([
            "v1.0.0/kite.png",
            second_key.as_str(),
            "v1.1.0/kite.png",
            restored_key.as_str(),
            "v1.2.0/kite.png",
        ]),
        "{m}"
    );
    assert_eq!(m["trust"][&restored_key], record, "{m}");
    fx.shutdown().await;
}

/// A restore flags nothing itself: a version without records gives a version without them,
/// and a trusted one stays trusted.
#[tokio::test] // spec: CORE-177, ARCH-060
async fn a_restore_of_a_trusted_or_unflagged_version_flags_nothing() {
    let fx = Fx::new();
    let first = fx.import_run(KITE, "kite.png", b"kite one").await;
    fx.signoff(KITE, &first, &["kite.png"], json!({})).await;
    let second = fx.import_run(KITE, "kite.png", b"kite two").await;
    fx.signoff(KITE, &second, &["kite.png"], json!({})).await;

    // Never flagged: no record at all.
    edit_manifest(&fx.ws, KITE, |m| {
        m.as_object_mut().unwrap().shift_remove("trust");
    });
    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.2.0", "{r}");
    let m = fx.manifest(KITE);
    assert!(
        m.get("trust")
            .is_none_or(|t| t.as_object().is_some_and(|t| t.is_empty())),
        "{m}"
    );

    // Trusted: the new version's record is the same trusted record.
    let trusted = json!({"state": "trusted", "sources": [{"kind": "import", "ref": "kite.png"}],
                         "marked_trusted": "2027-01-15T08:00:00Z"});
    edit_manifest(&fx.ws, KITE, |m| {
        m["trust"] = json!({"v1.1.0/kite.png": trusted});
    });
    let r = fx.ok("asset.restore_version", restore_args("1.1.0")).await;
    assert_eq!(r["version"], "1.3.0", "{r}");
    let m = fx.manifest(KITE);
    assert_eq!(m["trust"]["v1.3.0/kite.png"], trusted, "{m}");
    let untrusted: Vec<&String> = m["trust"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, r)| r["state"] == "untrusted")
        .map(|(k, _)| k)
        .collect();
    assert!(untrusted.is_empty(), "{m}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-177
async fn restore_of_an_unknown_version_is_asset_unknown() {
    let fx = Fx::new();
    let first = fx.import_run(KITE, "kite.png", b"kite one").await;
    fx.signoff(KITE, &first, &["kite.png"], json!({})).await;
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let candidates = tree(&fx.path(&format!("{KITE_DIR}/candidates")));

    let e = fx.err("asset.restore_version", restore_args("1.1.0")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    let e = fx
        .err(
            "asset.restore_version",
            json!({"project": "sketchbook", "asset_id": "prop_nothing", "version": "1.0.0"}),
        )
        .await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    let e = fx.err("asset.restore_version", restore_args("one")).await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    assert_eq!(
        tree(&fx.path(&format!("{KITE_DIR}/candidates"))),
        candidates
    );
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-177, APP-141, APP-113
async fn get_version_reads_the_snapshot_and_a_legacy_version() {
    let fx = Fx::new();
    kite_versions(&fx).await;
    let get = |asset: &str, version: &str| json!({"project": "sketchbook", "asset_id": asset, "version": version});

    let v = fx.ok("asset.get_version", get(KITE, "1.0.0")).await;
    assert_eq!(v["version"], "1.0.0", "{v}");
    assert!(
        v["ref"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("/sketchbook/{KITE}@1.0.0#sha256="))),
        "{v}"
    );
    assert_eq!(
        v["files"],
        json!([
            {"path": "v1.0.0/kite.png", "sha256": sha256_bytes(b"kite one"),
             "media_kind": "image", "primary": true},
            {"path": "v1.0.0/kite_mask.png", "sha256": sha256_bytes(b"mask one"),
             "media_kind": "image", "primary": false},
            {"path": "v1.0.0/source/kite.kra", "sha256": sha256_bytes(b"layered source"),
             "media_kind": "other", "primary": false},
        ]),
        "{v}"
    );
    assert_eq!(v["companions"], json!(["kite_mask.png"]), "{v}");
    assert_eq!(v["signed_off"]["version"], "1.0.0", "{v}");
    assert_eq!(v["signed_off"]["by"], "cli", "{v}");
    assert_eq!(v["signed_off"]["takes"], json!([1]), "{v}");
    assert!(v.get("restored_from").is_none(), "{v}");
    assert!(v["inputs"].is_array(), "{v}");
    assert!(v.get("recipe").is_some(), "{v}");
    // The import's `untrusted` records, carried to the version by its sign-off (ARCH-060).
    let trust = v["trust"].as_object().unwrap();
    assert_eq!(
        trust.keys().collect::<Vec<_>>(),
        ["v1.0.0/kite.png", "v1.0.0/kite_mask.png"],
        "{v}"
    );
    assert!(trust.values().all(|r| r["state"] == "untrusted"), "{v}");

    // A restored version names what it was restored from.
    fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    let v = fx.ok("asset.get_version", get(KITE, "1.2.0")).await;
    assert_eq!(v["restored_from"], "1.0.0", "{v}");
    assert_eq!(v["files"][0]["path"], "v1.2.0/kite.png", "{v}");
    assert_eq!(v["files"][0]["primary"], true, "{v}");

    // A legacy version: its files and hashes only.
    let v = fx
        .ok("asset.get_version", get("prop_signal_lamp", "1.0.0"))
        .await;
    let lamp = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "v1.0.0/prop_signal_lamp.png")
        .unwrap_or_else(|| panic!("no prop_signal_lamp.png: {v}"))
        .clone();
    assert_eq!(
        lamp["sha256"], "4564ff7231849624a5b632fff8c1e3e0219d4fb8612ef1bb83263001079c2772",
        "{v}"
    );
    assert_eq!(lamp["primary"], false, "{v}");
    assert_eq!(v["files"].as_array().unwrap().len(), 5, "{v}");
    assert!(v["signed_off"].is_null(), "{v}");
    assert_eq!(v["companions"], json!([]), "{v}");

    // An unknown version, or asset.
    let e = fx.err("asset.get_version", get(KITE, "9.0.0")).await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    let e = fx
        .err("asset.get_version", get("prop_nothing", "1.0.0"))
        .await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    fx.shutdown().await;
}

/// `asset.get_version`'s `inputs` are the snapshot's own and then its run's, once per ref.
#[tokio::test] // spec: CORE-177, APP-141
async fn get_version_lists_the_snapshot_and_run_inputs_once() {
    let fx = Fx::new();
    let run = fx.import_run(KITE, "kite.png", b"kite one").await;
    edit_manifest(&fx.ws, KITE, |m| {
        m["inputs"] = json!([{"ref": "chr_paper_crane@1.0.0", "role": "reference"}]);
        run_mut(m, &run)["inputs"] = json!([
            {"ref": "chr_paper_crane@1.0.0", "role": "style"},
            {"ref": "prop_signal_lamp@1.0.0", "role": "reference"},
        ]);
    });
    fx.signoff(KITE, &run, &["kite.png"], json!({})).await;
    let v = fx
        .ok(
            "asset.get_version",
            json!({"project": "sketchbook", "asset_id": KITE, "version": "1.0.0"}),
        )
        .await;
    assert_eq!(
        v["inputs"],
        json!([
            {"ref": "chr_paper_crane@1.0.0", "role": "reference"},
            {"ref": "prop_signal_lamp@1.0.0", "role": "reference"},
        ]),
        "{v}"
    );
    fx.shutdown().await;
}

#[test] // spec: CORE-052
fn auto_pick_records_why() {
    let f = |name: &str, seed: Option<i64>| CandidateFile {
        path: format!("candidates/r_1/{name}"),
        seed,
        role: "candidate".into(),
        ..Default::default()
    };
    let files = [
        f("a.png", Some(30)),
        f("b.png", Some(10)),
        f("c.png", Some(20)),
    ];
    // Two gates; `b.png` fails `alpha`.
    let gates = |n: &str| {
        let alpha = if n == "b.png" { Gate::Fail } else { Gate::Pass };
        vec![
            ("size".to_string(), Gate::Pass),
            ("alpha".to_string(), alpha),
        ]
    };
    let candidate = |file: &str, alpha: Gate, vision: Option<(f64, &str)>| AutoPickCandidate {
        file: file.to_string(),
        gates: vec![
            ("size".to_string(), Gate::Pass),
            ("alpha".to_string(), alpha),
        ],
        vision_score: vision.map(|(s, _)| s),
        vision_reason: vision.map(|(_, r)| r.to_string()),
    };

    // No vision review: the lowest seed among the files passing every gate.
    let pick = auto_pick(&files, None, &gates).expect("a pick");
    assert_eq!(
        pick,
        AutoPick {
            picked: "c.png".to_string(),
            reason: AutoPickReason::LowestSeed,
            candidates: vec![
                candidate("a.png", Gate::Pass, None),
                candidate("b.png", Gate::Fail, None),
                candidate("c.png", Gate::Pass, None),
            ],
        }
    );

    // A vision review: the best score among the passing files, each candidate with its score
    // and the review's reason.
    let vision: BTreeMap<String, (f64, String)> = [
        ("a.png", 0.9, "clean edges"),
        ("b.png", 0.95, "best colour"),
        ("c.png", 0.4, "blurred"),
    ]
    .into_iter()
    .map(|(n, s, r)| (n.to_string(), (s, r.to_string())))
    .collect();
    let pick = auto_pick(&files, Some(&vision), &gates).expect("a pick");
    assert_eq!(
        pick,
        AutoPick {
            picked: "a.png".to_string(),
            reason: AutoPickReason::VisionScore,
            candidates: vec![
                candidate("a.png", Gate::Pass, Some((0.9, "clean edges"))),
                candidate("b.png", Gate::Fail, Some((0.95, "best colour"))),
                candidate("c.png", Gate::Pass, Some((0.4, "blurred"))),
            ],
        }
    );
    // Nothing passes: no pick.
    let all_fail = |_: &str| vec![("size".to_string(), Gate::Fail)];
    assert_eq!(auto_pick(&files, Some(&vision), &all_fail), None);
}

/// The kite's run with `a.png` and `b.png`, `a.png` signed off as `v1.0.0` and that sign-off
/// made automatic as `auto_approve` will record it (no tool signs off as `auto`; the sign-off path
/// with `auto` is `pipeline::signoff`'s unit tests): `by: auto`, `via` and its pick. Returns the
/// run id.
async fn auto_signed_kite(fx: &Fx) -> String {
    let r = fx
        .import(KITE, &[("a.png", b"kite a"), ("b.png", b"kite b")])
        .await;
    let run = r["run_id"].as_str().unwrap().to_string();
    fx.signoff(KITE, &run, &["a.png"], json!({})).await;
    // The watcher records the snapshot edit below in `human_edits` a moment later and then
    // publishes `human_edit` on the kite's topic: follow it from before the edit. Reading the
    // manifest in a loop instead can meet the moment the core replaces it (no file there).
    const WATCHER_CLIENT: u64 = 13;
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    fx.events.attach(WATCHER_CLIENT, tx);
    let topic = format!("asset:lil://{}/sketchbook/{KITE}", fx.ws_id());
    fx.events
        .subscribe(
            WATCHER_CLIENT,
            std::slice::from_ref(&topic),
            &Default::default(),
        )
        .await;
    let auto = |m: &mut Value| {
        let signed = &mut run_mut(m, &run)["signed_off"];
        signed["by"] = json!("auto");
        signed["via"] = json!({"rule": "auto_approve:image"});
        signed["auto_pick"] = json!({
            "picked": "a.png", "reason": "lowest_seed",
            "candidates": [{"file": "a.png", "gates": {"size": "pass"}},
                           {"file": "b.png", "gates": {"size": "pass"}}],
        });
    };
    edit_manifest(&fx.ws, KITE, auto);
    // An automatic sign-off writes the same record into its version's snapshot.
    edit_snapshot(fx, "1.0.0", auto);
    // Wait until the watcher has recorded that edit (its `human_edit` comes after the manifest
    // edit is written), so no test sees the manifest change under it.
    let snapshot = "v1.0.0/manifest.snapshot.json";
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let line = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("the watcher never recorded the snapshot edit")
            .expect("the event channel stays open");
        let v: Value = serde_json::from_str(&line).unwrap();
        let data = &v["params"]["data"];
        if v["params"]["topic"] == topic.as_str()
            && data["kind"] == "human_edit"
            && data["path"] == snapshot
        {
            break;
        }
    }
    fx.events.unsubscribe(WATCHER_CLIENT, &[topic]);
    let m = fx.manifest(KITE);
    assert!(
        m["human_edits"]
            .as_array()
            .is_some_and(|edits| edits.iter().any(|e| e["path"] == snapshot)),
        "{m}"
    );
    run
}

/// Edits the snapshot sealed as `version` of the kite, read-only again after (the fixture
/// stands in for a sign-off the tools can't make, so it writes past the store).
#[allow(clippy::disallowed_methods, clippy::permissions_set_readonly_false)]
fn edit_snapshot(fx: &Fx, version: &str, edit: impl FnOnce(&mut Value)) {
    let path = fx.path(&format!("{KITE_DIR}/v{version}/manifest.snapshot.json"));
    let mut snapshot = read_json(&path);
    edit(&mut snapshot);
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(&path, permissions.clone()).unwrap();
    write_file(
        &path,
        serde_json::to_string_pretty(&snapshot).unwrap().as_bytes(),
    );
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();
}

#[tokio::test] // spec: CORE-052
async fn override_signs_off_a_file_of_the_closed_auto_run() {
    let fx = Fx::new();
    let run = auto_signed_kite(&fx).await;
    let v1 = tree(&fx.path(&format!("{KITE_DIR}/v1.0.0")));
    let entries = status_log(&fx.manifest(KITE)).len();

    let r = fx
        .ok("asset.signoff", override_args(&run, &["b.png"], "1.0.0"))
        .await;
    assert_eq!(r["version"], "1.1.0", "the next version: {r}");
    assert_eq!(
        std::fs::read(fx.path(&format!("{KITE_DIR}/v1.1.0/b.png"))).unwrap(),
        b"kite b"
    );
    assert_eq!(
        tree(&fx.path(&format!("{KITE_DIR}/v1.0.0"))),
        v1,
        "the automatic version is unchanged"
    );
    let m = fx.manifest(KITE);
    assert_eq!(m["approved_version"], "1.1.0", "{m}");
    let signed = &run_of(&m, &run)["signed_off"];
    assert_eq!(signed["version"], "1.1.0", "{signed}");
    assert_eq!(signed["by"], "cli", "{signed}");
    assert_eq!(
        signed["overrides_auto_pick"],
        json!({"version": "1.0.0", "picked": "a.png"}),
        "{signed}"
    );
    assert_eq!(run_of(&m, &run)["selected"], json!(["b.png"]), "{m}");
    let log = status_log(&m);
    assert_eq!(log.len(), entries + 1, "{m}");
    let newest = log.last().unwrap();
    assert_eq!(
        (&newest["from"], &newest["to"], &newest["by"]),
        (&json!("approved"), &json!("approved"), &json!("cli")),
        "{newest}"
    );
    // The automatic sign-off's record stays in its version's snapshot.
    let v = fx
        .ok(
            "asset.get_version",
            json!({"project": "sketchbook", "asset_id": KITE, "version": "1.0.0"}),
        )
        .await;
    assert_eq!(v["signed_off"]["version"], "1.0.0", "{v}");
    assert_eq!(v["signed_off"]["by"], "auto", "{v}");
    assert_eq!(v["signed_off"]["auto_pick"]["picked"], "a.png", "{v}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-052
async fn an_override_of_an_already_selected_file_is_refused() {
    let fx = Fx::new();
    let run = auto_signed_kite(&fx).await;
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let e = fx
        .err("asset.signoff", override_args(&run, &["a.png"], "1.0.0"))
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    assert!(!fx.path(&format!("{KITE_DIR}/v1.1.0")).exists());
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-052
async fn overrides_of_a_non_auto_version_is_params_invalid() {
    let fx = Fx::new();
    let r = fx
        .import(KITE, &[("a.png", b"kite a"), ("b.png", b"kite b")])
        .await;
    let run = r["run_id"].as_str().unwrap().to_string();
    fx.signoff(KITE, &run, &["a.png"], json!({})).await;
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    // A sign-off by `cli`, and a version nothing signed off.
    for version in ["1.0.0", "2.0.0"] {
        let e = fx
            .err("asset.signoff", override_args(&run, &["b.png"], version))
            .await;
        assert_eq!(e.code, "params.invalid", "{version}: {e:?}");
    }
    let e = fx
        .err("asset.signoff", override_args(&run, &["b.png"], "one"))
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-052, CORE-026
async fn other_closed_runs_stay_refused() {
    let fx = Fx::new();
    // Two runs: the first's `a.png` is signed off automatically, which rejects the second.
    let r = fx
        .import(KITE, &[("a.png", b"kite a"), ("b.png", b"kite b")])
        .await;
    let first = r["run_id"].as_str().unwrap().to_string();
    let second = fx.import_run(KITE, "c.png", b"kite c").await;
    fx.signoff(KITE, &first, &["a.png"], json!({})).await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &first)["signed_off"]["by"] = json!("auto");
    });
    assert_eq!(run_of(&fx.manifest(KITE), &second)["status"], "rejected");
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();

    // The rejected run, with or without `overrides`, and the automatic run without it: today's
    // refusal.
    for args in [
        override_args(&second, &["c.png"], "1.0.0"),
        json!({"project": "sketchbook", "asset_id": KITE, "run_id": second, "files": ["c.png"]}),
        json!({"project": "sketchbook", "asset_id": KITE, "run_id": first, "files": ["b.png"]}),
    ] {
        let e = fx.err("asset.signoff", args.clone()).await;
        assert_eq!(e.code, "asset.unknown", "{args}: {e:?}");
    }
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    fx.shutdown().await;
}

/// A version signed off by takes of a run whose files have no `take` (an import, numbered by
/// P4b-R3's rule) restores with the same take numbers: the second of two, and the second and
/// third of three, whose numbers would otherwise shift in a run holding only those files.
#[tokio::test] // spec: CORE-177
async fn restore_of_a_version_signed_off_by_later_takes() {
    let fx = Fx::new();
    let by_takes = |run: &str, takes: Value| json!({"project": "sketchbook", "asset_id": KITE, "run_id": run, "takes": takes});
    let r = fx
        .import(KITE, &[("a.png", b"kite a"), ("b.png", b"kite b")])
        .await;
    let run = r["run_id"].as_str().unwrap().to_string();
    let signed = fx.ok("asset.signoff", by_takes(&run, json!([2]))).await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");

    let r = fx.ok("asset.restore_version", restore_args("1.0.0")).await;
    assert_eq!(r["version"], "1.1.0", "{r}");
    let restored = version_tree(&fx.path(&format!("{KITE_DIR}/v1.1.0")));
    assert_eq!(
        restored,
        BTreeMap::from([(PathBuf::from("b.png"), b"kite b".to_vec())])
    );
    let m = fx.manifest(KITE);
    let signed = &signed_run(&m, "1.1.0")["signed_off"];
    assert_eq!(signed["takes"], json!([2]), "{m}");

    // Three takes, the second and third chosen.
    let r = fx
        .import(
            KITE,
            &[
                ("c.png", b"kite c"),
                ("d.png", b"kite d"),
                ("e.png", b"kite e"),
            ],
        )
        .await;
    let run = r["run_id"].as_str().unwrap().to_string();
    let signed = fx.ok("asset.signoff", by_takes(&run, json!([2, 3]))).await;
    assert_eq!(signed["version"], "1.2.0", "{signed}");
    let r = fx.ok("asset.restore_version", restore_args("1.2.0")).await;
    assert_eq!(r["version"], "1.3.0", "{r}");
    let restored = version_tree(&fx.path(&format!("{KITE_DIR}/v1.3.0")));
    assert_eq!(
        restored,
        BTreeMap::from([
            (PathBuf::from("d.png"), b"kite d".to_vec()),
            (PathBuf::from("e.png"), b"kite e".to_vec()),
        ])
    );
    let m = fx.manifest(KITE);
    let run = signed_run(&m, "1.3.0");
    assert_eq!(run["signed_off"]["takes"], json!([2, 3]), "{run}");
    assert_eq!(run["selected"], json!(["d.png", "e.png"]), "{run}");
    fx.shutdown().await;
}

/// After an override the automatic version is still a recorded version: no orphan in
/// `Store::orphans` or `project.status`, not legacy in `asset.get`, and a second override of it
/// is refused for what it is.
#[tokio::test] // spec: CORE-052, CORE-038
async fn an_override_keeps_the_automatic_version_recorded() {
    let fx = Fx::new();
    let run = auto_signed_kite(&fx).await;
    fx.ok("asset.signoff", override_args(&run, &["b.png"], "1.0.0"))
        .await;

    let orphans = fx.open().await.store.orphans().await.unwrap();
    assert_eq!(orphans, Vec::<WsPath>::new());
    let status = fx
        .ok("project.status", json!({"project": "sketchbook"}))
        .await;
    assert_eq!(status["orphans"], json!([]), "{status}");
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    let v1 = detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["version"] == "1.0.0")
        .unwrap_or_else(|| panic!("{detail}"));
    // This holds through the snapshot; `an_overridden_version_without_its_snapshot_is_not_legacy`
    // pins the override's own record.
    assert_eq!(v1["legacy"], false, "{detail}");

    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let e = fx
        .err("asset.signoff", override_args(&run, &["a.png"], "1.0.0"))
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert!(
        e.message.contains("overridden already") && e.message.contains("1.1.0"),
        "{e:?}"
    );
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes, "nothing written");
    fx.shutdown().await;
}

/// A version an override names (`signed_off.overrides_auto_pick.version`) is recorded, so it
/// isn't legacy even without its `manifest.snapshot.json`.
#[tokio::test] // spec: CORE-052, CORE-033
async fn an_overridden_version_without_its_snapshot_is_not_legacy() {
    let fx = Fx::new();
    let run = auto_signed_kite(&fx).await;
    fx.ok("asset.signoff", override_args(&run, &["b.png"], "1.0.0"))
        .await;
    remove_snapshot(&fx, "1.0.0");
    let detail = fx
        .ok(
            "asset.get",
            json!({"project": "sketchbook", "asset_id": KITE}),
        )
        .await;
    let v1 = detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["version"] == "1.0.0")
        .unwrap_or_else(|| panic!("{detail}"));
    assert_eq!(v1["legacy"], false, "{detail}");
    fx.shutdown().await;
}

/// Removes the snapshot sealed as `version` of the kite (the fixture writes past the store).
#[allow(clippy::disallowed_methods, clippy::permissions_set_readonly_false)]
fn remove_snapshot(fx: &Fx, version: &str) {
    let path = fx.path(&format!("{KITE_DIR}/v{version}/manifest.snapshot.json"));
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(&path, permissions).unwrap();
    std::fs::remove_file(&path).unwrap();
}

/// A run the automatic sign-off rejected keeps that sign-off's date for its 90 days, though
/// the override replaced the run's record of it (the date is read from the version's
/// snapshot).
#[tokio::test] // spec: CORE-032, CORE-052
async fn a_run_rejected_by_an_overridden_signoff_keeps_its_date() {
    let fx = Fx::new();
    let r = fx
        .import(KITE, &[("a.png", b"kite a"), ("b.png", b"kite b")])
        .await;
    let first = r["run_id"].as_str().unwrap().to_string();
    let second = fx.import_run(KITE, "c.png", b"kite c").await;
    fx.signoff(KITE, &first, &["a.png"], json!({})).await;
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &first)["signed_off"]["by"] = json!("auto");
    });
    assert_eq!(
        run_of(&fx.manifest(KITE), &second)["rejected_at_version"],
        "1.0.0"
    );
    fx.ok("asset.signoff", override_args(&first, &["b.png"], "1.0.0"))
        .await;
    // The override was signed off long after the automatic sign-off.
    edit_manifest(&fx.ws, KITE, |m| {
        run_mut(m, &first)["signed_off"]["date"] = json!("2099-01-01");
    });

    let store = fx.open().await.store.clone();
    // The fixture's clock doesn't move: every sign-off here is on its first day.
    let start = FakeClock::new()
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let due = i64::try_from(start).unwrap() + (lil_core::store::REJECTED_KEEP_DAYS + 1) * 86_400;
    let report = store.maintenance(due).await.unwrap();
    let rejected = format!("{KITE_DIR}/candidates/{second}");
    assert_eq!(
        report
            .runs_trashed
            .iter()
            .map(WsPath::as_str)
            .collect::<Vec<_>>(),
        [rejected.as_str()],
        "{report:?}"
    );
    fx.shutdown().await;
}

/// The check before the seal finds the chosen file's record by its full path: a nested file
/// of the same bare name listed first doesn't stand in for it.
#[tokio::test] // spec: CORE-026
async fn a_nested_namesake_listed_first_does_not_block_the_seal() {
    let fx = Fx::new();
    let run = fx.import_run(KITE, "a.png", b"top a").await;
    let run_dir = fx.path(&format!("{KITE_DIR}/candidates/{run}"));
    write_file(&run_dir.join("sub").join("a.png"), b"nested a");
    edit_manifest(&fx.ws, KITE, |m| {
        let files = run_mut(m, &run)["files"].as_array_mut().unwrap();
        files.insert(
            0,
            json!({"path": format!("candidates/{run}/sub/a.png"), "role": "candidate",
                   "sha256": sha256_bytes(b"nested a")}),
        );
    });
    // A bare `a.png` is ambiguous here: the top-level file is named by its path.
    let signed = fx
        .signoff(KITE, &run, &[&format!("candidates/{run}/a.png")], json!({}))
        .await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");
    assert_eq!(
        version_tree(&fx.path(&format!("{KITE_DIR}/v1.0.0"))),
        BTreeMap::from([(PathBuf::from("a.png"), b"top a".to_vec())])
    );
    fx.shutdown().await;
}

/// A seal takes only files at the top of the run folder: a nested file is refused before anything
/// moves, a bare name two files share is ambiguous, and the top-level file's path seals it.
#[tokio::test] // spec: CORE-026
async fn only_files_at_the_top_of_the_run_folder_are_signed_off() {
    let fx = Fx::new();
    let run = fx.import_run(KITE, "a.png", b"top a").await;
    let run_dir = fx.path(&format!("{KITE_DIR}/candidates/{run}"));
    write_file(&run_dir.join("sub").join("a.png"), b"nested a");
    edit_manifest(&fx.ws, KITE, |m| {
        let files = run_mut(m, &run)["files"].as_array_mut().unwrap();
        files.push(
            json!({"path": format!("candidates/{run}/sub/a.png"), "role": "candidate",
                          "sha256": lil_schema::sha256_hex(b"nested a")}),
        );
    });
    let manifest = manifest_file(&fx.ws, KITE);
    let bytes = std::fs::read(&manifest).unwrap();
    let files = tree(&run_dir);

    for name in ["sub/a.png", "a.png"] {
        let e = fx
            .err(
                "asset.signoff",
                json!({"project": "sketchbook", "asset_id": KITE, "run_id": run,
                       "files": [name]}),
            )
            .await;
        assert_eq!(e.code, "params.invalid", "{name}: {e:?}");
        assert_eq!(
            std::fs::read(&manifest).unwrap(),
            bytes,
            "{name}: nothing written"
        );
        assert_eq!(tree(&run_dir), files, "{name}: nothing moved");
        assert!(!fx.path(&format!("{KITE_DIR}/v1.0.0")).exists(), "{name}");
    }

    let signed = fx
        .signoff(KITE, &run, &[&format!("candidates/{run}/a.png")], json!({}))
        .await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");
    assert_eq!(
        version_tree(&fx.path(&format!("{KITE_DIR}/v1.0.0"))),
        BTreeMap::from([(PathBuf::from("a.png"), b"top a".to_vec())])
    );
    assert_eq!(
        std::fs::read(run_dir.join("sub").join("a.png")).unwrap(),
        b"nested a"
    );
    fx.shutdown().await;
}
