//! Recorded files that are gone (ARCH-079, CORE-038): when they are `missing`, and when they
//! aren't, because the workspace folder is away or the store is just replacing them.

use lil_core::index::{IndexError, OnDisk, asset_folder_on_disk};

use super::*;

#[tokio::test] // spec: ARCH-079, CORE-038
async fn removed_recorded_files_are_missing_and_recover() {
    let fx = fx();
    let sealed = b"sealed bytes";
    let open_file = b"open run file";
    let manifest = manifest_json(
        "p",
        "a",
        json!({
            "hashes": {"v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed))},
            "candidate_runs": [
                {"run_id": "r_20270101_0800", "status": "selected", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270101_0800/chosen.png", "role": "candidate",
                            "sha256": sha256_bytes(b"chosen")}]},
                {"run_id": "r_20270102_0800", "status": "rejected", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270102_0800/no.png", "role": "candidate",
                            "sha256": sha256_bytes(b"no")}]},
                {"run_id": "r_20270103_0800", "status": "open", "target_version": "1.1.0",
                 "files": [{"path": "candidates/r_20270103_0800/c.png", "role": "candidate",
                            "sha256": sha256_bytes(open_file)}]},
            ],
        }),
    );
    let paths = [
        format!("{ASSET}/a.manifest.json"),
        format!("{ASSET}/v1.0.0/s.png"),
        format!("{ASSET}/candidates/r_20270103_0800/c.png"),
        format!("{ASSET}/candidates/r_20270101_0800/chosen.png"),
        format!("{ASSET}/candidates/r_20270102_0800/no.png"),
        format!("{ASSET}/work/scratch.txt"),
    ];
    fx.write(&paths[0], &manifest);
    fx.write(&paths[1], sealed);
    fx.write(&paths[2], open_file);
    fx.write(&paths[3], b"chosen");
    fx.write(&paths[4], b"no");
    fx.write(&paths[5], b"scratch");
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    for path in &paths {
        outside_remove(&fx.file(path));
    }

    let report = index.reconcile(Scope::All).await.unwrap();
    let mut missing: Vec<&str> = report.missing.iter().map(WsPath::as_str).collect();
    missing.sort_unstable();
    let mut want_missing = vec![paths[0].as_str(), paths[1].as_str(), paths[2].as_str()];
    want_missing.sort_unstable();
    assert_eq!(missing, want_missing, "{report:?}");
    let mut removed: Vec<&str> = report.removed.iter().map(WsPath::as_str).collect();
    removed.sort_unstable();
    let mut want_removed = vec![paths[3].as_str(), paths[4].as_str(), paths[5].as_str()];
    want_removed.sort_unstable();
    assert_eq!(removed, want_removed, "{report:?}");

    let s = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(s.state, FileState::Missing);
    assert_eq!(
        s.sha256,
        Some(sha256_bytes(sealed)),
        "the last SHA-256 is kept"
    );
    for gone in &paths[3..] {
        assert!(
            index.files_of_path(&p(gone)).await.unwrap().is_none(),
            "{gone}"
        );
    }
    let asset = index.asset("p", "a").await.unwrap();
    assert!(asset.is_some(), "the asset row stays with its last values");
    assert_eq!(asset.unwrap().status.as_deref(), Some("candidate"));

    // The sealed file comes back with the same bytes: `ok` again.
    fx.write(&paths[1], sealed);
    index.reconcile(Scope::All).await.unwrap();
    let s = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(s.state, FileState::Ok);
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(
        report.missing.is_empty(),
        "missing is reported once: {report:?}"
    );
}

/// A run with no `status` is open, so a file removed from it is still expected: `missing`, with
/// its last SHA-256, not deleted from the index; a trashed one's is deleted.
#[tokio::test] // spec: ARCH-079, CORE-038, CORE-180
async fn a_removed_file_of_a_run_with_no_status_is_missing() {
    let fx = fx();
    let kept = b"status-less run file";
    let gone = b"trashed run file";
    let manifest = manifest_json(
        "p",
        "a",
        json!({
            "candidate_runs": [
                {"run_id": "r_20270104_0800", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270104_0800/c.png", "role": "candidate",
                            "sha256": sha256_bytes(kept)}]},
                {"run_id": "r_20270105_0800", "target_version": "1.0.0",
                 "trashed_utc": "2027-01-06T08:00:00Z",
                 "files": [{"path": "candidates/r_20270105_0800/t.png", "role": "candidate",
                            "sha256": sha256_bytes(gone)}]},
            ],
        }),
    );
    let paths = [
        format!("{ASSET}/a.manifest.json"),
        format!("{ASSET}/candidates/r_20270104_0800/c.png"),
        format!("{ASSET}/candidates/r_20270105_0800/t.png"),
    ];
    fx.write(&paths[0], &manifest);
    fx.write(&paths[1], kept);
    fx.write(&paths[2], gone);
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    outside_remove(&fx.file(&paths[1]));
    outside_remove(&fx.file(&paths[2]));

    let report = index.reconcile(Scope::All).await.unwrap();
    let missing: Vec<&str> = report.missing.iter().map(WsPath::as_str).collect();
    assert_eq!(missing, [paths[1].as_str()], "{report:?}");
    let removed: Vec<&str> = report.removed.iter().map(WsPath::as_str).collect();
    assert_eq!(removed, [paths[2].as_str()], "{report:?}");
    let row = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Missing);
    assert_eq!(
        row.sha256,
        Some(sha256_bytes(kept)),
        "the last SHA-256 is kept"
    );
    assert!(index.files_of_path(&p(&paths[2])).await.unwrap().is_none());
}

/// The paths of a cold rebuild's `missing`, sorted.
async fn rebuilt_missing(index: &Index) -> Vec<String> {
    let report = index.rebuild().await.unwrap();
    let mut missing: Vec<String> = report
        .missing
        .iter()
        .map(|m| m.as_str().to_string())
        .collect();
    missing.sort();
    missing
}

/// Ruling P2b-R28 finds a run's folder from its files' paths: the `candidates` segment of the
/// asset's own layout, the last one before the run (`projects/<p>/assets/<a>/candidates/<run>`),
/// not the first in the path. With a project and an asset both called `candidates`, the first one
/// is `projects/candidates/`, so the "folder" was `projects/candidates/assets`, which is there:
/// the files of a run that was never on this machine were called `missing`.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn run_folder_uses_the_last_candidates_segment() {
    let fx = fx();
    let asset = "projects/candidates/assets/candidates";
    let away = "r_20270101_0800";
    let here = "r_20270102_0800";
    fx.write(
        &format!("{asset}/candidates.manifest.json"),
        &manifest_json(
            "candidates",
            "candidates",
            json!({"candidate_runs": [open_run("candidates", "candidates", away),
                                      open_run("candidates", "candidates", here)]}),
        ),
    );
    // `here`'s folder is on this machine, without its file; `away`'s isn't.
    fx.write(&format!("{asset}/candidates/{here}/other.png"), b"other");
    let index = fx.open(Arc::new(SystemProbe));

    assert_eq!(
        rebuilt_missing(&index).await,
        [format!("{asset}/candidates/{here}/c.png")],
        "only the file gone from a run folder that is there is missing"
    );
}

/// Ruling P2b-R28's exemption needs the run's folder to be confirmed absent (`NotFound`). A run
/// folder that can't be looked at (any other error taking its identity: access denied, …) gets
/// no exemption: its expected files the walk didn't find are listed as `missing`, as anywhere
/// else, instead of being left out of the index.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn runs_elsewhere_exempts_only_absent_run_folders() {
    let fx = fx();
    let (denied, away) = ("r_20270101_0800", "r_20270102_0800");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", denied), open_run("p", "a", away)]}),
        ),
    );
    // `denied`'s folder is there, without its file, and can't be looked at; `away`'s isn't there.
    fx.write(&format!("{ASSET}/candidates/{denied}/other.png"), b"other");
    let probe = FakeProbe::with(|b| {
        b.denied.insert(denied.to_string());
    });
    let index = fx.open(probe);

    assert_eq!(
        rebuilt_missing(&index).await,
        [format!("{ASSET}/candidates/{denied}/c.png")],
        "a folder that can't be looked at isn't a folder that is absent"
    );
}

/// Every file row, asset and orphan of [`put_asset_a`]'s workspace, as the index has them.
async fn all_rows(index: &Index) -> String {
    let mut files = index.files_of("p", "a").await.unwrap();
    files.extend(index.files_of_path(&p("notes/a.txt")).await.unwrap());
    let assets = index.assets_of("p").await.unwrap();
    let orphans = index.orphans_of("p").await.unwrap();
    format!("{files:#?}\n{assets:#?}\n{orphans:#?}")
}

/// A workspace folder that is missing (moved, deleted, on an unplugged drive) isn't an empty
/// one: every scan fails and changes no row, also when the folder goes away while the scan runs.
/// Once it is back, a scan finds nothing changed.
#[tokio::test] // spec: ARCH-079, CORE-038
async fn a_scan_without_the_workspace_folder_fails_and_changes_nothing() {
    let fx = fx();
    put_asset_a(&fx);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    let before = all_rows(&index).await;
    assert!(before.contains("s.png") && before.contains("lil-conflict"));

    let away = fx.root.with_file_name("ws-away");
    outside_move(&fx.root, &away);
    for scope in [
        Scope::All,
        Scope::Paths(vec![p("notes/a.txt")]),
        Scope::Paths(vec![p("projects"), p(&format!("{ASSET}/a.manifest.json"))]),
    ] {
        let scanned = index.reconcile(scope.clone()).await;
        assert!(
            matches!(scanned, Err(IndexError::Io(_))),
            "{scope:?}: {scanned:?}"
        );
        assert_eq!(all_rows(&index).await, before, "{scope:?}");
    }
    let rebuilt = index.rebuild().await;
    assert!(matches!(rebuilt, Err(IndexError::Io(_))), "{rebuilt:?}");
    assert_eq!(all_rows(&index).await, before, "a cold rebuild");
    outside_move(&away, &fx.root);

    // The folder goes away once the walk has listed its files, when the first one is looked at.
    let gone = Arc::new(AtomicBool::new(true));
    let (hook_gone, root, to) = (gone.clone(), fx.root.clone(), away.clone());
    let installed = probe.hook.set(Box::new(move |_: &Path| {
        if !hook_gone.swap(true, Ordering::SeqCst) {
            outside_move(&root, &to);
        }
    }));
    assert!(installed.is_ok());
    for scope in [Scope::All, Scope::Paths(vec![p("projects")])] {
        gone.store(false, Ordering::SeqCst);
        let scanned = index.reconcile(scope.clone()).await;
        assert!(
            matches!(&scanned, Err(IndexError::Io(why)) if why.contains("folder is missing")),
            "{scope:?}: {scanned:?}"
        );
        assert_eq!(all_rows(&index).await, before, "{scope:?}, midway");
        outside_move(&away, &fx.root);
    }

    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(
        report.missing.is_empty() && report.removed.is_empty() && report.changed.is_empty(),
        "{report:?}"
    );
    assert_eq!(all_rows(&index).await, before);
}

/// Nothing can be told of an asset folder while the workspace folder itself is missing, so no
/// asset is taken for one that moved away.
#[test] // spec: ARCH-079, CORE-154
fn an_asset_folder_is_absent_only_in_a_workspace_that_is_there() {
    let fx = fx();
    assert_eq!(asset_folder_on_disk(&fx.root, "p", "a"), OnDisk::Absent);
    let away = fx.root.with_file_name("ws-away");
    assert_eq!(asset_folder_on_disk(&away, "p", "a"), OnDisk::Unknown);
}

/// A recorded file whose name is free only because the store is replacing it is parked by every
/// scan, never `missing` and never dropped; once the replace has ended, a re-check reads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_record_being_replaced_is_never_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let before = all_rows(&index).await;
    let new = manifest_json("p", "a", json!({"status": "in_review"}));
    let held = HeldReplace::start(&fx, MANIFEST_A, new.clone()).await;
    for scope in [
        Scope::Paths(vec![p(MANIFEST_A)]),
        Scope::Paths(vec![p("projects")]),
        Scope::All,
    ] {
        let report = index.reconcile(scope.clone()).await.unwrap();
        assert_eq!(report.parked, [p(MANIFEST_A)], "{scope:?}: {report:?}");
        assert!(report.missing.is_empty(), "{scope:?}: {report:?}");
        assert_eq!(all_rows(&index).await, before, "{scope:?}");
    }
    held.let_go(LetGo::Finish).await;

    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.changed, [p(MANIFEST_A)], "{report:?}");
    let row = index.files_of_path(&p(MANIFEST_A)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Ok);
    assert_eq!(row.sha256, Some(sha256_bytes(&new)));
    assert!(index.retry_parked().await.unwrap().parked.is_empty());

    // A file that no manifest records keeps its row too.
    let held = HeldReplace::start(&fx, "notes/a.txt", b"b".to_vec()).await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/a.txt")], "{report:?}");
    assert!(!report.removed.contains(&p("notes/a.txt")), "{report:?}");
    held.let_go(LetGo::Finish).await;
}

/// The replace ends after the scan found the name free and before the scan settles what is gone:
/// nothing stands beside the file any more, but the file is there, so it is parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_replace_that_ends_during_the_scan_makes_nothing_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    let held = HeldReplace::start(&fx, MANIFEST_A, manifest_json("p", "a", json!({}))).await;
    // The scan looks at the note after its walk, which found no manifest.
    let held = Mutex::new(Some(held));
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) == "a.txt"
            && let Some(held) = held.lock().unwrap().take()
        {
            handle.block_on(held.let_go(LetGo::Finish));
        }
    }));
    assert!(installed.is_ok());
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(report.missing.is_empty(), "{report:?}");
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.changed, [p(MANIFEST_A)], "{report:?}");
}

/// A replace that stopped leaves its backup beside the free name. It no longer runs, so it holds
/// nothing back: the record is `missing` at the next re-check, and no longer parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_record_whose_replace_stopped_is_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let held = HeldReplace::start(&fx, MANIFEST_A, manifest_json("p", "a", json!({}))).await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    held.let_go(LetGo::Stop).await;
    let left = std::fs::read_dir(fx.file(ASSET))
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().contains(".lil-bak-")
        })
        .count();
    assert_eq!(left, 1, "the backup stays for recovery");

    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.missing, [p(MANIFEST_A)], "{report:?}");
    assert!(report.parked.is_empty(), "{report:?}");
}

/// What another running program's id stands on can't be told from its replace, so the record is
/// parked, but not for good: it is taken for gone at the last re-check. (Process 4 is Windows'
/// own, which always runs: here it stands for a program that got a dead core's id.)
#[tokio::test] // spec: ARCH-079, CORE-038
async fn a_record_beside_a_strangers_leftover_is_missing_after_the_last_recheck() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    fx.write(&format!("{ASSET}/.a.manifest.json.lil-tmp-4-1"), b"{}");
    outside_remove(&fx.file(MANIFEST_A));
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    let parked = index.now();
    for at in [1, 3, 7, 15] {
        let due = parked + Duration::from_secs(at);
        let report = index.retry_parked_due(due).await.unwrap();
        assert_eq!(report.parked, [p(MANIFEST_A)], "{at} s: {report:?}");
    }
    let last = parked + Duration::from_secs(31);
    let report = index.retry_parked_due(last).await.unwrap();
    assert_eq!(report.missing, [p(MANIFEST_A)], "{report:?}");
    assert!(report.parked.is_empty(), "{report:?}");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(report.parked.is_empty(), "a later scan: {report:?}");
    let row = index.files_of_path(&p(MANIFEST_A)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Missing);
}
