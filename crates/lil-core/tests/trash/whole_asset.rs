//! `asset.trash` and the restore of a whole asset (CORE-157, CORE-035, CORE-037, ARCH-125): the
//! question and its facts, the in-use check, reads of a trashed asset, who is told of a restore,
//! folders renamed outside, manifests that don't parse, handles held open, a cold index, and an
//! earlier core run's confirmations.

use super::*;

/// CORE-157, APP-115: `asset.trash` asks the app too, and agents; its confirmation lists the
/// folder it deletes (`files`), the dependents and the sealed versions (`facts`, present, with
/// empty lists, for an asset that has neither); nothing moves before the answer; approved, the
/// retry moves the folder as one entry and returns the dependents. Every other tool still runs at
/// once for the app.
#[tokio::test] // spec: CORE-157, APP-115, ARCH-052, CORE-109
async fn asset_trash_asks_even_the_app_and_lists_dependents_and_versions() {
    let (fx, _fake) = AssetFx::faked(lamp_uses_crane).await;
    let k = tkey();
    let p = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    let view = fx.pending_view(&p.confirmation_id).await;
    assert_eq!(view["caller_kind"], "ui:test", "{view}");
    assert_eq!(
        view["files"],
        json!([{"path": CRANE_TOUCH, "access": "delete"}]),
        "{view}"
    );
    assert_eq!(
        view["facts"],
        json!({"dependents": [format!("{P4}/{LAMP}")], "dependents_total": 1, "versions": ["1.0.0"],
               "locked": [CRANE_LOCKED], "locked_total": 1}),
        "{view}"
    );
    assert!(
        asset_path(&fx.ws, CRANE).is_dir(),
        "nothing moves before the answer"
    );
    // An agent is asked too; the project falls back to the call's in the touch.
    let agent = pending_of(
        &fx.call_as(
            &fx.cli(),
            "asset.trash",
            json!({"asset_id": CRANE}),
            Some(&tkey()),
        )
        .await,
    );
    let agent_view = fx.pending_view(&agent.confirmation_id).await;
    assert_eq!(
        agent_view["files"],
        json!([{"path": CRANE_TOUCH, "access": "delete"}]),
        "{agent_view}"
    );

    // An asset with no dependents and no versions: the facts are there, with empty lists.
    let source = fx.env.root().join("sources").join("empty.png");
    write_file(&source, b"empty");
    fx.ok(
        "asset.import",
        json!({"project": P4, "asset_id": "prop_empty", "type": "image",
               "files": [source.to_string_lossy()], "mode": "copy"}),
    )
    .await;
    let empty = pending_of(
        &fx.call_as(
            &fx.app(),
            "asset.trash",
            trash_args("prop_empty"),
            Some(&tkey()),
        )
        .await,
    );
    assert_eq!(
        fx.pending_view(&empty.confirmation_id).await["facts"],
        json!({"dependents": [], "dependents_total": 0, "versions": []})
    );

    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let ran = ok_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
        "the approved retry",
    );
    assert_eq!(ran["dependents"], json!([format!("{P4}/{LAMP}")]), "{ran}");
    let entry_id = ran["entry_id"].as_str().unwrap();
    assert!(!asset_path(&fx.ws, CRANE).exists());
    let entries = fx.trash_entries().await;
    assert_eq!(
        entries.len(),
        1,
        "one entry for the whole folder: {entries:?}"
    );
    assert_eq!(entries[0]["entry_id"], entry_id);
    assert_eq!(entries[0]["reason"], "asset.trash");
    assert_eq!(
        entries[0]["original_path"],
        format!("projects/{P4}/assets/{CRANE}")
    );
    // The replay is the same outcome; it ran once.
    let replay = fx
        .call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
        .await;
    assert_eq!(ok_of(&replay, "the replay"), ran);

    // The app's other calls never ask (CORE-109).
    let marked = fx
        .call_as(
            &fx.app(),
            "asset.mark",
            json!({"project": P4, "asset_id": LAMP, "rating": 3}),
            Some(&tkey()),
        )
        .await;
    ok_of(&marked, "asset.mark");
    fx.shutdown().await;
}

/// CORE-157, CORE-037: the whole folder moves as one entry, its sealed files unmodified, and
/// the restore brings every file back as it was, read-only re-applied to the sealed files (a
/// sealed file whose hash no longer matches its manifest's `hashes` is left writable).
#[tokio::test] // spec: CORE-157, CORE-037, CORE-026, ARCH-058
async fn trash_moves_the_folder_with_sealed_versions_unmodified() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let crane = asset_path(&fx.ws, CRANE);
    let before = tree(&crane);
    let entry_id = fx.trash_ok(CRANE).await;
    let record: TrashRecord = serde_json::from_value(fx.trash_entries().await[0].clone()).unwrap();
    let payload = ws_file(
        &fx.ws,
        &format!(
            ".trash/{}/{entry_id}/payload/{CRANE}",
            &record.moved_utc[..10]
        ),
    );
    assert_eq!(
        tree(&payload),
        before,
        "the payload is the folder, unmodified"
    );

    let restored = fx
        .ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    assert_eq!(restored["path"], format!("projects/{P4}/assets/{CRANE}"));
    assert_eq!(tree(&crane), before, "every file back, unmodified");
    for sealed in ["crane_b.png", "manifest.snapshot.json"] {
        assert!(
            read_only(&crane.join("v1.0.0").join(sealed)),
            "{sealed} is sealed again"
        );
    }
    assert!(!read_only(&crane.join(format!("{CRANE}.manifest.json"))));
    assert!(fx.trash_entries().await.is_empty());
    let detail = fx.ok("asset.get", trash_args(CRANE)).await;
    assert_eq!(detail["approved_version"], "1.0.0", "{detail}");

    // A sealed file changed while in the trash isn't sealed again; the rest is.
    let entry_id = fx.trash_ok(CRANE).await;
    let record: TrashRecord = serde_json::from_value(fx.trash_entries().await[0].clone()).unwrap();
    let payload = ws_file(
        &fx.ws,
        &format!(
            ".trash/{}/{entry_id}/payload/{CRANE}",
            &record.moved_utc[..10]
        ),
    );
    let sealed = payload.join("v1.0.0").join("crane_b.png");
    clear_read_only(&sealed);
    write_file(&sealed, b"changed in the trash");
    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    assert!(
        !read_only(&crane.join("v1.0.0").join("crane_b.png")),
        "a mismatch stays writable"
    );
    assert!(read_only(
        &crane.join("v1.0.0").join("manifest.snapshot.json")
    ));
    fx.shutdown().await;
}

/// P4b-R9, P4b-R24: the approved retry recomputes the facts; a dependent added since you
/// approved makes a new confirmation instead of running, and that one, approved, runs.
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_retry_asks_again_when_dependents_changed() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let k = tkey();
    let first = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    assert_eq!(
        fx.pending_view(&first.confirmation_id).await["facts"]["dependents"],
        json!([])
    );
    fx.answer(&first.confirmation_id, Answer::Approve).await;

    lamp_uses_crane(&fx.ws);
    fx.reconcile().await;
    let second = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    assert_ne!(second.confirmation_id, first.confirmation_id);
    assert_eq!(
        fx.pending_view(&second.confirmation_id).await["facts"]["dependents"],
        json!([format!("{P4}/{LAMP}")])
    );
    assert!(asset_path(&fx.ws, CRANE).is_dir(), "nothing moved");
    fx.answer(&second.confirmation_id, Answer::Approve).await;
    let ran = fx
        .call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
        .await;
    assert_eq!(
        ok_of(&ran, "the second approval")["dependents"],
        json!([format!("{P4}/{LAMP}")])
    );
    assert!(!asset_path(&fx.ws, CRANE).exists());
    fx.shutdown().await;
}

/// The result's dependents are those found at the move, under the version lock, not those the
/// confirmation showed.
#[tokio::test] // spec: CORE-157
async fn the_result_names_the_dependents_found_at_the_move() {
    let (fx, fake) = AssetFx::faked(|_| {}).await;
    // Calls 1 and 2 are the facts' (the question, the approved retry); call 3 is the run's.
    fake.dependent_at.store(3, Ordering::SeqCst);
    let out = fx.trash_approved(&fx.app(), CRANE).await;
    assert_eq!(fake.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        ok_of(&out, "the trash")["dependents"],
        json!([format!("{P4}/{LAMP}")])
    );
    let history = fx.confirm.list(ListState::History, 10).await.unwrap();
    assert_eq!(history.len(), 1, "it was asked once");
    assert_eq!(
        history[0]
            .facts
            .as_ref()
            .and_then(lil_protocol::app::ConfirmFacts::trash)
            .unwrap()
            .dependents_total,
        0
    );
    fx.shutdown().await;
}

/// P4b-R32: with the `asset_use` slot empty, `asset.trash` fails closed with `state.unavailable`
/// before anything is asked, and nothing moves.
#[tokio::test] // spec: CORE-157
async fn an_unwired_asset_use_refuses_asset_trash() {
    let fx = AssetFx::with(|_| {}, AssetServices::unwired()).await;
    for s in [fx.app(), fx.cli()] {
        let out = fx
            .call_as(&s, "asset.trash", trash_args(CRANE), Some(&tkey()))
            .await;
        assert_eq!(err_of(&out, "unwired").code, "state.unavailable", "{out:?}");
    }
    assert_eq!(fx.pending_count().await, 0, "nothing was asked");
    assert!(asset_path(&fx.ws, CRANE).is_dir());
    assert!(fx.trash_entries().await.is_empty());
    fx.shutdown().await;
}

/// Owner decision 2026-11-07 (the one exception to ruling P3-R7): `asset.trash` of an asset
/// whose manifest locks a path is allowed. The card warns (`facts.locked`, with the total); once
/// approved, the locked file is in the trash entry byte for byte, and after the restore it is
/// back, with its `locks` entry intact. Every other trash of the asset folder holding the lock
/// (a plain `Store::trash` with another reason) stays refused with `store.locked`.
#[tokio::test] // spec: CORE-157, CORE-035
async fn asset_trash_of_a_locked_asset_warns_and_keeps_the_files_unmodified() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let crane = asset_path(&fx.ws, CRANE);
    let prompt = std::fs::read(ws_file(&fx.ws, CRANE_LOCKED)).unwrap();
    let before = tree(&crane);

    // Any other trash of the folder holding the lock is refused, and nothing moves.
    let open = fx.open().await;
    let folder = p(&format!("projects/{P4}/assets/{CRANE}"));
    let refused = open.store.trash(&folder, "test").await.unwrap_err();
    assert!(
        matches!(&refused, StoreError::Locked(path) if path.as_str() == CRANE_LOCKED),
        "{refused:?}"
    );
    assert_eq!(tree(&crane), before);

    let k = tkey();
    let first = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    let facts = &fx.pending_view(&first.confirmation_id).await["facts"];
    assert_eq!(
        facts["locked"],
        json!([CRANE_LOCKED]),
        "the card's warning: {facts}"
    );
    assert_eq!(facts["locked_total"], 1, "{facts}");
    fx.answer(&first.confirmation_id, Answer::Approve).await;
    let ran = ok_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
        "the approved trash of a locked asset",
    );
    let entry_id = ran["entry_id"].as_str().unwrap().to_string();
    let record: TrashRecord = serde_json::from_value(fx.trash_entries().await[0].clone()).unwrap();
    let payload = ws_file(
        &fx.ws,
        &format!(
            ".trash/{}/{entry_id}/payload/{CRANE}",
            &record.moved_utc[..10]
        ),
    );
    assert_eq!(
        std::fs::read(payload.join("prompts").join("crane.txt")).unwrap(),
        prompt
    );
    assert_eq!(tree(&payload), before, "the whole folder, byte for byte");

    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    assert_eq!(
        std::fs::read(ws_file(&fx.ws, CRANE_LOCKED)).unwrap(),
        prompt
    );
    assert_eq!(tree(&crane), before);
    let manifest = read_json_file(&crane.join(format!("{CRANE}.manifest.json")));
    assert_eq!(
        manifest["locks"],
        json!(["prompts/crane.txt"]),
        "the lock entry is intact"
    );
    // Still locked: a plain trash of the restored folder is refused again.
    let refused = open.store.trash(&folder, "test").await.unwrap_err();
    assert!(matches!(refused, StoreError::Locked(_)), "{refused:?}");
    drop(open);
    fx.shutdown().await;
}

/// Owner decision 2026-11-07: the locked paths are part of the facts' hash, so a lock added or
/// removed between the question and the approved retry asks again instead of running.
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_lock_changed_before_the_retry_asks_again() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        edit_by_hand(ws, CRANE, |m| m["locks"] = json!([]));
    })
    .await;
    let k = tkey();
    let first = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    let facts = fx.pending_view(&first.confirmation_id).await["facts"].clone();
    assert!(
        facts.get("locked").is_none(),
        "no warning without locks: {facts}"
    );
    fx.answer(&first.confirmation_id, Answer::Approve).await;

    // A lock added since: a new question with the warning, nothing moved.
    edit_by_hand(&fx.ws, CRANE, |m| m["locks"] = json!(["prompts/crane.txt"]));
    let second = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    assert_ne!(second.confirmation_id, first.confirmation_id);
    assert_eq!(
        fx.pending_view(&second.confirmation_id).await["facts"]["locked"],
        json!([CRANE_LOCKED])
    );
    assert!(asset_path(&fx.ws, CRANE).is_dir(), "nothing moved");
    fx.answer(&second.confirmation_id, Answer::Approve).await;

    // And removed again: asked once more.
    edit_by_hand(&fx.ws, CRANE, |m| m["locks"] = json!([]));
    let third = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    assert_ne!(third.confirmation_id, second.confirmation_id);
    fx.answer(&third.confirmation_id, Answer::Approve).await;
    let ran = fx
        .call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
        .await;
    ok_of(&ran, "the third approval");
    assert!(!asset_path(&fx.ws, CRANE).exists());
    fx.shutdown().await;
}

/// P4b-R24: the in-use check runs before the question (no confirmation is made) and again at
/// the approved retry (nothing moves); an error from the check refuses with it.
#[tokio::test] // spec: CORE-157
async fn the_in_use_check_runs_before_the_question_and_at_the_retry() {
    let (fx, fake) = AssetFx::faked(|_| {}).await;
    for (answer, by) in [
        (InUse::Job, "job"),
        (InUse::Signoff, "signoff"),
        (InUse::Hold, "hold"),
    ] {
        fake.set(Ok(Some(answer)));
        let e = err_of(
            &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&tkey()))
                .await,
            "in use",
        );
        assert_eq!(e.code, "asset.in_use", "{e:?}");
        assert_eq!(
            e.message,
            "This asset is in use by a job, a sign-off or an open document. Try again when that is done."
        );
        assert_eq!(e.data.as_ref().unwrap()["by"], by);
    }
    fake.set(Err("the jobs can't be read".into()));
    let e = err_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&tkey()))
            .await,
        "failing check",
    );
    assert_eq!(e.code, "state.unavailable", "{e:?}");
    assert_eq!(fx.pending_count().await, 0, "nothing was asked");

    fake.set(Ok(None));
    let k = tkey();
    let p = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
    );
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    fake.set(Ok(Some(InUse::Hold)));
    let e = err_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&k))
            .await,
        "in use at the retry",
    );
    assert_eq!(e.code, "asset.in_use", "{e:?}");
    assert!(asset_path(&fx.ws, CRANE).is_dir(), "nothing moved");
    assert!(fx.trash_entries().await.is_empty());
    fx.shutdown().await;
}

/// `asset.trash` moves exactly the folder its arguments name. A name that only redirects to the
/// crane is refused (`asset.unknown`), and the crane stays; a name already in the trash answers
/// `asset.trashed`; nothing is asked either time.
#[tokio::test] // spec: CORE-157, ARCH-125, APP-115
async fn a_redirected_name_is_refused_and_its_target_stays() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:\n  - from: {P4}/chr_old_crane\n    to: {P4}/{CRANE}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
            )
            .as_bytes(),
        );
    })
    .await;
    let e = err_of(
        &fx.call_as(
            &fx.app(),
            "asset.trash",
            trash_args("chr_old_crane"),
            Some(&tkey()),
        )
        .await,
        "a redirected name",
    );
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    assert_eq!(
        e.data.as_ref().unwrap()["redirects_to"],
        format!("{P4}/{CRANE}")
    );
    assert!(
        asset_path(&fx.ws, CRANE).is_dir(),
        "the redirect's target stays"
    );
    assert_eq!(fx.pending_count().await, 0);

    let entry_id = fx.trash_ok(CRANE).await;
    for name in [CRANE, "chr_old_crane"] {
        let e = err_of(
            &fx.call_as(&fx.app(), "asset.trash", trash_args(name), Some(&tkey()))
                .await,
            "a trashed name",
        );
        if name == CRANE {
            assert_eq!(e.code, "asset.trashed", "{e:?}");
            assert_eq!(e.data.as_ref().unwrap()["entry_id"], entry_id.as_str());
        } else {
            // The redirect's end is in the trash: as the resolver answers.
            assert_eq!(e.code, "asset.trashed", "{e:?}");
        }
    }
    assert_eq!(fx.trash_entries().await.len(), 1);
    fx.shutdown().await;
}

/// CORE-157, ARCH-125: while the crane is in the trash, refs to it resolve to `asset.trashed`
/// naming the entry, its dependent lists that input as missing with that error, and the crane
/// is gone from the index.
#[tokio::test] // spec: CORE-157, ARCH-125
async fn refs_and_dependents_see_asset_trashed() {
    let (fx, _fake) = AssetFx::faked(lamp_uses_crane).await;
    let entry_id = fx.trash_ok(CRANE).await;
    let e = fx
        .err("ref.resolve", json!({ "ref": fx.sealed(CRANE) }))
        .await;
    assert_eq!(e.code, "asset.trashed", "{e:?}");
    assert_eq!(e.data.unwrap()["entry_id"], entry_id.as_str());
    let lamp = fx.ok("asset.get", trash_args(LAMP)).await;
    let uses = lamp["uses"].as_array().unwrap();
    let input = uses
        .iter()
        .find(|u| u["ref"] == format!("{CRANE}@1.0.0"))
        .unwrap_or_else(|| panic!("{lamp}"));
    assert!(input.get("resolved").is_none_or(Value::is_null), "{input}");
    assert_eq!(input["error"]["code"], "asset.trashed", "{input}");
    let listed = fx.ok("assets.query", json!({ "project": P4 })).await;
    assert!(
        listed["assets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["asset_id"] != CRANE),
        "{listed}"
    );
    fx.shutdown().await;
}

/// A read of an asset in the trash, `asset.get` and the `asset:` topic's snapshot alike, answers
/// `asset.trashed` with the entry's id, as the resolver does; restored, both answer the asset
/// again; a name never used is `asset.unknown` as before.
#[tokio::test] // spec: CORE-157, ARCH-125, ARCH-044
async fn a_read_of_a_trashed_asset_answers_asset_trashed() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:
  - from: {P4}/chr_old_crane
    to: {P4}/{CRANE}
    moved_utc: 2026-11-01T10:00:00Z
    by: cli
"
            )
            .as_bytes(),
        );
    })
    .await;
    let snapshots = AssetSnapshots::new(&fx.hub);
    let topic = |asset: &str| format!("asset:lil://{}/{P4}/{asset}", fx.ws_id());
    let never = fx.err("asset.get", trash_args("chr_never_named")).await;
    let never_snapshot = snapshots.snapshot(&topic("chr_never_named")).await;
    // A read doesn't follow a redirect: the old name is unknown while its target lives.
    let old = fx.err("asset.get", trash_args("chr_old_crane")).await;
    assert_eq!(old.code, "asset.unknown", "{old:?}");

    let entry_id = fx.trash_ok(CRANE).await;
    let e = fx.err("asset.get", trash_args(CRANE)).await;
    assert_eq!(e.code, "asset.trashed", "{e:?}");
    assert_eq!(e.data.as_ref().unwrap()["entry_id"], entry_id.as_str());
    let snapshot = snapshots.snapshot(&topic(CRANE)).await;
    assert_eq!(snapshot["error"]["code"], "asset.trashed", "{snapshot}");
    assert_eq!(
        snapshot["error"]["data"]["entry_id"],
        entry_id.as_str(),
        "{snapshot}"
    );
    // The old name now ends in the trash, as the resolver answers for it.
    let old = fx.err("asset.get", trash_args("chr_old_crane")).await;
    assert_eq!(old.code, "asset.trashed", "{old:?}");
    assert_eq!(old.data.as_ref().unwrap()["entry_id"], entry_id.as_str());

    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    let detail = fx.ok("asset.get", trash_args(CRANE)).await;
    assert_eq!(detail["asset_id"], CRANE, "{detail}");
    let snapshot = snapshots.snapshot(&topic(CRANE)).await;
    assert_eq!(snapshot["asset_id"], CRANE, "{snapshot}");

    // A name never used: `asset.unknown`, the same answer before and after.
    assert_eq!(never.code, "asset.unknown", "{never:?}");
    let again = fx.err("asset.get", trash_args("chr_never_named")).await;
    assert_eq!(
        (&again.code, &again.message, &again.data),
        (&never.code, &never.message, &never.data)
    );
    assert_eq!(
        never_snapshot["error"]["code"], "asset.unknown",
        "{never_snapshot}"
    );
    assert_eq!(
        snapshots.snapshot(&topic("chr_never_named")).await,
        never_snapshot
    );
    fx.shutdown().await;
}

/// A read of a name that isn't a valid asset name answers `asset.unknown`, as before the trashed
/// answer: a trashed sub-folder's path, an upper-case asset id and an upper-case project, from
/// `asset.get` and from the `asset:` snapshot alike (a sub-folder's path is no `asset:` topic:
/// its snapshot is `params.invalid`, as it was).
#[tokio::test] // spec: CORE-157, ARCH-125
async fn a_read_of_a_name_that_isnt_an_asset_name_answers_asset_unknown() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let open = fx.open().await;
    let prompts = WsPath::parse(&format!("projects/{P4}/assets/{LAMP}/prompts")).unwrap();
    open.store.trash(&prompts, "test").await.unwrap();
    fx.trash_ok(CRANE).await;
    let snapshots = AssetSnapshots::new(&fx.hub);
    let upper_crane = CRANE.to_uppercase();
    let upper_project = P4.to_uppercase();
    let sub_folder = format!("{LAMP}/prompts");
    for (project, asset) in [
        (P4, sub_folder.as_str()),
        (P4, upper_crane.as_str()),
        (upper_project.as_str(), CRANE),
    ] {
        let e = fx
            .err("asset.get", json!({"project": project, "asset_id": asset}))
            .await;
        assert_eq!(e.code, "asset.unknown", "{project}/{asset}: {e:?}");
        let topic = format!("asset:lil://{}/{project}/{asset}", fx.ws_id());
        let snapshot = snapshots.snapshot(&topic).await;
        // A sub-folder's path isn't an `asset:` topic at all: `params.invalid`, as before.
        let want = if asset.contains('/') {
            "params.invalid"
        } else {
            "asset.unknown"
        };
        assert_eq!(snapshot["error"]["code"], want, "{topic}: {snapshot}");
    }
    fx.shutdown().await;
}

/// An old name whose redirect leads to a target that is missing (no folder, not in the trash)
/// answers `ref.redirect_broken` with `data.chain` from `asset.get`, the `asset:` snapshot and
/// `asset.get_version` alike.
#[tokio::test] // spec: CORE-157, ARCH-125, CORE-177
async fn a_read_of_a_name_whose_redirect_leads_nowhere_answers_redirect_broken() {
    let (fx, _fake) = AssetFx::faked(|ws| {
        write_file(
            &ws_file(ws, "registry/redirects.yaml"),
            format!(
                "redirects:
  - from: {P4}/chr_old_kite
    to: {P4}/chr_never_there
    moved_utc: 2026-11-01T10:00:00Z
    by: cli
"
            )
            .as_bytes(),
        );
    })
    .await;
    let chain = json!([
        format!("{P4}/chr_old_kite"),
        format!("{P4}/chr_never_there")
    ]);
    let e = fx.err("asset.get", trash_args("chr_old_kite")).await;
    assert_eq!(e.code, "ref.redirect_broken", "{e:?}");
    assert_eq!(e.data.as_ref().unwrap()["chain"], chain, "{e:?}");
    let snapshots = AssetSnapshots::new(&fx.hub);
    let snapshot = snapshots
        .snapshot(&format!("asset:lil://{}/{P4}/chr_old_kite", fx.ws_id()))
        .await;
    assert_eq!(
        snapshot["error"]["code"], "ref.redirect_broken",
        "{snapshot}"
    );
    assert_eq!(snapshot["error"]["data"]["chain"], chain, "{snapshot}");
    let e = fx
        .err(
            "asset.get_version",
            json!({"project": P4, "asset_id": "chr_old_kite", "version": "1.0.0"}),
        )
        .await;
    assert_eq!(e.code, "ref.redirect_broken", "{e:?}");
    assert_eq!(e.data.as_ref().unwrap()["chain"], chain, "{e:?}");
    fx.shutdown().await;
}

/// `asset.get_version` of an asset not found answers as `asset.get` does (item 1's lookup):
/// `asset.trashed` with the trash entry's id for an asset in the trash, the version again once
/// it is restored, and `asset.unknown` for a name never used.
#[tokio::test] // spec: CORE-157, CORE-177
async fn a_version_read_of_a_trashed_asset_answers_asset_trashed() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let version_args = |asset: &str| json!({"project": P4, "asset_id": asset, "version": "1.0.0"});
    let before = fx.ok("asset.get_version", version_args(CRANE)).await;
    assert_eq!(before["version"], "1.0.0", "{before}");

    let entry_id = fx.trash_ok(CRANE).await;
    let e = fx.err("asset.get_version", version_args(CRANE)).await;
    assert_eq!(e.code, "asset.trashed", "{e:?}");
    assert_eq!(
        e.data.as_ref().unwrap()["entry_id"],
        entry_id.as_str(),
        "{e:?}"
    );

    fx.ok("trash.restore", json!({ "entry_id": entry_id }))
        .await;
    let after = fx.ok("asset.get_version", version_args(CRANE)).await;
    assert_eq!(after, before);

    let never = fx
        .err("asset.get_version", version_args("chr_never_named"))
        .await;
    assert_eq!(never.code, "asset.unknown", "{never:?}");
    // The name is in the data alone, with nothing of the trash.
    let named = json!({"project": "sketchbook", "asset_id": "chr_never_named"});
    assert_eq!(never.data, Some(named), "{never:?}");
    fx.shutdown().await;
}

/// A plain `trash.restore` of a whole asset (no `to`, or `to` its own id) publishes `untrashed`
/// where `asset.trash` published `trashed`: on the asset's topic and on `project:<p>`.
#[tokio::test] // spec: CORE-037, CORE-157
async fn a_plain_restore_of_a_whole_asset_publishes_untrashed() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    fx.events.attach(9, tx);
    let asset = format!("asset:lil://{}/{P4}/{CRANE}", fx.ws_id());
    let project = format!("project:{P4}");
    fx.events
        .subscribe(9, &[asset.clone(), project.clone()], &Default::default())
        .await;
    for to in [None, Some(CRANE)] {
        let entry_id = fx.trash_ok(CRANE).await;
        let args = match to {
            None => json!({"entry_id": entry_id}),
            Some(to) => json!({"entry_id": entry_id, "to": to}),
        };
        fx.ok("trash.restore", args).await;
        let mut seen: Vec<(String, Value)> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while seen.len() < 4 && tokio::time::Instant::now() < deadline {
            while let Ok(line) = rx.try_recv() {
                let v: Value = serde_json::from_str(&line).unwrap();
                let kind = v["params"]["data"]["kind"].as_str().unwrap_or_default();
                if kind == "trashed" || kind == "untrashed" {
                    let topic = v["params"]["topic"].as_str().unwrap().to_string();
                    seen.push((topic, v["params"]["data"].clone()));
                }
            }
            tokio::task::yield_now().await;
        }
        let id = entry_id.as_str();
        assert_eq!(
            seen,
            [
                (asset.clone(), json!({"kind": "trashed", "entry_id": id})),
                (
                    project.clone(),
                    json!({"kind": "trashed", "asset_id": CRANE, "entry_id": id})
                ),
                (asset.clone(), json!({"kind": "untrashed", "entry_id": id})),
                (
                    project.clone(),
                    json!({"kind": "untrashed", "asset_id": CRANE, "entry_id": id})
                ),
            ],
            "{to:?}"
        );
    }
    fx.shutdown().await;
}

/// `moved {from, to}` is published on the old name's topic as well as on the new name's, once
/// each, for an accepted rename and for a restore under another name; the `workspace` topic's
/// events are as before: one `asset_changed` for the new name.
#[tokio::test] // spec: CORE-154, CORE-037, ARCH-032
async fn a_move_is_told_on_the_old_names_topic_too() {
    for how in ["accept_move", "restore_to"] {
        let (fx, _fake) = AssetFx::faked(|_| {}).await;
        let entry_id = if how == "accept_move" {
            outside_move(&asset_path(&fx.ws, CRANE), &asset_path(&fx.ws, ORIGAMI));
            fx.reconcile().await;
            None
        } else {
            Some(fx.trash_ok(CRANE).await)
        };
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
        match entry_id {
            None => {
                fx.ok("asset.accept_move", trash_args(ORIGAMI)).await;
            }
            Some(entry_id) => {
                fx.ok(
                    "trash.restore",
                    json!({"entry_id": entry_id, "to": ORIGAMI}),
                )
                .await;
            }
        }
        // A fence after the call: every event it published comes before it.
        fx.events
            .publish_marker("workspace", json!({"kind": "fence"}));
        let mut seen: Vec<(String, Value)> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !seen.iter().any(|(_, d)| d["kind"] == "fence") {
            assert!(tokio::time::Instant::now() < deadline, "{how}: {seen:#?}");
            while let Ok(line) = rx.try_recv() {
                let v: Value = serde_json::from_str(&line).unwrap();
                let topic = v["params"]["topic"].as_str().unwrap().to_string();
                seen.push((topic, v["params"]["data"].clone()));
            }
            tokio::task::yield_now().await;
        }
        let moved = json!({"kind": "moved", "from": format!("{P4}/{CRANE}"),
                           "to": format!("{P4}/{ORIGAMI}")});
        let on = |t: &str| -> Vec<Value> {
            seen.iter()
                .filter(|(topic, d)| topic == t && d["kind"] != "fence")
                .map(|(_, d)| d.clone())
                .collect()
        };
        assert_eq!(on(&old), std::slice::from_ref(&moved), "{how}: {seen:#?}");
        assert_eq!(on(&new), std::slice::from_ref(&moved), "{how}: {seen:#?}");
        assert_eq!(
            on(&workspace),
            [
                json!({"kind": "asset_changed", "project": P4, "asset_id": ORIGAMI,
                    "change": "moved"})
            ],
            "{how}: {seen:#?}"
        );
        // The old name's topic first (Appendix J): one connection follows both, so its
        // events arrive in the order they were published.
        let at = |t: &str| seen.iter().position(|(topic, d)| topic == t && *d == moved);
        assert!(
            at(&old) < at(&new),
            "{how}: the old name's copy comes first: {seen:#?}"
        );
        fx.shutdown().await;
    }
}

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

/// CORE-157 with ARCH-074: a handle held open inside the asset folder for longer than the
/// retry budget makes the move `store.busy`, and the folder stays whole: no file moved, no
/// entry left.
#[tokio::test(start_paused = true)] // spec: CORE-157, ARCH-074, ARCH-058
async fn a_held_handle_leaves_the_folder_whole() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    write_file(
        &ws.file(&format!("{ASSET}/work/held.txt")),
        b"open in an editor",
    );
    let before = files_of(&ws.file(ASSET));
    let holder = HandleHolder::hold(
        &ws.file(&format!("{ASSET}/work/held.txt")),
        Share::ReadWrite,
    );
    let refused = store
        .trash(&p(ASSET), ASSET_TRASH_REASON)
        .await
        .unwrap_err();
    assert!(matches!(refused, StoreError::Busy(_)), "{refused:?}");
    holder.release();
    assert_eq!(files_of(&ws.file(ASSET)), before, "the folder is whole");
    assert!(
        store.trash_list().await.unwrap().is_empty(),
        "no entry left"
    );
    assert!(read_only(&ws.file(&format!("{ASSET}/v1.0.0/a.png"))));
}

/// A handle held inside a trashed asset folder past the retry budget makes its restore
/// `store.busy` (the folder's move is refused with error 5), and the entry stays in the trash.
#[tokio::test(start_paused = true)] // spec: CORE-037, ARCH-074, ARCH-058
async fn a_held_handle_makes_the_restore_of_a_folder_busy() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    let record = store.trash(&p(ASSET), ASSET_TRASH_REASON).await.unwrap();
    let holder = HandleHolder::hold(
        &entry_dir(&ws, &record).join("payload/crane/v1.0.0/a.png"),
        Share::ReadWrite,
    );
    let refused = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await
        .unwrap_err();
    assert!(matches!(refused, StoreError::Busy(_)), "{refused:?}");
    holder.release();
    assert!(!ws.exists(ASSET));
    assert_eq!(
        store.trash_list().await.unwrap().len(),
        1,
        "the entry stays"
    );
}

/// CORE-157, ARCH-058: a whole asset's entry is purged after 30 days like any entry, its
/// read-only sealed files included (the purge clears read-only first); not a day before. The
/// report names the asset that left the trash for good (CORE-176: its pick copies go next).
#[tokio::test(start_paused = true)] // spec: CORE-157, ARCH-058, CORE-110, CORE-176
async fn purge_clears_read_only_after_30_days() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    let record = store.trash(&p(ASSET), ASSET_TRASH_REASON).await.unwrap();
    assert_eq!(record.reason, "asset.trash");
    let sealed = entry_dir(&ws, &record).join("payload/crane/v1.0.0/a.png");
    assert!(read_only(&sealed));
    let report = store.maintenance(ws.after_days(29)).await.unwrap();
    assert!(report.purged.is_empty(), "{report:?}");
    assert!(report.purged_assets.is_empty(), "{report:?}");
    assert!(sealed.exists());
    let report = store.maintenance(ws.after_days(1)).await.unwrap();
    assert_eq!(report.purged, std::slice::from_ref(&record.entry_id));
    assert_eq!(
        report.purged_assets,
        [PurgedAsset {
            project: "sketchbook".into(),
            asset_id: "crane".into(),
            moved_utc: record.moved_utc.clone(),
        }]
    );
    assert!(!sealed.exists());
    assert!(!entry_dir(&ws, &record).exists());
}

/// An asset folder whose manifest isn't `<asset_id>.manifest.json` (renamed in Explorer) is found
/// as the resolver finds it, so the card still warns about its locked files, with their paths
/// under the folder as it is now.
#[tokio::test] // spec: CORE-157, CORE-035, CORE-154
async fn a_renamed_locked_asset_still_warns_on_the_card() {
    let (fx, _fake) = AssetFx::faked(crane_folder_renamed).await;
    let p = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(ORIGAMI), Some(&tkey()))
            .await,
    );
    let facts = fx.pending_view(&p.confirmation_id).await["facts"].clone();
    assert_eq!(
        facts["locked"],
        json!([format!("projects/{P4}/assets/{ORIGAMI}/prompts/crane.txt")]),
        "{facts}"
    );
    assert_eq!(facts["locked_total"], 1, "{facts}");
    fx.shutdown().await;
}

/// The store side: any other trash of a renamed asset folder holding a locked path is refused
/// with `store.locked` (ruling P3-R7), its manifest found under its own name, and nothing moves;
/// a folder whose manifest doesn't parse is refused too (its locks can't be known: fail closed).
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-154, ARCH-058
async fn a_plain_trash_of_a_renamed_locked_asset_folder_is_refused() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    let mut m: Value = serde_json::from_slice(&ws.read(MANIFEST)).unwrap();
    m["locks"] = json!(["notes.txt"]);
    write_file(
        &ws.file(MANIFEST),
        serde_json::to_vec_pretty(&m).unwrap().as_slice(),
    );
    write_file(&ws.file(&format!("{ASSET}/notes.txt")), b"locked");
    let renamed = "projects/sketchbook/assets/heron";
    explorer_rename(&ws.file(ASSET), &ws.file(renamed));
    let before = files_of(&ws.file(renamed));
    let refused = store.trash(&p(renamed), "test").await.unwrap_err();
    assert!(
        matches!(&refused, StoreError::Locked(path) if path.as_str() == format!("{renamed}/notes.txt")),
        "{refused:?}"
    );
    assert_eq!(files_of(&ws.file(renamed)), before, "nothing moved");

    // A manifest that doesn't parse: its locks can't be known, so the folder isn't trashed.
    write_file(
        &ws.file(&format!("{renamed}/crane.manifest.json")),
        b"{ not json",
    );
    let refused = store.trash(&p(renamed), "test").await.unwrap_err();
    assert!(
        matches!(refused, StoreError::LocksUnreadable(_)),
        "{refused:?}"
    );
    assert_eq!(files_of(&ws.file(renamed)).len(), before.len());
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// The messages of `trash.restore {to}` inside an asset folder and of an unwired in-use check
/// read as text (no runs of spaces from a lost line continuation).
#[tokio::test] // spec: CORE-037, CORE-157
async fn trash_messages_have_no_runs_of_spaces() {
    let fx = AssetFx::with(|_| {}, AssetServices::unwired()).await;
    let e = err_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&tkey()))
            .await,
        "unwired",
    );
    assert!(!e.message.contains("  "), "{}", e.message);
    let inside = format!("projects/{P4}/assets/{LAMP}/prompts/signal_lamp.txt");
    let trashed = fx.ok("test.trash", json!({ "path": inside })).await;
    let e = fx
        .err(
            "trash.restore",
            json!({"entry_id": trashed["entry_id"], "to": "other.txt"}),
        )
        .await;
    assert_eq!(e.code, "params.invalid", "{e:?}");
    assert!(!e.message.contains("  "), "{}", e.message);
    fx.shutdown().await;
}

/// A document hold that names the asset folder through an alias counts as a use too: a trailing
/// dot (Win32 strips it), the 8.3 form of the workspace's path, and a junction to the workspace.
/// Each is resolved to the folder's final path before it is compared.
#[test] // spec: CORE-157
fn holds_through_aliases_of_the_folder_count_as_in_use() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "hold-aliases");
    let _core = app_core(&env, FailPoints::none());
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let crane = asset_path(&ws, CRANE);
    let short = lil_platform::fs::short_name(&ws).expect("the 8.3 form of the workspace");
    let link = env.root().join("ws_link");
    junction(&link, &ws);
    let under = |root: &Path| {
        root.join("projects")
            .join(P4)
            .join("assets")
            .join(CRANE)
            .join("work")
            .join("a.lil")
            .to_string_lossy()
            .into_owned()
    };
    for path in [
        format!("projects/{P4}/assets/{CRANE}./work/a.lil"),
        format!("projects/{P4}/assets/{CRANE} /work/a.lil"),
        under(&short),
        under(&link),
    ] {
        let mut holder = TestApp::start(&env, Some(&ws), &[]);
        let held = holder.tool(
            "test.hold",
            json!({"doc_id": "doc_alias", "path": path}),
            Some(&tkey()),
        );
        assert_eq!(held["status"], "ok", "{held}");
        let out = app_trash(&mut app);
        assert_eq!(out["error"]["code"], "asset.in_use", "{path}: {out}");
        assert!(crane.is_dir(), "{path}: nothing moved");
        drop(holder);
        wait_no_holds(&mut pipe);
    }
    remove_empty_outside(&link);
    let ran = app_trash(&mut app);
    assert_eq!(ran["status"], "ok", "{ran}");
}

/// A manifest that doesn't parse beside a good one blocks every trash in its asset folder (its
/// locks can't be read) with its own message, the code `manifest.needs_repair` and
/// `data: {path}`; but it never blocks the trash of itself (a manifest is never locked by its own
/// list), so a stray broken manifest can be cleaned up.
#[tokio::test(start_paused = true)] // spec: CORE-035, ARCH-058
async fn a_broken_manifest_blocks_its_folder_but_not_its_own_trash() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    write_file(&ws.file(&format!("{ASSET}/notes.txt")), b"notes");
    let stray = format!("{ASSET}/backup.manifest.json");
    write_file(&ws.file(&stray), b"{ half written");

    let refused = store
        .trash(&p(&format!("{ASSET}/notes.txt")), "test")
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, StoreError::LocksUnreadable(path) if path.as_str() == stray),
        "{refused:?}"
    );
    let body = refused.to_error("t");
    assert_eq!(body.code, "manifest.needs_repair");
    assert_eq!(body.data.as_ref().unwrap()["path"], stray.as_str());
    assert!(
        body.message
            .contains("doesn't parse, so the locks it may hold can't be read")
            && body
                .message
                .contains("nothing under its folder is moved to the trash")
            && body.message.contains("project.status lists it"),
        "{}",
        body.message
    );
    assert!(ws.exists(&format!("{ASSET}/notes.txt")));

    // The broken manifest itself goes to the trash; then its folder is unblocked.
    store
        .trash(&p(&stray), "test")
        .await
        .expect("its own trash");
    assert!(!ws.exists(&stray));
    store
        .trash(&p(&format!("{ASSET}/notes.txt")), "test")
        .await
        .expect("unblocked");
}

/// A hold whose path runs through the asset folder counts as a use even when a junction inside
/// the folder leads outside the workspace (its final path is elsewhere): by its plain path,
/// relative or absolute.
#[test] // spec: CORE-157
fn a_hold_through_a_junction_out_of_the_folder_counts_as_in_use() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "hold-junction");
    let _core = app_core(&env, FailPoints::none());
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let crane = asset_path(&ws, CRANE);
    let outside = env.root().join("outside_docs");
    write_file(&outside.join("doc.lil"), b"a document kept elsewhere");
    let work = crane.join("work");
    write_file(&work.join("keep.txt"), b"keep");
    let link = work.join("ext");
    junction(&link, &outside);
    let canonical = std::fs::canonicalize(&ws).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    let absolute = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
        .join("projects")
        .join(P4)
        .join("assets")
        .join(CRANE)
        .join("work")
        .join("ext")
        .join("doc.lil");
    for path in [
        format!("projects/{P4}/assets/{CRANE}/work/ext/doc.lil"),
        absolute.to_string_lossy().into_owned(),
    ] {
        let mut holder = TestApp::start(&env, Some(&ws), &[]);
        let held = holder.tool(
            "test.hold",
            json!({"doc_id": "doc_ext", "path": path}),
            Some(&tkey()),
        );
        assert_eq!(held["status"], "ok", "{held}");
        let out = app_trash(&mut app);
        assert_eq!(out["error"]["code"], "asset.in_use", "{path}: {out}");
        assert!(crane.is_dir(), "{path}: nothing moved");
        drop(holder);
        wait_no_holds(&mut pipe);
    }
    remove_empty_outside(&link);
    assert!(
        outside.join("doc.lil").exists(),
        "the outside document is untouched"
    );
    let ran = app_trash(&mut app);
    assert_eq!(ran["status"], "ok", "{ran}");
}

/// A probe that holds the index's walk of one folder (`prop_signal_lamp\prompts`) until
/// released, or fails its walk of the workspace root. The workspace open walks the tree once
/// before the index does (recovery and orphans), so the first listing of that folder passes.
#[derive(Debug, Default)]
struct GatedIndexWalk {
    seen: Mutex<u32>,
    open: Mutex<bool>,
    opened: Condvar,
    reached: Mutex<bool>,
    fail_root: Mutex<Option<PathBuf>>,
}

impl GatedIndexWalk {
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }

    fn wait_reached(&self) -> bool {
        let reached = self.reached.lock().unwrap();
        let (reached, _) = self
            .opened
            .wait_timeout_while(reached, DEADLINE, |r| !*r)
            .unwrap();
        *reached
    }
}

impl Probe for GatedIndexWalk {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }

    fn read_dir(&self, dir: &Path) -> std::io::Result<std::fs::ReadDir> {
        if let Some(root) = self.fail_root.lock().unwrap().as_ref()
            && dir == root
        {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        if dir.ends_with(Path::new(LAMP).join("prompts")) && {
            let mut seen = self.seen.lock().unwrap();
            *seen += 1;
            *seen > 1
        } {
            *self.reached.lock().unwrap() = true;
            self.opened.notify_all();
            let open = self.open.lock().unwrap();
            let _open = self
                .opened
                .wait_timeout_while(open, DEADLINE, |o| !*o)
                .unwrap();
        }
        SystemProbe.read_dir(dir)
    }
}

/// `asset.trash`'s card waits for the index's first run before it reads the dependents (as every
/// reader of index data does), so a card made during a cold rebuild never says "used by 0 assets"
/// of a used asset.
#[tokio::test] // spec: CORE-157
async fn the_card_waits_for_the_index_before_it_lists_dependents() {
    let gate = Arc::new(GatedIndexWalk::default());
    let fake = Arc::new(FakeUse::default());
    let services = AssetServices::unwired();
    let wired: Arc<dyn AssetUse> = fake.clone();
    let _ = services.asset_use.set(wired);
    let fx = AssetFx::with_probe(lamp_uses_crane, services, gate.clone(), false).await;
    let waiter = gate.clone();
    assert!(
        tokio::task::spawn_blocking(move || waiter.wait_reached())
            .await
            .unwrap(),
        "the index's walk reached the gate"
    );
    let app = fx.app();
    let p = {
        let mut asked =
            std::pin::pin!(fx.call_as(&app, "asset.trash", trash_args(CRANE), Some("k-index")));
        assert!(
            tokio::time::timeout(Duration::from_secs(1), &mut asked)
                .await
                .is_err(),
            "the question waits for the index"
        );
        gate.release();
        pending_of(&asked.await)
    };
    assert_eq!(
        fx.pending_view(&p.confirmation_id).await["facts"]["dependents"],
        json!([format!("{P4}/{LAMP}")])
    );
    fx.shutdown().await;
}

/// An index whose first run failed refuses `asset.trash` with that error, never "no dependents";
/// nothing is asked and nothing moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-157
async fn asset_trash_is_refused_while_the_index_cant_be_built() {
    let gate = Arc::new(GatedIndexWalk::default());
    gate.release();
    let fake = Arc::new(FakeUse::default());
    let services = AssetServices::unwired();
    let wired: Arc<dyn AssetUse> = fake.clone();
    let _ = services.asset_use.set(wired);
    let probe = gate.clone();
    let fx = AssetFx::with_probe(
        move |ws| {
            lamp_uses_crane(ws);
            let canonical = std::fs::canonicalize(ws).unwrap();
            let text = canonical.to_string_lossy().into_owned();
            *probe.fail_root.lock().unwrap() =
                Some(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)));
        },
        services,
        gate.clone(),
        false,
    )
    .await;
    let e = err_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&tkey()))
            .await,
        "an index that can't be built",
    );
    assert_eq!(e.code, "store.io", "{e:?}");
    assert_eq!(fx.pending_count().await, 0, "nothing was asked");
    assert!(asset_path(&fx.ws, CRANE).is_dir());
    fx.shutdown().await;
}

/// A probe that records, the first time the restored crane's manifest is read (the re-seal
/// reads it for the sealed files' hashes), whether the trash entry's `restore.json` was still
/// there.
#[derive(Debug, Default)]
struct WatchReseal {
    record: Mutex<Option<PathBuf>>,
    seen: Mutex<Option<bool>>,
}

impl Probe for WatchReseal {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        let text = path.to_string_lossy();
        if text.ends_with(r"\crane\crane.manifest.json") && !text.contains(".trash") {
            let record = self.record.lock().unwrap().clone();
            if let Some(record) = record {
                self.seen.lock().unwrap().get_or_insert(record.exists());
            }
        }
        SystemProbe.open_read(path)
    }
}

/// A whole asset's restore takes its entry out of the trash right after the move, before the
/// re-seal (which hashes every listed sealed file, seconds for a large asset), so a crash during
/// the re-seal never leaves a listed entry with no payload to block `asset.accept_move`. The
/// re-seal still runs after.
#[tokio::test(start_paused = true)] // spec: CORE-157, CORE-037, ARCH-058
async fn a_restore_takes_its_entry_out_before_it_reseals() {
    let ws = workspace();
    let probe = Arc::new(WatchReseal::default());
    let store = Arc::new(
        Store::new(
            ws.root.clone(),
            ws.state.clone(),
            FailPoints::none(),
            ws.clock.clone(),
            Arc::new(SeqIds::new()),
            probe.clone(),
        )
        .with_machine("testmachine"),
    );
    sealed_version(&ws, &store).await;
    let record = store.trash(&p(ASSET), ASSET_TRASH_REASON).await.unwrap();
    *probe.record.lock().unwrap() = Some(entry_dir(&ws, &record).join("restore.json"));
    store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(
        *probe.seen.lock().unwrap(),
        Some(false),
        "the record was gone when the re-seal read the manifest"
    );
    assert!(
        read_only(&ws.file(&format!("{ASSET}/v1.0.0/a.png"))),
        "re-sealed"
    );
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// A core that starts finds the pending confirmations an app's sessions made in the previous core
/// run (an `EveryCaller` question, a cap prompt) and cancels them: those sessions ended with that
/// core, so no approvable question is left that would do nothing. An agent's question stays: the
/// agent retries with its token.
#[tokio::test] // spec: CORE-157, APP-044, ARCH-055
async fn a_core_restart_cancels_the_apps_pending_questions() {
    let env = TestEnv::new();
    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
    let fake = FakeClock::new();
    let clock: Arc<dyn Clock> = fake.clone();
    let events = Arc::new(EventBus::new(clock.clone()));
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let confirm = |ids: Arc<dyn lil_platform::IdSource>| {
        Confirm::new(
            states.clone(),
            events.clone(),
            clock.clone(),
            ids,
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(30 * 60),
            McpConfirmation::Core,
            FailPoints::none(),
        )
    };
    let request = |caller: &str, session: &str, covers: Vec<lil_protocol::Cover>| {
        lil_core::confirm::ConfirmRequest {
            scope: format!("{caller}|none"),
            idem_key: tkey(),
            tool: "asset.trash".into(),
            args_hash: "h".into(),
            arguments: json!({}),
            caller_kind: caller.into(),
            session_id: session.into(),
            project: None,
            covers,
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        }
    };
    let before = confirm(ids.clone());
    let app_question = before
        .request(request(
            "ui:test",
            "s_app",
            vec![lil_protocol::Cover::Confirm],
        ))
        .await
        .unwrap();
    let app_cap = before
        .request(request("ui:test", "s_app", vec![lil_protocol::Cover::Cap]))
        .await
        .unwrap();
    let agent = before
        .request(request("cli", "s_cli", vec![lil_protocol::Cover::Confirm]))
        .await
        .unwrap();
    drop(before);

    // The next core run, a second later (the same id source, so its ids stay new).
    fake.advance(Duration::from_secs(1));
    let after = confirm(ids.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    events.attach(9, tx);
    events
        .subscribe(9, &["confirmations".to_string()], &Default::default())
        .await;
    after.load(states.suite()).await.unwrap();
    let pending: Vec<String> = after
        .list(ListState::Pending, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(
        pending,
        std::slice::from_ref(&agent.confirmation_id),
        "only the agent's stays"
    );
    let history = after.list(ListState::History, 50).await.unwrap();
    for id in [&app_question.confirmation_id, &app_cap.confirmation_id] {
        let row = history
            .iter()
            .find(|r| &r.id == id)
            .unwrap_or_else(|| panic!("{id}"));
        assert_eq!(row.state.wire(), "cancelled", "{id}");
    }
    let mut cancelled = Vec::new();
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while cancelled.len() < 2 && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
            Ok(Some(line)) => {
                let v: Value = serde_json::from_str(&line).unwrap();
                if v["params"]["data"]["kind"] == "cancelled" {
                    let id = &v["params"]["data"]["confirmation"]["id"];
                    cancelled.push(id.as_str().unwrap().to_string());
                }
            }
            Ok(None) => break,
            Err(_) => {}
        }
    }
    cancelled.sort();
    let mut want = vec![app_question.confirmation_id, app_cap.confirmation_id];
    want.sort();
    assert_eq!(cancelled, want, "each published as cancelled");
    states.close();
}

/// A sealed folder the manifest records nowhere (an unrecorded seal) is no version, so
/// `asset.trash`'s confirmation leaves it out of `facts.versions`.
#[tokio::test] // spec: CORE-157, CORE-038
async fn asset_trash_facts_leave_out_an_unrecorded_sealed_folder() {
    let (fx, _fake) = AssetFx::faked(lamp_uses_crane).await;
    let stray = asset_path(&fx.ws, CRANE).join("v1.2.0");
    write_file(&stray.join("manifest.snapshot.json"), b"{}");
    write_file(&stray.join("crane_b.png"), b"sealed, never recorded");
    let p = pending_of(
        &fx.call_as(&fx.app(), "asset.trash", trash_args(CRANE), Some(&tkey()))
            .await,
    );
    let facts = &fx.pending_view(&p.confirmation_id).await["facts"];
    assert_eq!(facts["versions"], json!(["1.0.0"]), "{facts}");
    fx.shutdown().await;
}
