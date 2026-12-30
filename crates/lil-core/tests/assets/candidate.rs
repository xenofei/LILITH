//! A run of files the suite made itself (`pipeline::open_run`, `pipeline::plan_run`; CORE-023):
//! what the import tools never give it.

use super::*;
use lil_core::pipeline::{NewRun, Opened, RecordOutcome, StagedFile, open_run, plan_run};
use lil_schema::{Actor, ActorKind};

/// The files `files` (name, bytes, further keys) staged in one handle, without a trust record.
async fn staged(fx: &Fx, open: &OpenWorkspace, files: &[(&str, &[u8], Value)]) -> Vec<StagedFile> {
    let handle = open.store.staging_handle().await.unwrap();
    let mut staged = Vec::new();
    for (name, bytes, entry) in files {
        let source = fx.outside(name, bytes);
        let (from, sha256) = open
            .store
            .stage_copy(&handle, &source, name, Writer::Other)
            .await
            .unwrap();
        staged.push(StagedFile {
            from,
            name: (*name).to_string(),
            sha256,
            entry: entry.as_object().unwrap().clone(),
            trust: None,
        });
    }
    staged
}

fn plan(
    fx: &Fx,
    opened: Opened,
    files: Vec<StagedFile>,
    also: ManifestEdit,
) -> (RecordPlan, Vec<String>) {
    let run = NewRun {
        project: "sketchbook".into(),
        asset_id: KITE.into(),
        asset_type: "image".into(),
        files,
        recipe: Some(json!({"tool": "test"})),
        also: Some(also),
        by: StatusBy::Cli,
        actor: Actor {
            kind: ActorKind::Cli,
            task_id: None,
            conversation_id: None,
            session_id: None,
        },
        who: Writer::Other,
        progress: "made two pictures".into(),
    };
    plan_run(&fx.ws_id(), opened, run).unwrap()
}

async fn apply(open: &OpenWorkspace, plan: RecordPlan) -> Result<RecordOutcome, StoreError> {
    let events = EventBus::new(FakeClock::new());
    apply_record(
        &open.store,
        &open.index,
        &events,
        &open.ws.id,
        "2026-10-16",
        plan,
    )
    .await
}

#[tokio::test] // spec: CORE-023, CORE-026
async fn a_made_runs_file_keys_and_the_further_change_reach_the_manifest() {
    let fx = Fx::new();
    let open = fx.open().await;
    let opened = open_run(&open.store, "sketchbook", KITE).await.unwrap();
    let run = opened.run_id().to_string();
    let files = staged(
        &fx,
        &open,
        &[
            (
                "one.png",
                b"one",
                json!({"seed": 7, "take": 1, "primary": true, "path": "x", "sha256": "x"}),
            ),
            ("two.png", b"two", json!({"take": 1, "role": "preview"})),
        ],
    )
    .await;
    let also: ManifestEdit = Arc::new(|m| {
        assert_eq!(m.view().candidate_runs.len(), 1, "the run comes first");
        m.set("tags", json!(["made"]));
        Ok(())
    });
    let (plan, refs) = plan(&fx, opened, files, also);
    let lock = open.store.version_lock("sketchbook", KITE);
    assert!(lock.try_lock().is_err(), "the plan holds the version lock");
    let done = apply(&open, plan).await.unwrap();
    assert!(lock.try_lock().is_ok(), "the applied plan lets it go");

    let expected: Vec<String> = ["one.png", "two.png"]
        .iter()
        .map(|f| format!("lil://{}/sketchbook/{KITE}@candidate/{run}/{f}", fx.ws_id()))
        .collect();
    assert_eq!(refs, expected);
    assert_eq!(done.handoff.refs, expected);
    let m = fx.manifest(KITE);
    assert_eq!(m["tags"], json!(["made"]), "{m}");
    assert!(m.get("trust").is_none(), "{m}");
    let entry = run_of(&m, &run);
    assert_eq!(entry["recipe"], json!({"tool": "test"}), "{entry}");
    let cli = json!({"kind": "cli"});
    assert_eq!(
        entry["files"],
        json!([
            {"path": format!("candidates/{run}/one.png"), "role": "candidate",
             "sha256": sha256_bytes(b"one"), "seed": 7, "take": 1, "primary": true, "actor": cli},
            {"path": format!("candidates/{run}/two.png"), "role": "preview",
             "sha256": sha256_bytes(b"two"), "take": 1, "actor": cli},
        ])
    );
    fx.shutdown().await;
}

/// The further change is part of the run's own manifest edit: when it is refused, no run is
/// recorded either.
#[tokio::test] // spec: CORE-023
async fn a_refused_further_change_records_no_run() {
    let fx = Fx::new();
    let open = fx.open().await;
    let opened = open_run(&open.store, "sketchbook", KITE).await.unwrap();
    let files = staged(&fx, &open, &[("one.png", b"one", json!({}))]).await;
    let also: ManifestEdit = Arc::new(|_| Err(StoreError::Invalid("no".into())));
    let (plan, _) = plan(&fx, opened, files, also);
    apply(&open, plan).await.unwrap_err();
    assert!(!manifest_file(&fx.ws, KITE).exists());
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-023
async fn a_run_isnt_opened_on_a_damaged_manifest_and_nothing_is_left() {
    // Keys, but no `asset_id`.
    let fx = Fx::with(|ws| write_file(&manifest_file(ws, KITE), br#"{"type": "image"}"#));
    let open = fx.open().await;
    let dir = fx.path(KITE_DIR);
    let before = tree(&dir);
    let e = open_run(&open.store, "sketchbook", KITE).await.unwrap_err();
    assert!(matches!(e, StoreError::NeedsRepair(_)), "{e:?}");
    assert_eq!(tree(&dir), before);
    let lock = open.store.version_lock("sketchbook", KITE);
    assert!(lock.try_lock().is_ok(), "the lock isn't kept");
    fx.shutdown().await;
}
