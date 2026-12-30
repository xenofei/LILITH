//! `trash.restore {to}` (CORE-037, ARCH-125, CORE-157; P4b-R39): a whole asset restored under
//! another name, the redirect it writes or leaves out, who is told of it, and what refuses it.

use super::*;

/// A restore under another name while another asset answers to the old name tells the old name's
/// topic nothing: the live asset there didn't move. The new name's topic and `workspace` hear of
/// the move as when the old name is free.
#[tokio::test] // spec: ARCH-032, CORE-037
async fn a_restore_under_another_name_tells_a_live_old_name_nothing() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let entry_id = fx.trash_ok(CRANE).await;
    let source = fx.env.root().join("sources").join("new_crane.png");
    write_file(&source, b"a new crane");
    fx.ok(
        "asset.import",
        json!({"project": P4, "asset_id": CRANE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "copy"}),
    )
    .await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    fx.events.attach(9, tx);
    let old = format!("asset:lil://{}/{P4}/{CRANE}", fx.ws_id());
    let new = format!("asset:lil://{}/{P4}/{ORIGAMI}", fx.ws_id());
    let workspace = "workspace".to_string();
    fx.events
        .subscribe(
            9,
            &[old.clone(), new.clone(), workspace.clone()],
            &Default::default(),
        )
        .await;
    fx.ok(
        "trash.restore",
        json!({"entry_id": entry_id, "to": ORIGAMI}),
    )
    .await;
    // A fence after the call: every event it published comes before it.
    fx.events
        .publish_marker("workspace", json!({"kind": "fence"}));
    let mut seen: Vec<(String, Value)> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !seen.iter().any(|(_, d)| d["kind"] == "fence") {
        assert!(tokio::time::Instant::now() < deadline, "{seen:#?}");
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let topic = v["params"]["topic"].as_str().unwrap().to_string();
            seen.push((topic, v["params"]["data"].clone()));
        }
        tokio::task::yield_now().await;
    }
    let on = |t: &str| -> Vec<Value> {
        seen.iter()
            .filter(|(topic, d)| topic == t && d["kind"] != "fence")
            .map(|(_, d)| d.clone())
            .collect()
    };
    assert!(
        !on(&old).iter().any(|d| d["kind"] == "moved"),
        "the live old name was told it moved: {seen:#?}"
    );
    let moved = json!({"kind": "moved", "from": format!("{P4}/{CRANE}"),
                       "to": format!("{P4}/{ORIGAMI}")});
    assert_eq!(on(&new), std::slice::from_ref(&moved), "{seen:#?}");
    assert_eq!(
        on(&workspace),
        [
            json!({"kind": "asset_changed", "project": P4, "asset_id": ORIGAMI,
                "change": "moved"})
        ],
        "{seen:#?}"
    );
    let live = fx.ok("asset.get", trash_args(CRANE)).await;
    assert_eq!(live["asset_id"], CRANE, "{live}");
    fx.shutdown().await;
}

/// The same with a copy of the asset itself (same creation UUID) put back at the old place after
/// the trash: a live asset answers to the old name, so its topic is told nothing; the new name's
/// topic gets its `moved`.
#[tokio::test] // spec: ARCH-032, CORE-037
async fn a_restore_beside_a_same_uuid_copy_tells_the_old_name_nothing() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let aside = fx.env.root().join("aside").join(CRANE);
    explorer_copy(&asset_path(&fx.ws, CRANE), &aside);
    let entry_id = fx.trash_ok(CRANE).await;
    explorer_copy(&aside, &asset_path(&fx.ws, CRANE));
    fx.reconcile().await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    fx.events.attach(9, tx);
    let old = format!("asset:lil://{}/{P4}/{CRANE}", fx.ws_id());
    let new = format!("asset:lil://{}/{P4}/{ORIGAMI}", fx.ws_id());
    fx.events
        .subscribe(9, &[old.clone(), new.clone()], &Default::default())
        .await;
    fx.ok(
        "trash.restore",
        json!({"entry_id": entry_id, "to": ORIGAMI}),
    )
    .await;
    fx.events.publish_marker(&new, json!({"kind": "fence"}));
    let mut seen: Vec<(String, Value)> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !seen.iter().any(|(_, d)| d["kind"] == "fence") {
        assert!(tokio::time::Instant::now() < deadline, "{seen:#?}");
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let topic = v["params"]["topic"].as_str().unwrap().to_string();
            seen.push((topic, v["params"]["data"].clone()));
        }
        tokio::task::yield_now().await;
    }
    let on = |t: &str| -> Vec<Value> {
        seen.iter()
            .filter(|(topic, d)| topic == t && d["kind"] != "fence")
            .map(|(_, d)| d.clone())
            .collect()
    };
    assert_eq!(on(&old), Vec::<Value>::new(), "{seen:#?}");
    let moved = json!({"kind": "moved", "from": format!("{P4}/{CRANE}"),
                       "to": format!("{P4}/{ORIGAMI}")});
    assert_eq!(on(&new), std::slice::from_ref(&moved), "{seen:#?}");
    fx.shutdown().await;
}

/// Plan 4c follow-up (Row 31): a restore under another name beside a live folder at the old
/// name that holds the asset's own creation UUID (a copy put back after the trash) writes no
/// redirect from the old name: old refs keep reaching that folder, the result's warning says
/// no redirect was added (without naming the old name as where they keep reaching), and the
/// old name's topic gets no `moved`. The rule is meant to be wider than this case: a live
/// asset with the same creation UUID that old refs reach through a redirect chain is the same
/// asset still live, and keeps them too (`OldRefs::SameAsset`).
#[tokio::test] // spec: ARCH-125, CORE-037
async fn a_restore_beside_a_same_uuid_folder_writes_no_redirect() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let aside = fx.env.root().join("aside").join(CRANE);
    explorer_copy(&asset_path(&fx.ws, CRANE), &aside);
    let entry_id = fx.trash_ok(CRANE).await;
    explorer_copy(&aside, &asset_path(&fx.ws, CRANE));
    fx.reconcile().await;
    let before = fx.redirects();
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    fx.events.attach(9, tx);
    let old = format!("asset:lil://{}/{P4}/{CRANE}", fx.ws_id());
    fx.events
        .subscribe(9, std::slice::from_ref(&old), &Default::default())
        .await;
    let restored = fx
        .ok(
            "trash.restore",
            json!({"entry_id": entry_id, "to": ORIGAMI}),
        )
        .await;
    fx.events.publish_marker(&old, json!({"kind": "fence"}));
    assert_eq!(fx.redirects(), before, "no redirect from the old name");
    assert_eq!(
        restored["warnings"],
        json!([format!(
            "No redirect from {P4}/{CRANE} was added for the restored asset."
        )]),
        "{restored}"
    );
    let mut seen: Vec<Value> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !seen.iter().any(|d| d["kind"] == "fence") {
        assert!(tokio::time::Instant::now() < deadline, "{seen:#?}");
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            seen.push(v["params"]["data"].clone());
        }
        tokio::task::yield_now().await;
    }
    assert!(!seen.iter().any(|d| d["kind"] == "moved"), "{seen:#?}");
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(r["asset_id"], CRANE, "{r}");
    fx.shutdown().await;
}

/// P4b-R39, CORE-037: `trash.restore {to}` of a whole asset restores it under the free id,
/// renames its manifest and sets its `asset_id`, re-applies read-only, and appends one redirect
/// from the old id (`by` the caller), so old refs reach it.
#[tokio::test] // spec: CORE-037, ARCH-125, CORE-157
async fn restore_to_a_free_id_renames_the_manifest_and_redirects_the_old_id() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let before = tree(&asset_path(&fx.ws, CRANE));
    let entry_id = fx.trash_ok(CRANE).await;
    let restored = fx
        .ok(
            "trash.restore",
            json!({"entry_id": entry_id, "to": ORIGAMI}),
        )
        .await;
    assert_eq!(restored["path"], format!("projects/{P4}/assets/{ORIGAMI}"));
    let origami = asset_path(&fx.ws, ORIGAMI);
    assert!(!asset_path(&fx.ws, CRANE).exists());
    assert!(!origami.join(format!("{CRANE}.manifest.json")).exists());
    let manifest = read_json_file(&origami.join(format!("{ORIGAMI}.manifest.json")));
    assert_eq!(manifest["asset_id"], ORIGAMI);
    assert_eq!(manifest["project"], P4);
    let after = tree(&origami);
    for (rel, sha) in before.iter().filter(|(rel, _)| rel.starts_with("v1.0.0/")) {
        assert!(
            after.contains(&(rel.clone(), sha.clone())),
            "{rel}: {after:?}"
        );
        assert!(read_only(&ws_file(&origami, rel)), "{rel} is sealed again");
    }
    let redirects = fx.redirects().expect("registry/redirects.yaml");
    assert_eq!(redirects.matches("- from:").count(), 1, "{redirects}");
    assert!(
        redirects.contains(&format!("from: {P4}/{CRANE}")),
        "{redirects}"
    );
    assert!(
        redirects.contains(&format!("to: {P4}/{ORIGAMI}")),
        "{redirects}"
    );
    assert!(redirects.contains("by: cli"), "{redirects}");

    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(r["asset_id"], ORIGAMI, "{r}");
    assert_eq!(r["redirected_from"], json!([format!("{P4}/{CRANE}")]));
    let detail = fx.ok("asset.get", trash_args(ORIGAMI)).await;
    assert!(detail["repair"].is_null(), "not a moved folder: {detail}");
    assert!(fx.trash_entries().await.is_empty());
    let needs = fx.status_needs_repair().await;
    assert!(
        needs
            .iter()
            .all(|n| !n.contains(ORIGAMI) && !n.contains("redirects")),
        "{needs:?}"
    );
    fx.shutdown().await;
}

/// CORE-037: without `to`, a taken original id is `trash.restore_conflict`; nothing is
/// replaced and the entry stays.
#[tokio::test] // spec: CORE-037, ARCH-058
async fn restore_without_to_onto_a_taken_id_conflicts() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let entry_id = fx.trash_ok(CRANE).await;
    let source = fx.env.root().join("sources").join("new_crane.png");
    write_file(&source, b"a new crane");
    fx.ok(
        "asset.import",
        json!({"project": P4, "asset_id": CRANE, "type": "image",
               "files": [source.to_string_lossy()], "mode": "copy"}),
    )
    .await;
    let new_crane = tree(&asset_path(&fx.ws, CRANE));
    let e = fx
        .err("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    assert_eq!(e.code, "trash.restore_conflict", "{e:?}");
    assert_eq!(
        tree(&asset_path(&fx.ws, CRANE)),
        new_crane,
        "nothing replaced"
    );
    assert_eq!(fx.trash_entries().await.len(), 1, "the entry stays");
    fx.shutdown().await;
}

/// CORE-037: `to` naming a taken asset id is `trash.restore_conflict`, and nothing is replaced
/// or written (no redirect); a `to` that isn't an asset id is `params.invalid`. The entry stays.
/// `to` naming the asset's own id is a plain restore; a `to` for a path inside an asset folder
/// is `params.invalid`.
#[tokio::test] // spec: CORE-037, ARCH-125
async fn restore_to_a_taken_name_conflicts_and_replaces_nothing() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let lamp = tree(&asset_path(&fx.ws, LAMP));
    let entry_id = fx.trash_ok(CRANE).await;
    let e = fx
        .err("trash.restore", json!({"entry_id": entry_id, "to": LAMP}))
        .await;
    assert_eq!(e.code, "trash.restore_conflict", "{e:?}");
    assert_eq!(tree(&asset_path(&fx.ws, LAMP)), lamp, "nothing replaced");
    assert!(fx.redirects().is_none(), "no redirect written");
    for bad in ["Chr_Upper", "a/b", "..", ""] {
        let e = fx
            .err("trash.restore", json!({"entry_id": entry_id, "to": bad}))
            .await;
        assert_eq!(e.code, "params.invalid", "{bad}: {e:?}");
    }
    assert_eq!(fx.trash_entries().await.len(), 1, "the entry stays");
    assert!(fx.redirects().is_none());
    // `to` naming its own id is a plain restore: no redirect to itself.
    let back = fx
        .ok("trash.restore", json!({"entry_id": entry_id, "to": CRANE}))
        .await;
    assert_eq!(back["path"], format!("projects/{P4}/assets/{CRANE}"));
    assert!(fx.redirects().is_none(), "no redirect");

    // Something inside an asset folder is restored only under its own name.
    let inside = format!("projects/{P4}/assets/{LAMP}/prompts/signal_lamp.txt");
    let trashed = fx.ok("test.trash", json!({ "path": inside })).await;
    let entry_id = trashed["entry_id"].as_str().unwrap();
    let e = fx
        .err(
            "trash.restore",
            json!({"entry_id": entry_id, "to": "other.txt"}),
        )
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert!(
        !ws_file(
            &fx.ws,
            &format!("projects/{P4}/assets/{LAMP}/prompts/other.txt")
        )
        .exists()
    );
    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    assert!(ws_file(&fx.ws, &inside).exists());
    fx.shutdown().await;
}

/// A `trash.restore {to}` round trip makes a redirect loop (A → B, then B → A); once the asset is
/// trashed again, both names answer `asset.trashed` with the newest entry instead of `cycle`, and
/// neither needs repair. A live name resolves to itself.
#[tokio::test] // spec: ARCH-125, CORE-037, CORE-157
async fn a_restore_round_trip_then_a_trash_answers_asset_trashed() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let first = fx.trash_ok(CRANE).await;
    fx.ok("trash.restore", json!({"entry_id": first, "to": ORIGAMI}))
        .await;
    let second = fx.trash_ok(ORIGAMI).await;
    fx.ok("trash.restore", json!({"entry_id": second, "to": CRANE}))
        .await;
    // Live again under its first name: it resolves to itself, through no redirect.
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(r["asset_id"], CRANE, "{r}");
    assert_eq!(r["redirected_from"], json!([]), "{r}");
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(ORIGAMI) }))
        .await;
    assert_eq!(r["asset_id"], CRANE, "{r}");

    let third = fx.trash_ok(CRANE).await;
    for name in [CRANE, ORIGAMI] {
        let e = fx
            .err("ref.resolve", json!({ "ref": fx.sealed(name) }))
            .await;
        assert_eq!(e.code, "asset.trashed", "{name}: {e:?}");
        assert_eq!(e.data.unwrap()["entry_id"], third.as_str(), "{name}");
    }
    let needs = fx.status_needs_repair().await;
    assert!(
        needs
            .iter()
            .all(|n| !n.starts_with("registry/redirects.yaml")),
        "{needs:?}"
    );
    // Restored once more: live, itself.
    fx.ok("trash.restore", json!({ "entry_id": third })).await;
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(
        (r["asset_id"].clone(), r["redirected_from"].clone()),
        (json!(CRANE), json!([]))
    );
    fx.shutdown().await;
}

/// P4b-R34: a `trash.restore {to}` cut short after the folder moved and the redirect was appended
/// (a crash before the manifest edit) leaves a `moved` asset, and `asset.accept_move` finishes it
/// without a second redirect.
#[tokio::test] // spec: CORE-037, CORE-154, ARCH-125
async fn a_restore_to_cut_short_is_finished_by_accept_move_without_a_second_redirect() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        // The state the crash leaves: the folder under its new id, the manifest as it was, and
        // the redirect step (1) appended.
        explorer_rename(&asset_path(ws, CRANE), &asset_path(ws, ORIGAMI));
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:\n  - from: {P4}/{CRANE}\n    to: {P4}/{ORIGAMI}\n    moved_utc: 2027-01-15T08:00:00Z\n    by: user\n"
            )
            .as_bytes(),
        );
    })
    .await;
    let detail = fx.ok("asset.get", trash_args(ORIGAMI)).await;
    assert_eq!(detail["repair"]["kind"], "moved", "{detail}");
    let done = fx.ok("asset.accept_move", trash_args(ORIGAMI)).await;
    assert_eq!(done["redirect"]["from"], format!("{P4}/{CRANE}"), "{done}");
    let redirects = fx.redirects().unwrap();
    assert_eq!(
        redirects.matches("- from:").count(),
        1,
        "no second redirect: {redirects}"
    );
    let origami = asset_path(&fx.ws, ORIGAMI);
    assert_eq!(
        read_json_file(&origami.join(format!("{ORIGAMI}.manifest.json")))["asset_id"],
        ORIGAMI
    );
    fx.shutdown().await;
}

/// The accept-move refusal for a name in the trash says to restore that entry or empty it.
/// Restoring it puts the older asset back at its name, and the moved folder then shows as a copy.
#[tokio::test] // spec: CORE-154, CORE-157, ARCH-125
async fn the_accept_move_refusal_advice_holds_after_asset_trash() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        // A copy of the crane (same creation UUID) under another folder name.
        explorer_copy(&asset_path(ws, CRANE), &asset_path(ws, ORIGAMI));
        explorer_rename(
            &asset_path(ws, ORIGAMI).join(format!("{CRANE}.manifest.json")),
            &asset_path(ws, ORIGAMI).join(format!("{ORIGAMI}.manifest.json")),
        );
    })
    .await;
    let entry_id = fx.trash_ok(CRANE).await;
    fx.reconcile().await;
    assert_eq!(
        fx.ok("asset.get", trash_args(ORIGAMI)).await["repair"]["kind"],
        "moved"
    );
    let e = fx.err("asset.accept_move", trash_args(ORIGAMI)).await;
    assert_eq!(e.code, "repair.not_needed", "{e:?}");
    assert!(
        e.message
            .contains(&format!("in the trash (entry {entry_id})"))
            && e.message
                .contains("Restoring that entry with trash.restore puts")
            && e.message.contains("wait until the trash purges the entry")
            && !e.message.contains("empty trash entry"),
        "{}",
        e.message
    );
    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    fx.reconcile().await;
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(
        (r["asset_id"].clone(), r["redirected_from"].clone()),
        (json!(CRANE), json!([]))
    );
    let copy = fx.ok("asset.get", trash_args(ORIGAMI)).await;
    assert_eq!(copy["repair"]["kind"], "copy", "{copy}");
    assert_eq!(copy["repair"]["other"], format!("{P4}/{CRANE}"), "{copy}");
    fx.shutdown().await;
}

/// A resource restored under a new id while its payload is held (Defender, Search) is
/// `store.busy` after the store's retries, and nothing changes: no new file, the entry still in
/// the trash. Once released, the restore finishes and the entry is gone, so no later restore can
/// make the resource twice.
#[tokio::test(start_paused = true)] // spec: CORE-037, ARCH-074
async fn a_held_payload_makes_a_restore_with_a_new_id_busy_and_keeps_the_entry() {
    let ws = workspace();
    let store = ws.store();
    let original = "library/resources/swatch/res_dawn.json";
    write_file(
        &ws.file(original),
        b"{\n  \"schema_version\": 1,\n  \"kind\": \"swatch\",\n  \"id\": \"res_dawn\"\n}\n",
    );
    let record = store.trash(&p(original), "resource.delete").await.unwrap();
    let rewrite: lil_core::store::RestoreRewrite = Arc::new(|bytes: &[u8]| {
        Ok(String::from_utf8(bytes.to_vec())
            .unwrap()
            .replace("res_dawn", "res_dusk")
            .into_bytes())
    });
    let payload = entry_dir(&ws, &record)
        .join("payload")
        .join("res_dawn.json");
    let holder = HandleHolder::hold(&payload, Share::Read);
    let refused = store
        .trash_restore_to(
            &record.entry_id,
            Some("res_dusk.json"),
            Some(rewrite.clone()),
            Writer::Other,
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, StoreError::Busy(_)), "{refused:?}");
    assert!(
        !ws.exists("library/resources/swatch/res_dusk.json"),
        "nothing written"
    );
    assert_eq!(
        store.trash_list().await.unwrap().len(),
        1,
        "the entry stays"
    );
    holder.release();

    let restored = store
        .trash_restore_to(
            &record.entry_id,
            Some("res_dusk.json"),
            Some(rewrite),
            Writer::Other,
        )
        .await
        .unwrap();
    assert_eq!(restored.as_str(), "library/resources/swatch/res_dusk.json");
    assert!(
        ws.read("library/resources/swatch/res_dusk.json")
            .ends_with(b"\"res_dusk\"\n}\n")
    );
    assert!(
        store.trash_list().await.unwrap().is_empty(),
        "the entry is gone"
    );
    assert!(matches!(
        store
            .trash_restore_to(&record.entry_id, None, None, Writer::Other)
            .await,
        Err(StoreError::TrashUnknown(_))
    ));
    assert!(!ws.exists(original), "never restored twice");
}

/// A whole asset's `trash.restore {to}` checks the redirects file before anything moves: a file
/// that doesn't parse refuses the restore, and the entry stays.
#[tokio::test] // spec: CORE-037, ARCH-125
async fn restore_to_with_unreadable_redirects_moves_nothing() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let entry_id = fx.trash_ok(CRANE).await;
    write_file(
        &ws_file(&fx.ws, "registry/redirects.yaml"),
        b"redirects: [\n",
    );
    let e = fx
        .err(
            "trash.restore",
            json!({"entry_id": entry_id, "to": ORIGAMI}),
        )
        .await;
    assert_eq!(e.code, "manifest.needs_repair", "{e:?}");
    assert!(!e.message.contains("  "), "readable: {}", e.message);
    assert!(!asset_path(&fx.ws, ORIGAMI).exists(), "nothing moved");
    assert_eq!(fx.trash_entries().await.len(), 1, "the entry stays");
    fx.shutdown().await;
}

/// ARCH-125: restoring a whole asset under a new id that is some redirect's `from` warns that old
/// refs to that name will now reach the restored asset, as an import or an accepted move onto
/// that name does; it never blocks.
#[tokio::test] // spec: ARCH-125, CORE-037
async fn restore_to_a_redirected_name_warns() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:\n  - from: {P4}/lamp_old\n    to: {P4}/{LAMP}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
            )
            .as_bytes(),
        );
    })
    .await;
    let entry_id = fx.trash_ok(CRANE).await;
    let restored = fx
        .ok(
            "trash.restore",
            json!({"entry_id": entry_id, "to": "lamp_old"}),
        )
        .await;
    assert_eq!(restored["path"], format!("projects/{P4}/assets/lamp_old"));
    assert_eq!(
        restored["warnings"],
        json!([format!(
            "Old refs to {P4}/lamp_old will now reach this asset (registry/redirects.yaml)."
        )]),
        "{restored}"
    );
    // An asset whose old id no redirect leaves from, restored onto a name no redirect leaves
    // from: no warnings.
    let lamp = fx.trash_ok(LAMP).await;
    let plain = fx
        .ok("trash.restore", json!({"entry_id": lamp, "to": ORIGAMI}))
        .await;
    assert!(plain.get("warnings").is_none(), "{plain}");
    fx.shutdown().await;
}

/// A whole asset restored under a new id gets no redirect from its old id when old refs to that
/// id already reach another live asset (another creation UUID): the crane moved to `chr_heron`
/// (redirect crane → heron), then another asset trashed under the crane's name is restored as
/// `chr_origami`. Refs to the crane still reach the heron, no crane → origami redirect is added,
/// the restore goes through with its `asset_id` set, and a warning says so.
#[tokio::test] // spec: ARCH-125, CORE-037, CORE-154
async fn restore_to_never_takes_over_refs_that_reach_another_asset() {
    const HERON: &str = "chr_heron";
    let (fx, _fake) = AssetFx::faked(|ws| {
        // The crane moved to the heron, as an accepted move leaves it.
        explorer_rename(&asset_path(ws, CRANE), &asset_path(ws, HERON));
        explorer_rename(
            &asset_path(ws, HERON).join(format!("{CRANE}.manifest.json")),
            &asset_path(ws, HERON).join(format!("{HERON}.manifest.json")),
        );
        edit_by_hand(ws, HERON, |m| m["asset_id"] = json!(HERON));
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:\n  - from: {P4}/{CRANE}\n    to: {P4}/{HERON}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
            )
            .as_bytes(),
        );
        // Another asset (its own creation UUID) under the crane's old name.
        explorer_copy(&asset_path(ws, LAMP), &asset_path(ws, CRANE));
        explorer_rename(
            &asset_path(ws, CRANE).join(format!("{LAMP}.manifest.json")),
            &asset_path(ws, CRANE).join(format!("{CRANE}.manifest.json")),
        );
        edit_by_hand(ws, CRANE, |m| {
            m["asset_id"] = json!(CRANE);
            m["creation_uuid"] = json!("0b5e6a3c-1d2e-4f50-8a9b-0c1d2e3f4a5b");
        });
    })
    .await;
    let entry_id = fx.trash_ok(CRANE).await;
    // While it is in the trash, refs to the crane follow the redirect to the heron.
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(r["asset_id"], HERON, "{r}");

    let restored = fx
        .ok(
            "trash.restore",
            json!({"entry_id": entry_id, "to": ORIGAMI}),
        )
        .await;
    assert_eq!(restored["path"], format!("projects/{P4}/assets/{ORIGAMI}"));
    assert_eq!(
        restored["warnings"],
        json!([format!(
            "Old refs to {P4}/{CRANE} keep reaching {P4}/{HERON}; no redirect was added for the \
             restored asset."
        )]),
        "{restored}"
    );
    let redirects = fx.redirects().unwrap();
    assert_eq!(
        redirects.matches("- from:").count(),
        1,
        "no crane → origami: {redirects}"
    );
    assert!(
        !redirects.contains(&format!("to: {P4}/{ORIGAMI}")),
        "{redirects}"
    );
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(
        r["asset_id"], HERON,
        "refs to the crane still reach the heron: {r}"
    );
    let origami = asset_path(&fx.ws, ORIGAMI);
    assert_eq!(
        read_json_file(&origami.join(format!("{ORIGAMI}.manifest.json")))["asset_id"],
        ORIGAMI
    );
    fx.shutdown().await;
}

/// Two legacy assets (no `creation_uuid`) are told apart by their folders: a live end at another
/// folder counts as another asset unless both creation UUIDs are present and equal. A legacy
/// asset restored under a new id gets no redirect from its old id when old refs to that id
/// already reach another live legacy asset, and a warning says so.
#[tokio::test] // spec: ARCH-125, CORE-037, CORE-047
async fn restore_to_between_legacy_assets_never_takes_over_refs() {
    const HERON: &str = "chr_heron";
    let (fx, _fake) = AssetFx::faked(|ws| {
        // The crane, without its creation UUID, moved to the heron by hand, with a redirect.
        edit_by_hand(ws, CRANE, |m| {
            lil_schema::remove_key(m.as_object_mut().unwrap(), "creation_uuid");
        });
        explorer_rename(&asset_path(ws, CRANE), &asset_path(ws, HERON));
        explorer_rename(
            &asset_path(ws, HERON).join(format!("{CRANE}.manifest.json")),
            &asset_path(ws, HERON).join(format!("{HERON}.manifest.json")),
        );
        edit_by_hand(ws, HERON, |m| m["asset_id"] = json!(HERON));
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:\n  - from: {P4}/{CRANE}\n    to: {P4}/{HERON}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
            )
            .as_bytes(),
        );
        // Another legacy asset under the crane's old name.
        explorer_copy(&asset_path(ws, LAMP), &asset_path(ws, CRANE));
        explorer_rename(
            &asset_path(ws, CRANE).join(format!("{LAMP}.manifest.json")),
            &asset_path(ws, CRANE).join(format!("{CRANE}.manifest.json")),
        );
        edit_by_hand(ws, CRANE, |m| {
            m["asset_id"] = json!(CRANE);
            lil_schema::remove_key(m.as_object_mut().unwrap(), "creation_uuid");
        });
    })
    .await;
    let entry_id = fx.trash_ok(CRANE).await;
    let restored = fx
        .ok(
            "trash.restore",
            json!({"entry_id": entry_id, "to": ORIGAMI}),
        )
        .await;
    assert_eq!(
        restored["warnings"],
        json!([format!(
            "Old refs to {P4}/{CRANE} keep reaching {P4}/{HERON}; no redirect was added for the \
             restored asset."
        )]),
        "{restored}"
    );
    let redirects = fx.redirects().unwrap();
    assert_eq!(
        redirects.matches("- from:").count(),
        1,
        "no crane → origami: {redirects}"
    );
    let r = fx
        .ok("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(r["asset_id"], HERON, "{r}");
    fx.shutdown().await;
}

/// Every redirect writer records its caller's actor beside `by`: `asset.accept_move` of a
/// folder renamed outside, and `trash.restore {to}` of a whole asset (P4b-R39).
#[tokio::test] // spec: CORE-023, ARCH-125, CORE-154, CORE-037
async fn redirects_carry_the_actor() {
    let (fx, _fake) = AssetFx::faked(crane_folder_renamed).await;
    let session = |caller| fx.session(caller, "s_actor");
    let accepted = fx
        .call_as(
            &session(CallerKind::Mcp),
            "asset.accept_move",
            json!({"project": P4, "asset_id": ORIGAMI}),
            Some(&tkey()),
        )
        .await;
    ok_of(&accepted, "asset.accept_move");
    let entry_id = fx.trash_ok(ORIGAMI).await;
    let restored = fx
        .call_as(
            &session(CallerKind::Assistant),
            "trash.restore",
            json!({"entry_id": entry_id, "to": "chr_crane_two"}),
            Some(&tkey()),
        )
        .await;
    ok_of(&restored, "trash.restore {to}");

    let open = fx.open().await;
    let redirects = lil_core::projects::read_redirects(&open.store)
        .await
        .expect("registry/redirects.yaml");
    let got: Vec<(String, String, String, Option<String>)> = redirects
        .iter()
        .map(|r| {
            (
                format!("{}/{}", r.from.0, r.from.1),
                format!("{}/{}", r.to.0, r.to.1),
                r.by.clone(),
                r.actor.as_ref().map(|a| a.kind.as_str().to_string()),
            )
        })
        .collect();
    let entry = |from: &str, to: &str, by: &str, kind: &str| {
        (
            format!("{P4}/{from}"),
            format!("{P4}/{to}"),
            by.to_string(),
            Some(kind.to_string()),
        )
    };
    assert_eq!(
        got,
        [
            entry(CRANE, ORIGAMI, "claude-code", "claude_code"),
            entry(ORIGAMI, "chr_crane_two", "assistant", "tether"),
        ]
    );
    fx.shutdown().await;
}

/// Appendix J: a list a `collection.save` replaced swaps back by its id, so `to` doesn't apply to
/// it (`params.invalid`), as for a deleted entry; nothing changes, and the plain restore swaps.
#[tokio::test] // spec: CORE-155, CORE-037
async fn to_is_refused_for_a_replaced_list() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let (crane, lamp) = (format!("{P4}/{CRANE}"), format!("{P4}/{LAMP}"));
    let saved = fx
        .ok("collection.save", json!({"name": "Picks", "refs": [crane]}))
        .await;
    let id = saved["collection"]["id"].as_str().unwrap().to_string();
    let replaced = fx
        .ok("collection.save", json!({"id": id, "refs": [lamp]}))
        .await;
    let entry_id = replaced["replaced_entry_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no replaced_entry_id: {replaced}"))
        .to_string();
    let file = std::fs::read_to_string(ws_file(&fx.ws, "registry/collections.yaml")).unwrap();
    let e = fx
        .err(
            "trash.restore",
            json!({"entry_id": entry_id, "to": "other"}),
        )
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert_eq!(
        std::fs::read_to_string(ws_file(&fx.ws, "registry/collections.yaml")).unwrap(),
        file,
        "nothing changed"
    );
    let entries = fx.trash_entries().await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["reason"], "collection.save", "{entries:?}");
    let restored = fx.ok("trash.restore", json!({"entry_id": entry_id})).await;
    assert_eq!(restored["path"], "registry/collections.yaml", "{restored}");
    let list = fx.ok("collections.list", json!({})).await;
    let entry = list["collections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .cloned()
        .unwrap_or_else(|| panic!("{id} is not listed: {list}"));
    assert_eq!(entry["refs"][0]["ref"], crane.as_str(), "{entry}");
    fx.shutdown().await;
}
