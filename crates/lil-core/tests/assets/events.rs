//! `created`, and every asset event announced on `workspace` (ARCH-032, ARCH-044).

use super::*;

/// The kinds of the events on `topic` in `events`, in order.
fn kinds_on(events: &[(String, Value)], topic: &str) -> Vec<String> {
    events
        .iter()
        .filter(|(t, _)| t == topic)
        .map(|(_, d)| d["kind"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test] // spec: ARCH-044, ARCH-032
async fn import_announces_created_once() {
    let fx = Fx::new();
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    fx.import(KITE, &[("kite.png", b"kite one")]).await;
    let first = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&first, &topic), ["created", "candidate_run"]);
    assert_eq!(first[0], (topic.clone(), json!({"kind": "created"})));
    assert_eq!(
        assert_each_announced(&first, &topic),
        ["created", "candidate_run"]
    );
    // A second import into the same asset announces no `created`.
    fx.import(KITE, &[("kite_two.png", b"kite two")]).await;
    let second = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&second, &topic), ["candidate_run"]);
    assert_eq!(assert_each_announced(&second, &topic), ["candidate_run"]);
    fx.shutdown().await;
}

#[tokio::test] // spec: ARCH-044, ARCH-032
async fn a_link_import_announces_created() {
    let fx = Fx::new();
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    let link = |name: &str, bytes: &[u8]| {
        let source = fx.outside(name, bytes);
        json!({"project": "sketchbook", "asset_id": KITE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "link_external"})
    };
    fx.ok("asset.import", link("kite_ext.png", b"external kite"))
        .await;
    let first = events_through(&mut rx, "manifest").await;
    assert_eq!(kinds_on(&first, &topic), ["created", "manifest"]);
    assert_eq!(
        assert_each_announced(&first, &topic),
        ["created", "manifest"]
    );
    // Neither a second link nor a copy import into it announces `created` again.
    fx.ok(
        "asset.import",
        link("kite_ext_two.png", b"external kite two"),
    )
    .await;
    let second = events_through(&mut rx, "manifest").await;
    assert_eq!(kinds_on(&second, &topic), ["manifest"]);
    assert_eq!(assert_each_announced(&second, &topic), ["manifest"]);
    fx.import(KITE, &[("kite.png", b"kite one")]).await;
    let third = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&third, &topic), ["candidate_run"]);
    assert_eq!(assert_each_announced(&third, &topic), ["candidate_run"]);
    fx.shutdown().await;
}

#[tokio::test] // spec: ARCH-044, ARCH-032, CORE-179
async fn an_inbox_keep_announces_created() {
    const IMPORT_ID: &str = "in_00000000000000c1";
    let bytes: &[u8] = b"a kept comfyui output";
    let fx = Fx::with(|ws| {
        let dir = ws.join("inbox").join(IMPORT_ID);
        write_file(&dir.join("ComfyUI_00001_.png"), bytes);
        let record = json!({
            "import_id": IMPORT_ID, "source": "comfyui_output", "name": "ComfyUI_00001_.png",
            "original": "C:\\comfy\\output\\ComfyUI_00001_.png", "untrusted": true,
            "sha256": sha256_bytes(bytes), "size": bytes.len(),
            "detected_utc": "2026-11-01T09:00:00Z", "media_kind": "image",
            "metadata_state": "none", "state": "new", "state_utc": "2026-11-01T09:00:00Z",
        });
        write_file(
            &dir.join("inbox.json"),
            serde_json::to_string_pretty(&record).unwrap().as_bytes(),
        );
    });
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    let kept = fx
        .ok(
            "inbox.keep",
            json!({"import_id": IMPORT_ID, "project": "sketchbook", "asset_id": KITE,
                   "type": "image"}),
        )
        .await;
    assert!(kept["run_id"].is_string(), "{kept}");
    let events = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&events, &topic), ["created", "candidate_run"]);
    assert_eq!(
        assert_each_announced(&events, &topic),
        ["created", "candidate_run"]
    );
    fx.shutdown().await;
}

#[tokio::test] // spec: ARCH-032
async fn mark_status_and_signoff_reach_workspace() {
    let fx = Fx::new();
    let run = fx.import_run(KITE, "kite.png", b"kite one").await;
    let (mut rx, topic) = kite_and_workspace(&fx).await;

    fx.ok("asset.mark", mark_args(KITE, json!({"rating": 3})))
        .await;
    let marked = events_through(&mut rx, "mark").await;
    assert_eq!(assert_each_announced(&marked, &topic), ["mark"]);

    fx.ok(
        "asset.request_signoff",
        json!({"project": "sketchbook", "asset_id": KITE}),
    )
    .await;
    let requested = events_through(&mut rx, "status").await;
    assert_eq!(assert_each_announced(&requested, &topic), ["status"]);

    fx.signoff(KITE, &run, &["kite.png"], json!({})).await;
    let signed = events_through(&mut rx, "version_sealed").await;
    let changes = assert_each_announced(&signed, &topic);
    assert!(changes.iter().any(|c| c == "version_sealed"), "{changes:?}");
    fx.shutdown().await;
}

/// An import whose commit fails before its manifest edit runs (at `store.after_output`) publishes
/// nothing, and the next import of that asset, which is its first manifest write, publishes
/// `created` first. The edit never runs here, so this can't tell when `created` is published; a
/// failure after the edit ran is
/// `a_failed_first_manifest_write_announces_no_created_and_the_next_import_does`.
#[tokio::test] // spec: ARCH-044, ARCH-032
async fn a_failed_import_announces_nothing_and_the_next_one_announces_created() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    // The first commit fails after its outputs moved, before the manifest is written.
    let armed = std::sync::atomic::AtomicBool::new(true);
    fp.on(
        "store.after_output",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                return Err(std::io::Error::other("a failure before the manifest"));
            }
            Ok(())
        }),
    );
    let source = fx.outside("kite.png", b"kite one");
    fx.err(
        "asset.import",
        json!({"project": "sketchbook", "asset_id": KITE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "copy"}),
    )
    .await;
    assert!(
        !manifest_file(&fx.ws, KITE).exists(),
        "the failed import wrote no manifest"
    );
    // Everything from here on is the second import's: the failed one published nothing
    // before it (`events_through` collects from the subscription's start).
    fx.import(KITE, &[("kite_two.png", b"kite two")]).await;
    let events = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&events, &topic), ["created", "candidate_run"]);
    assert_eq!(
        assert_each_announced(&events, &topic),
        ["created", "candidate_run"]
    );
    fx.shutdown().await;
}

/// A copy import and a link import of the same new asset, run at once, give it exactly one
/// `created`, before its other events; for several assets. This doesn't force the two manifest
/// writes to race (in this test neither re-applies its edit), so it can't catch a flag that a
/// re-applied edit fails to clear; the `…_loses_the_first_manifest_write_…` tests do.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: ARCH-044, ARCH-032
async fn concurrent_copy_and_link_imports_create_each_asset_once() {
    const ASSETS: usize = 8;
    let fx = Arc::new(Fx::new());
    let ids: Vec<String> = (0..ASSETS).map(|n| format!("prop_race_{n}")).collect();
    let topic = |id: &str| format!("asset:lil://{}/sketchbook/{id}", fx.ws_id());
    let mut topics: Vec<String> = ids.iter().map(|id| topic(id)).collect();
    topics.push("workspace".to_string());
    let (tx, mut rx) = tokio::sync::mpsc::channel(1024);
    fx.events.attach(12, tx);
    fx.events.subscribe(12, &topics, &Default::default()).await;

    let mut calls = Vec::new();
    for id in &ids {
        let (copy_fx, copy_id) = (fx.clone(), id.clone());
        calls.push(tokio::spawn(async move {
            let name = format!("{copy_id}.png");
            copy_fx
                .import(&copy_id, &[(name.as_str(), &b"copied"[..])])
                .await;
        }));
        let (link_fx, link_id) = (fx.clone(), id.clone());
        calls.push(tokio::spawn(async move {
            let source = link_fx.outside(&format!("{link_id}_ext.png"), b"linked");
            link_fx
                .ok(
                    "asset.import",
                    json!({"project": "sketchbook", "asset_id": link_id, "type": "image",
                           "files": [source.to_string_lossy()], "mode": "link_external"}),
                )
                .await;
        }));
    }
    for call in calls {
        call.await.expect("both imports succeed");
    }

    // Every call has returned, so every event is queued: read until each asset's
    // `candidate_run` and `manifest` are announced (30 s at most, a failure deadline only).
    let announced = |events: &[(String, Value)], id: &str, change: &str| {
        events.iter().any(|(t, d)| {
            t == "workspace"
                && d == &json!({"kind": "asset_changed", "project": "sketchbook",
                                "asset_id": id, "change": change})
        })
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut events: Vec<(String, Value)> = Vec::new();
    while !ids
        .iter()
        .all(|id| announced(&events, id, "candidate_run") && announced(&events, id, "manifest"))
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "not every import was announced: {events:#?}"
        );
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let t = v["params"]["topic"].as_str().unwrap().to_string();
            events.push((t, v["params"]["data"].clone()));
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    for id in &ids {
        let on = kinds_on(&events, &topic(id));
        assert_eq!(
            on.first().map(String::as_str),
            Some("created"),
            "{id}: {on:?}"
        );
        assert_eq!(
            on.iter().filter(|k| *k == "created").count(),
            1,
            "{id}: {on:?}"
        );
        let mut sorted = on.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            ["candidate_run", "created", "manifest"],
            "{id}: {on:?}"
        );
        // Each of them is announced right after itself.
        for (i, (t, d)) in events.iter().enumerate() {
            if *t == topic(id) {
                let change = d["kind"].as_str().unwrap();
                assert_eq!(
                    events.get(i + 1),
                    Some(&(
                        "workspace".to_string(),
                        json!({"kind": "asset_changed", "project": "sketchbook",
                               "asset_id": id, "change": change})
                    )),
                    "{id}: {events:#?}"
                );
            }
        }
    }
    let Ok(fx) = Arc::try_unwrap(fx) else {
        panic!("the fixture is still shared");
    };
    fx.shutdown().await;
}

/// Hooks `store.replace` to run `fire` once: the first time the kite's manifest temp file is in
/// its folder while the manifest itself is missing, that is, just before the move that would
/// make the kite's first manifest.
fn on_first_manifest_move(
    fx: &Fx,
    fp: &lil_core::store::FailPoints,
    fire: impl Fn() -> std::io::Result<()> + Send + Sync + 'static,
) {
    let dir = fx.ws.join(KITE_DIR);
    let manifest = manifest_file(&fx.ws, KITE);
    let temp = format!(".{KITE}.manifest.json");
    let armed = std::sync::atomic::AtomicBool::new(true);
    fp.on(
        "store.replace",
        Box::new(move || {
            let temp_there = || {
                std::fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| e.file_name().to_string_lossy().starts_with(&temp))
            };
            if armed.load(Ordering::SeqCst)
                && !manifest.exists()
                && temp_there()
                && armed.swap(false, Ordering::SeqCst)
            {
                return fire();
            }
            Ok(())
        }),
    );
}

/// The `creation_uuid` of the kite manifest [`another_writer_first`] writes.
const OTHER_WRITER_UUID: &str = "00000000-0000-4000-8000-0000000000c2";

/// [`on_first_manifest_move`] that plays another writer that gets in first: it writes a new
/// kite manifest, so the import's move finds the manifest there and gets a hash conflict,
/// and the store applies the edit again on that manifest.
fn another_writer_first(fx: &Fx, fp: &lil_core::store::FailPoints) {
    let manifest = manifest_file(&fx.ws, KITE);
    on_first_manifest_move(fx, fp, move || {
        let text = Manifest::new("sketchbook", KITE, "image", OTHER_WRITER_UUID).to_text();
        write_file(&manifest, text.as_bytes());
        Ok(())
    });
}

/// Asserts that the kite's manifest is the other writer's, with the losing edit applied on it.
fn assert_edit_applied_on_the_winner(fx: &Fx) {
    let manifest = read_json(&manifest_file(&fx.ws, KITE));
    assert_eq!(manifest["creation_uuid"], OTHER_WRITER_UUID, "{manifest:#}");
}

/// A copy import whose first manifest write loses to another writer (the hook writes the manifest
/// just before the copy's write moves its temp file in) gets a hash conflict, has its edit applied
/// again on the winner's manifest, and announces no `created`: the winner is an outside write
/// here, so the kite gets none. This fails if the Record stage's `created` flag survives the edit
/// being applied again.
#[tokio::test] // spec: ARCH-044, ARCH-032
async fn a_copy_import_that_loses_the_first_manifest_write_announces_no_created() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    another_writer_first(&fx, &fp);
    fx.import(KITE, &[("kite.png", b"kite one")]).await;
    assert_edit_applied_on_the_winner(&fx);
    let events = events_through(&mut rx, "candidate_run").await;
    let kinds = assert_each_announced(&events, &topic);
    assert!(!kinds.iter().any(|k| k == "created"), "{kinds:?}");
    assert!(kinds.iter().any(|k| k == "candidate_run"), "{kinds:?}");
    fx.shutdown().await;
}

/// A link import whose first manifest write loses to another writer (the hook writes the manifest
/// just before the link's write moves its temp file in) gets a hash conflict, has its edit applied
/// again on the winner's manifest, and announces no `created`. This fails if `link_external`'s
/// flag survives the edit being applied again.
#[tokio::test] // spec: ARCH-044, ARCH-032
async fn a_link_import_that_loses_the_first_manifest_write_announces_no_created() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    another_writer_first(&fx, &fp);
    let source = fx.outside("kite_ext.png", b"external kite");
    fx.ok(
        "asset.import",
        json!({"project": "sketchbook", "asset_id": KITE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "link_external"}),
    )
    .await;
    assert_edit_applied_on_the_winner(&fx);
    let events = events_through(&mut rx, "manifest").await;
    let kinds = assert_each_announced(&events, &topic);
    assert!(!kinds.iter().any(|k| k == "created"), "{kinds:?}");
    fx.shutdown().await;
}

/// A copy import whose first manifest write fails after its edit ran (the edit made the manifest
/// in memory) announces no `created`, and the next import, whose write is the first to land,
/// announces it first. This fails if the Record stage publishes `created` before it knows the
/// commit succeeded.
#[tokio::test] // spec: ARCH-044, ARCH-032
async fn a_failed_first_manifest_write_announces_no_created_and_the_next_import_does() {
    let fp = lil_core::store::FailPoints::none();
    let fx = Fx::build_with(|_| {}, |_| Arc::new(SystemProbe), fp.clone());
    let (mut rx, topic) = kite_and_workspace(&fx).await;
    on_first_manifest_move(&fx, &fp, || {
        Err(std::io::Error::other("the first manifest write fails"))
    });
    let source = fx.outside("kite.png", b"kite one");
    fx.err(
        "asset.import",
        json!({"project": "sketchbook", "asset_id": KITE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "copy"}),
    )
    .await;
    assert!(
        !manifest_file(&fx.ws, KITE).exists(),
        "the failed import wrote no manifest"
    );
    // `events_through` collects from the subscription's start, so this covers the failed
    // import too.
    fx.import(KITE, &[("kite_two.png", b"kite two")]).await;
    let events = events_through(&mut rx, "candidate_run").await;
    assert_eq!(kinds_on(&events, &topic), ["created", "candidate_run"]);
    assert_eq!(
        assert_each_announced(&events, &topic),
        ["created", "candidate_run"]
    );
    fx.shutdown().await;
}
