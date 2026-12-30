//! Reconcile (CORE-041): what a scan reads, keeps and gives up, and the calls that wait for the
//! first reconcile.

use lil_core::index::ReconcileOrder;

use super::*;

#[tokio::test] // spec: CORE-041
async fn reconcile_hashes_only_changed_files() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    fx.write("notes/c.txt", b"c");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    let first = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(first.hashed, 3, "{first:?}");
    assert_eq!(first.changed.len(), 3, "{first:?}");

    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(second.hashed, 0, "{second:?}");
    assert_eq!(second.unchanged, 3, "{second:?}");
    assert!(second.changed.is_empty());

    fx.write("notes/b.txt", b"bigger b");
    let third = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(third.hashed, 1, "{third:?}");
    assert_eq!(third.changed, [p("notes/b.txt")]);
    let rows = index.files_of_path(&p("notes/b.txt")).await.unwrap();
    assert_eq!(rows.and_then(|r| r.sha256), Some(sha256_bytes(b"bigger b")));
}

/// Files an outside program left under names the store refuses to write (`COM0.png`, a
/// console device's `CONIN$`, a path over the 180-character budget) don't fail the
/// reconcile: they stay indexed, and the report names them in `invalid_names` (plan 4c
/// follow-up 3, concern 5; Appendix E).
#[tokio::test] // spec: CORE-041
async fn reconcile_carries_on_past_a_reserved_file_name() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/COM0.png", b"com zero");
    // `CONIN$` opens the console unless spelled verbatim.
    let conin = PathBuf::from(format!(
        r"\\?\{}",
        fx.file("notes").join("CONIN$").display()
    ));
    write_file(&conin, b"console in");
    let long = format!("notes/{}.png", "l".repeat(190));
    let verbatim = PathBuf::from(format!(r"\\?\{}", fx.file(&long).display()));
    write_file(&verbatim, b"long");
    let index = fx.open(Arc::new(SystemProbe));
    let report = index
        .reconcile(Scope::All)
        .await
        .expect("the reconcile carries on");
    assert_eq!(report.hashed, 4, "{report:?}");
    assert_eq!(report.changed.len(), 4, "{report:?}");
    assert!(report.changed.contains(&p("notes/a.txt")), "{report:?}");
    let invalid: Vec<&str> = report.invalid_names.iter().map(WsPath::as_str).collect();
    assert_eq!(
        invalid,
        ["notes/COM0.png", "notes/CONIN$", long.as_str()],
        "{report:?}"
    );
    let a = index.files_of_path(&p("notes/a.txt")).await.unwrap();
    assert_eq!(a.and_then(|r| r.sha256), Some(sha256_bytes(b"a")));
    let hashes = index.file_hashes().await.unwrap();
    for bytes in [b"com zero".as_slice(), b"console in"] {
        assert!(
            hashes.contains(&sha256_bytes(bytes)),
            "indexed as an ordinary file"
        );
    }
}

#[tokio::test] // spec: CORE-041, ARCH-075
async fn store_writes_feed_the_index_without_rehashing() {
    let fx = fx();
    let state = Arc::new(
        StateDb::open(
            &fx.root.parent().unwrap().join("local-st").join("state.db"),
            StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let store = Store::new(
        fx.root.clone(),
        state,
        FailPoints::none(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    store.set_sink(index.clone());

    let written = store
        .write(
            &p("notes/new.txt"),
            b"from the store".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    assert_eq!(
        probe.reads("new.txt"),
        0,
        "the index never re-read the store's file"
    );
    let row = index
        .files_of_path(&p("notes/new.txt"))
        .await
        .unwrap()
        .expect("a row");
    assert_eq!(row.sha256.as_deref(), Some(written.sha256.as_str()));
    assert_eq!(row.identity, Some(written.identity));
    assert_eq!(row.state, FileState::Ok);

    // A manifest written by the store becomes an asset row.
    let manifest = p("projects/p/assets/a/a.manifest.json");
    store
        .write(
            &manifest,
            manifest_json("p", "a", json!({})),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    let asset = index.asset("p", "a").await.unwrap().expect("an asset row");
    assert_eq!(asset.manifest, manifest);
    assert_eq!(asset.status.as_deref(), Some("candidate"));

    // Nothing left to hash at the next reconcile.
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 0, "{report:?}");
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn volume_without_stable_ids_ignores_id_churn() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    let old = filetime(NOW - 3600);
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        b.churn = true;
        b.last_write.insert("a.txt".into(), old);
        b.last_write.insert("b.txt".into(), old);
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    fx.clock.advance(Duration::from_secs(60));
    probe.next_epoch();
    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        second.hashed, 0,
        "FileId and ChangeTime churn is ignored: {second:?}"
    );
    assert_eq!(second.unchanged, 2);

    // On a stable volume a FileId change alone is a change.
    probe.set(|b| {
        b.volume = Volume::Fs("NTFS");
        b.churn = false;
    });
    index.reconcile(Scope::All).await.unwrap();
    let settled = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(settled.hashed, 0, "{settled:?}");
    probe.set(|b| {
        b.file_ids.insert("a.txt".into(), [7; 16]);
    });
    let moved = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(moved.hashed, 1, "{moved:?}");
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn recent_mtime_is_hashed_on_volumes_without_stable_ids() {
    let fx = fx();
    fx.write("notes/recent.txt", b"first");
    fx.write("notes/older.txt", b"first");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        // Written 1 s before the scan, and an hour before it.
        b.last_write.insert("recent.txt".into(), filetime(NOW - 1));
        b.last_write
            .insert("older.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    // Rewritten with the same size inside the same 2-second FAT tick: size and last write
    // match the row, but the recent one is hashed anyway.
    fx.write("notes/recent.txt", b"other");
    fx.write("notes/older.txt", b"other");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 1, "{report:?}");
    assert_eq!(report.changed, [p("notes/recent.txt")]);
    let recent = index
        .files_of_path(&p("notes/recent.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recent.sha256, Some(sha256_bytes(b"other")));
}

#[tokio::test] // spec: CORE-041, ARCH-079
async fn cloud_placeholder_is_indexed_but_never_read() {
    let fx = fx();
    fx.write("notes/cloud.png", b"only in the cloud");
    fx.write("notes/local.png", b"here");
    let probe = FakeProbe::with(|b| {
        b.placeholders.insert("cloud.png".into());
    });
    let index = fx.open(probe.clone());
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.cloud_only, [p("notes/cloud.png")]);
    index.rebuild().await.unwrap();
    index.verify_pending(100).await.unwrap();
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        probe.reads("cloud.png"),
        0,
        "a placeholder is never opened for reading"
    );
    let row = index
        .files_of_path(&p("notes/cloud.png"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.state, FileState::CloudOnly);
    assert_eq!(row.size, 17);
}

#[tokio::test] // spec: CORE-041
async fn refs_cross_folder_move_changes_id_without_a_false_change() {
    let fx = fx();
    let from = "projects/p/assets/a/candidates/r_20270115_0800/x.png";
    let to = "projects/p/assets/a/v1.0.0/x.png";
    fx.write(from, b"chosen");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("ReFS");
        b.refs_ids = true;
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    let before = index.files_of_path(&p(from)).await.unwrap().unwrap();

    // The store moves the file and reports the identity it has after the move.
    outside_move(&fx.file(from), &fx.file(to));
    let identity = probe.identity(&fx.file(to)).unwrap();
    assert_ne!(Some(identity.file_id), before.identity.map(|i| i.file_id));
    index
        .applied(&[StoreEvent {
            path: p(to),
            kind: ChangeKind::MovedFrom(p(from)),
            sha256: Some(sha256_bytes(b"chosen")),
            identity: Some(identity),
        }])
        .await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 0, "{report:?}");
    assert!(report.changed.is_empty(), "{report:?}");
    assert!(index.files_of_path(&p(from)).await.unwrap().is_none());
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn volume_info_error_counts_as_no_stable_ids() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fails;
        b.churn = true;
        b.last_write.insert("a.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    assert_eq!(index.reconcile(Scope::All).await.unwrap().hashed, 1);
    probe.next_epoch();
    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(second.hashed, 0, "{second:?}");
    fx.write("notes/a.txt", b"longer a");
    let third = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(third.hashed, 1, "a size change still counts: {third:?}");
}

/// A removal the store applies while a reconcile's walk runs isn't undone for the conflict
/// copies the walk saw: the reconcile writes them whole, then applies the removal once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn a_store_removal_during_a_reconcile_keeps_its_conflict_copies_out() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({})),
    );
    fx.write(
        &format!("{ASSET}/work/s.blend.lil-conflict-20270101T080000Z"),
        b"an outside save",
    );
    fx.write("projects/p/assets/z/zz.txt", b"z");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap().len(), 1);

    // While the next reconcile looks at zz.txt (the walk has listed the copy), the store moves
    // asset `a` to the trash and says so.
    let fired = Arc::new(AtomicBool::new(false));
    // Weak: the index holds the probe, which holds this hook.
    let (hook_index, root) = (Arc::downgrade(&index), fx.root.clone());
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) != "zz.txt" || fired.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(hook_index) = hook_index.upgrade() else {
            return;
        };
        outside_move(
            &native(&root, ASSET),
            &native(&root, ".trash/e_1/payload/a"),
        );
        handle.block_on(hook_index.applied(&[StoreEvent {
            path: p(ASSET),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }]));
    }));
    assert!(installed.is_ok());
    index.reconcile(Scope::All).await.unwrap();

    assert_eq!(index.files_of("p", "a").await.unwrap(), Vec::new());
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
}

/// A removal the store reports (an asset folder moved to the trash, a run moved away) takes
/// the conflict copies under it out of the orphans at once, as it takes the file rows: no
/// reconcile has to see them gone first.
#[tokio::test] // spec: CORE-038
async fn store_removal_clears_its_conflict_copies() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({})),
    );
    let copy = format!("{ASSET}/work/s.blend.lil-conflict-20270101T080000Z");
    fx.write(&copy, b"an outside save");
    fx.write(&format!("{ASSET}/work/s.blend"), b"the core's");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), [p(&copy)]);

    outside_move(&fx.file(ASSET), &fx.file(".trash/e_1/payload/a"));
    index
        .applied(&[StoreEvent {
            path: p(ASSET),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }])
        .await;
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
}

/// After a folder is renamed only in case (the project's or the asset's), a manifest that stops
/// parsing (a merge conflict, say) keeps the asset's expected files: a recorded file deleted
/// afterwards is listed as `missing`, never forgotten.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn a_case_only_rename_then_a_broken_manifest_keeps_its_expected_files() {
    for (from, to) in [("projects/p", "projects/P"), (ASSET, "projects/p/assets/A")] {
        let fx = fx();
        let x = b"sealed x".as_slice();
        fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
        fx.write(
            &format!("{ASSET}/a.manifest.json"),
            &manifest_json(
                "p",
                "a",
                json!({"approved_version": "1.0.0",
                       "hashes": {"v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x))}}),
            ),
        );
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();

        outside_move(&fx.file(from), &fx.file(to));
        index.reconcile(Scope::All).await.unwrap();
        let asset = if from == ASSET {
            to.to_string()
        } else {
            format!("{to}/assets/a")
        };
        fx.write(
            &format!("{asset}/a.manifest.json"),
            b"{not json <<<<<<< HEAD",
        );
        index.reconcile(Scope::All).await.unwrap();
        let sealed = format!("{asset}/v1.0.0/x.png");
        outside_remove(&fx.file(&sealed));
        let report = index.reconcile(Scope::All).await.unwrap();
        let missing: Vec<String> = report
            .missing
            .iter()
            .map(|m| m.as_str().to_lowercase())
            .collect();
        assert_eq!(
            missing,
            [sealed.to_lowercase()],
            "{from} renamed to {to}: {report:?}"
        );
    }
}

/// After a project folder is renamed only in case, a manifest change read with the folder's new
/// spelling (a run and a version added) leaves one asset row for the folder, not a second one
/// beside the stale row, so nothing it records is called an orphan.
#[tokio::test] // spec: CORE-038, CORE-047
async fn a_case_only_rename_then_a_manifest_change_keeps_one_asset_row() {
    let fx = fx();
    let (r1, r2) = ("r_20270101_0800", "r_20270102_0800");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", r1)]}),
        ),
    );
    fx.write(&format!("{ASSET}/candidates/{r1}/c.png"), b"r1");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());

    outside_move(&fx.file("projects/p"), &fx.file("projects/P"));
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());

    // The manifest records a second run and a sealed version, written the new way.
    let signed = json!({"by": "user", "date": "2027-01-02", "version": "1.0.0"});
    let mut second = open_run("p", "a", r2);
    second["status"] = json!("selected");
    second["signed_off"] = signed;
    fx.write(
        "projects/P/assets/a/a.manifest.json",
        &manifest_json(
            "p",
            "a",
            json!({"approved_version": "1.0.0",
                   "candidate_runs": [open_run("p", "a", r1), second]}),
        ),
    );
    fx.write(&format!("projects/P/assets/a/candidates/{r2}/c.png"), b"r2");
    fx.write("projects/P/assets/a/v1.0.0/manifest.snapshot.json", b"{}");
    index.reconcile(Scope::All).await.unwrap();

    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
    let rows =
        index.assets_of("p").await.unwrap().len() + index.assets_of("P").await.unwrap().len();
    assert_eq!(rows, 1, "one asset row for the folder");
}

/// `project.status`'s orphans (CORE-038) come from the index's rows, not from a walk of the disk:
/// the `candidates/<run>` folders holding an indexed file whose run the asset's manifest doesn't
/// list, and the `v<semver>` folders holding an indexed `manifest.snapshot.json` whose version is
/// neither the manifest's `approved_version` nor a run's `signed_off.version`. An asset folder
/// without a manifest records nothing; one whose manifest doesn't parse is skipped. Conflict
/// copies (`*.lil-conflict-*`) under the project's folder are listed too. Run ids and the
/// project compare without regard to case. The disk changing unseen changes nothing until the
/// index hears of it.
#[tokio::test] // spec: CORE-038, ARCH-075
async fn orphans_come_from_index_rows() {
    let fx = fx();
    let signed = json!({"by": "user", "date": "2027-01-01", "version": "1.1.0"});
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({
                "approved_version": "1.0.0",
                "candidate_runs": [
                    {"run_id": "r_20270101_0800", "status": "selected", "signed_off": signed,
                     "files": [{"path": "candidates/r_20270101_0800/chosen.png",
                                "role": "candidate"}]},
                    open_run("p", "a", "r_20270102_0800"),
                ],
            }),
        ),
    );
    let on_disk = [
        // Recorded: the approved version, the signed-off one, and both runs (one folder spelled
        // in other capitals).
        "a/v1.0.0/manifest.snapshot.json",
        "a/v1.0.0/s.png",
        "a/v1.1.0/manifest.snapshot.json",
        "a/candidates/r_20270101_0800/rest.png",
        "a/candidates/R_20270102_0800/c.png",
        // Orphans: a run and a version the manifest doesn't list.
        "a/candidates/r_20270103_0800/left.png",
        "a/candidates/r_20270103_0800/sub/deeper.png",
        "a/v2.0.0/manifest.snapshot.json",
        "a/v2.0.0/s.png",
        // Not a sealed version: no snapshot.
        "a/v3.0.0/s.png",
        // An asset folder without a manifest: everything in it is an orphan.
        "b/candidates/r_20270101_0800/x.png",
        "b/v1.0.0/manifest.snapshot.json",
        // A manifest that doesn't parse: its folders aren't judged.
        "c/c.manifest.json",
        "c/candidates/r_20270101_0800/x.png",
        "c/v1.0.0/manifest.snapshot.json",
        // A conflict copy (never indexed as a file) is an orphan wherever it is.
        "a/work/scene.blend.lil-conflict-20270101T080000Z",
    ];
    for rel in on_disk {
        let bytes: &[u8] = if rel.ends_with("c.manifest.json") {
            b"{not json"
        } else {
            rel.as_bytes()
        };
        fx.write(&format!("projects/p/assets/{rel}"), bytes);
    }
    // Other projects' folders, one whose name starts with this one's.
    fx.write(
        "projects/pp/assets/d/candidates/r_20270101_0800/x.png",
        b"pp",
    );
    fx.write("projects/q/assets/d/v1.0.0/manifest.snapshot.json", b"q");
    fx.write(
        "projects/p/notes.txt.lil-conflict-20270101T080000Z",
        b"notes",
    );
    fx.write("projects/q/notes.txt.lil-conflict-20270101T080000Z", b"q");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();

    let want = [
        "projects/p/assets/a/candidates/r_20270103_0800",
        "projects/p/assets/a/v2.0.0",
        "projects/p/assets/a/work/scene.blend.lil-conflict-20270101T080000Z",
        "projects/p/assets/b/candidates/r_20270101_0800",
        "projects/p/assets/b/v1.0.0",
        "projects/p/notes.txt.lil-conflict-20270101T080000Z",
    ];
    let orphans = |project: &'static str| {
        let index = index.clone();
        async move {
            index
                .orphans_of(project)
                .await
                .unwrap()
                .iter()
                .map(|o| o.as_str().to_string())
                .collect::<Vec<String>>()
        }
    };
    assert_eq!(orphans("p").await, want);
    assert_eq!(orphans("P").await, want, "the project in any case");
    assert_eq!(
        orphans("pp").await,
        ["projects/pp/assets/d/candidates/r_20270101_0800"]
    );

    // From the rows: what changes on disk unseen changes nothing until the index hears of it.
    outside_remove(&fx.file("projects/p/assets/a/v2.0.0/manifest.snapshot.json"));
    let late = "projects/p/assets/b/work/b.txt.lil-conflict-20270102T080000Z";
    fx.write(late, b"late");
    assert_eq!(orphans("p").await, want);
    // A scoped reconcile that names the new conflict copy lists it.
    index.reconcile(Scope::Paths(vec![p(late)])).await.unwrap();
    let mut with_late: Vec<&str> = want.to_vec();
    with_late.push(late);
    with_late.sort_unstable();
    assert_eq!(orphans("p").await, with_late);
    // A whole one sees the snapshot gone: no sealed version there any more.
    index.reconcile(Scope::All).await.unwrap();
    with_late.retain(|o| *o != want[1]);
    assert_eq!(orphans("p").await, with_late);
    // A conflict copy removed is gone at the next reconcile of its path.
    outside_remove(&fx.file(late));
    index.reconcile(Scope::Paths(vec![p(late)])).await.unwrap();
    with_late.retain(|o| *o != late);
    assert_eq!(orphans("p").await, with_late);
}

#[tokio::test] // spec: CORE-047, ARCH-079
async fn manifest_disagreeing_with_its_folder_is_needs_repair() {
    let env = TestEnv::new();
    let ws = canonical(&env.copy_fixture_workspace("copy"));
    let assets = ws.join("projects").join("sketchbook").join("assets");
    let original = assets
        .join("chr_paper_crane")
        .join("chr_paper_crane.manifest.json");
    let copy = assets
        .join("chr_paper_crane_copy")
        .join("chr_paper_crane.manifest.json");
    let bytes = std::fs::read(&original).unwrap();
    write_file(&copy, &bytes);
    let index = Arc::new(
        Index::open(
            &env.root().join("local").join("index.db"),
            &ws,
            Arc::new(SystemProbe),
        )
        .unwrap(),
    );
    let report = index.rebuild().await.unwrap();
    assert_eq!(
        report.needs_repair,
        [p(
            "projects/sketchbook/assets/chr_paper_crane_copy/chr_paper_crane.manifest.json"
        )]
    );
    let first = index
        .asset("sketchbook", "chr_paper_crane")
        .await
        .unwrap()
        .unwrap();
    let second = index
        .asset("sketchbook", "chr_paper_crane_copy")
        .await
        .unwrap()
        .unwrap();
    // The copy is the folder whose manifest disagrees; the original shares its creation UUID,
    // so it needs repair too until one of them is made independent (CORE-154).
    assert!(first.needs_repair);
    assert!(second.needs_repair);
    assert_eq!(
        first.repair,
        Some(
            serde_json::json!({"kind": "duplicate_uuid", "other": "sketchbook/chr_paper_crane_copy"})
        )
    );
    assert_eq!(
        second.repair,
        Some(serde_json::json!({"kind": "copy", "other": "sketchbook/chr_paper_crane"}))
    );
    let uuid = Some("6f1c2a3e-8b4d-4c5e-9a7b-1d2e3f405162".to_string());
    assert_eq!(first.creation_uuid, uuid);
    assert_eq!(second.creation_uuid, uuid);
    assert_eq!(std::fs::read(&original).unwrap(), bytes, "never rewritten");
    assert_eq!(std::fs::read(&copy).unwrap(), bytes, "never rewritten");
}

#[tokio::test] // spec: CORE-041
async fn reconcile_never_follows_a_junction() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    let outside = fx.root.parent().unwrap().join("outside");
    write_file(&outside.join("secret.txt"), b"outside the workspace");
    write_file(&outside.join("deeper").join("x.txt"), b"x");
    junction(&fx.file("notes/link"), &outside);
    let index = fx.open(Arc::new(SystemProbe));
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.changed, [p("notes/a.txt")], "{report:?}");
    let report = index
        .reconcile(Scope::Paths(vec![p("notes/link")]))
        .await
        .unwrap();
    assert!(report.changed.is_empty(), "{report:?}");
    assert!(
        index
            .files_of_path(&p("notes/link/secret.txt"))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-041, ARCH-079
async fn manifests_first_reconcile_judges_files_against_the_new_manifest() {
    let fx = fx();
    let run = "candidates/r_20270115_0800";
    let candidate = format!("{ASSET}/{run}/c.png");
    let with_hash = |bytes: &[u8]| {
        manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [{"run_id": "r_20270115_0800", "status": "open",
                "target_version": "1.0.0",
                "files": [{"path": format!("{run}/c.png"), "role": "candidate",
                           "sha256": sha256_bytes(bytes)}]}]}),
        )
    };
    fx.write(&candidate, b"first");
    fx.write(&format!("{ASSET}/a.manifest.json"), &with_hash(b"first"));
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.recorded_hash(&p(&candidate)).await.unwrap(),
        Some(sha256_bytes(b"first"))
    );

    // The candidate and its manifest change together. When the candidate is looked at, the
    // index already records the new manifest's hash for it.
    let seen = Arc::new(Mutex::new(None));
    // Weak: the index holds the probe, which holds this hook, so a strong reference would be a
    // cycle that keeps index.db open after the test.
    let (hook_index, hook_seen, target) =
        (Arc::downgrade(&index), seen.clone(), fx.file(&candidate));
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if path == target {
            let Some(hook_index) = hook_index.upgrade() else {
                return;
            };
            let recorded = handle
                .block_on(hook_index.recorded_hash(&WsPath::parse(&candidate).unwrap()))
                .unwrap();
            *hook_seen.lock().unwrap() = Some(recorded);
        }
    }));
    assert!(installed.is_ok());
    fx.write(&format!("{ASSET}/{run}/c.png"), b"second!");
    fx.write(&format!("{ASSET}/a.manifest.json"), &with_hash(b"second!"));
    probe.order.lock().unwrap().clear();
    index
        .reconcile_ordered(Scope::All, ReconcileOrder::ManifestsFirst)
        .await
        .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        Some(Some(sha256_bytes(b"second!"))),
        "the candidate was judged against the old manifest"
    );
    let order = probe.order.lock().unwrap().clone();
    let first_other = order.iter().position(|n| !n.ends_with(".manifest.json"));
    let last_manifest = order.iter().rposition(|n| n.ends_with(".manifest.json"));
    assert!(last_manifest < first_other, "manifests first: {order:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089, CORE-041
async fn read_tools_wait_for_the_first_reconcile() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = tokio::time::timeout(DEADLINE, hub.open(&ws))
        .await
        .expect("the open never waits for the first reconcile")
        .unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    let call_ctx = ctx(&open, &hub);
    let pending = tokio::spawn(async move { call(&call_ctx, "assets.query", json!({})).await });
    // The index itself answers meanwhile; the tool waits.
    let direct = open.index.assets(query()).await.unwrap();
    assert_eq!(direct.total, 0);
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        !pending.is_finished(),
        "assets.query answered before the first reconcile"
    );

    probe.release();
    let page = tokio::time::timeout(DEADLINE, pending)
        .await
        .expect("assets.query never answered")
        .unwrap()
        .unwrap();
    assert_eq!(page["total"], 2, "{page}");
    assert_eq!(
        ids(&page),
        ["sketchbook/chr_paper_crane", "sketchbook/prop_signal_lamp"]
    );
    drop(open);
    hub.close_all().await;
}

/// The same-bytes check's bound on its wait for the first reconcile (`asset_tools`'
/// `SAME_BYTES_WAIT`).
const SAME_BYTES_WAIT: Duration = Duration::from_secs(5);

// Tokio's clock is paused, and the test moves it: no real 5 s pass.
#[tokio::test(start_paused = true)] // spec: CORE-168, ARCH-089
async fn import_waits_for_the_first_reconcile_only_so_long() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    // The import is made while the first reconcile is held: once the bound has passed,
    // whether its bytes are new isn't checked, and it says so.
    let source = env.root().join("import-src").join("kite.png");
    write_file(&source, b"kite one");
    let mut reg = Registry::new();
    lil_core::tools::register_asset_tools(&mut reg, &lil_core::tools::AssetServices::unwired());
    let call_ctx = ctx(&open, &hub);
    let args = json!({"project": "sketchbook", "asset_id": "prop_kite", "type": "image",
                      "files": [source.to_string_lossy()], "mode": "copy"});
    let started = tokio::time::Instant::now();
    let running = tokio::spawn(async move {
        let import = reg.get("asset.import").expect("asset.import is registered");
        import.run(&call_ctx, args).await
    });
    // The held reconcile is a blocking task, so the paused clock never moves on its own: the
    // test moves it 100 ms at a time, giving the import's own file work, on blocking threads, a
    // real millisecond between steps. The loop ends on a real-time deadline, not a step count,
    // so a loaded machine can't run out of steps before the import reaches its bound.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !running.is_finished() && std::time::Instant::now() < deadline {
        tokio::time::advance(Duration::from_millis(100)).await;
        std::thread::sleep(Duration::from_millis(1));
        tokio::task::yield_now().await;
    }
    assert!(
        running.is_finished(),
        "the import was still waiting for the first reconcile after 30 s of real time"
    );
    let out = running.await.unwrap().unwrap();
    assert!(started.elapsed() >= SAME_BYTES_WAIT, "it waited first");
    let warnings = &out.structured["warnings"];
    assert_eq!(
        warnings,
        &json!([
            "whether the workspace already has these files' bytes wasn't checked: the \
             workspace is still being indexed"
        ]),
        "{warnings}"
    );

    probe.release();
    drop(open);
    hub.close_all().await;
}

// Tokio's clock is paused, and the test moves it, as above.
#[tokio::test(start_paused = true)] // spec: CORE-168, ARCH-089
async fn the_wait_for_the_first_reconcile_leaves_the_version_lock_free() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    let source = env.root().join("import-src").join("kite.png");
    write_file(&source, b"kite one");
    let mut reg = Registry::new();
    lil_core::tools::register_asset_tools(&mut reg, &lil_core::tools::AssetServices::unwired());
    let call_ctx = ctx(&open, &hub);
    let args = json!({"project": "sketchbook", "asset_id": "prop_kite", "type": "image",
                      "files": [source.to_string_lossy()], "mode": "copy"});
    let started = tokio::time::Instant::now();
    let running = tokio::spawn(async move {
        let import = reg.get("asset.import").expect("asset.import is registered");
        import.run(&call_ctx, args).await
    });
    // While the import waits for the first reconcile, a sign-off, a trash or another import
    // of the asset can take its version lock.
    let lock = open.store.version_lock("sketchbook", "prop_kite");
    let mut checked = 0;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !running.is_finished() && std::time::Instant::now() < deadline {
        if started.elapsed() < SAME_BYTES_WAIT - Duration::from_millis(200) {
            assert!(
                lock.try_lock().is_ok(),
                "the version lock is held {:?} into the wait",
                started.elapsed()
            );
            checked += 1;
        }
        tokio::time::advance(Duration::from_millis(100)).await;
        std::thread::sleep(Duration::from_millis(1));
        tokio::task::yield_now().await;
    }
    assert!(checked > 0, "the lock was never checked");
    assert!(
        running.is_finished(),
        "the import was still waiting for the first reconcile after 30 s of real time"
    );
    running.await.unwrap().unwrap();

    probe.release();
    drop(open);
    hub.close_all().await;
}

#[tokio::test] // spec: CORE-041
async fn cold_rebuild_trusts_manifest_hashes_then_verifies() {
    let fx = fx();
    let (x, y) = (b"x bytes".as_slice(), b"y bytes".as_slice());
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), y);
    fx.write(&format!("{ASSET}/notes.txt"), b"not in the manifest");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/y.png": format!("sha256:{}", sha256_bytes(y)),
            }}),
        ),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    let report = index.rebuild().await.unwrap();
    assert_eq!(
        probe.reads("x.png") + probe.reads("y.png"),
        0,
        "trusted, not read"
    );
    assert_eq!(
        report.hashed, 2,
        "the manifest and the unlisted file: {report:?}"
    );
    let x_row = index
        .files_of_path(&p(&format!("{ASSET}/v1.0.0/x.png")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(x_row.sha256, Some(sha256_bytes(x)));

    // y changed before the background check: it is reported, and stays unverified.
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), b"edited y");
    let mismatches = index.verify_pending(200).await.unwrap();
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert_eq!(mismatches[0].path, p(&format!("{ASSET}/v1.0.0/y.png")));
    assert_eq!(mismatches[0].sha256, sha256_bytes(b"edited y"));
    assert_eq!(mismatches[0].recorded, sha256_bytes(y));
    assert_eq!(probe.reads("x.png"), 1);
    assert_eq!(probe.reads("y.png"), 1);
    // x is verified now and is not read again.
    index.verify_pending(200).await.unwrap();
    assert_eq!(probe.reads("x.png"), 1);
}

#[tokio::test] // spec: CORE-010, CORE-047
async fn manifest_inputs_become_edges_and_dependents() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({
                "inputs": [
                    {"ref": "b@1.0.0", "role": "reference"},
                    {"ref": "proj:other/c@2.1.0", "role": "reference"},
                ],
                "pinned_inputs": [{"ref": "lib:shared_d@1.0.0", "reason": "kept"}],
            }),
        ),
    );
    fx.write(
        "projects/p/assets/b/b.manifest.json",
        &manifest_json("p", "b", json!({})),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let a = ("p".to_string(), "a".to_string());
    assert_eq!(
        index.dependents("p", "b").await.unwrap(),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        index.dependents("other", "c").await.unwrap(),
        std::slice::from_ref(&a)
    );
    assert!(index.dependents("p", "a").await.unwrap().is_empty());

    // An edit that drops the input drops the edge.
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({"inputs": [{"ref": "proj:other/c@2.1.0"}]})),
    );
    index.reconcile(Scope::All).await.unwrap();
    assert!(index.dependents("p", "b").await.unwrap().is_empty());
    assert_eq!(index.dependents("other", "c").await.unwrap(), [a]);
}

#[tokio::test] // spec: ARCH-079
async fn invalid_manifest_marks_needs_repair() {
    let fx = fx();
    let manifest = format!("{ASSET}/a.manifest.json");
    fx.write(&manifest, &manifest_json("p", "a", json!({})));
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    assert!(!index.asset("p", "a").await.unwrap().unwrap().needs_repair);

    fx.write(&manifest, b"{");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.needs_repair, [p(&manifest)]);
    let row = index.asset("p", "a").await.unwrap().unwrap();
    assert!(row.needs_repair);
    assert_eq!(
        row.status.as_deref(),
        Some("candidate"),
        "the last values stay"
    );
    let file = index.files_of_path(&p(&manifest)).await.unwrap().unwrap();
    assert_eq!(file.state, FileState::NeedsRepair);
    assert_eq!(
        std::fs::read(fx.file(&manifest)).unwrap(),
        b"{",
        "never rewritten"
    );
}

// ---------------------------------------------------------------------------------------------
// Concurrent store changes, closed-core edits, failed first reconciles.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089, ARCH-075
async fn store_changes_during_a_cold_rebuild_are_kept() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();

    // While the next rebuild looks at b.txt (it has already looked at a.txt), the store
    // writes a file and a manifest, and moves a.txt away.
    let fired = Arc::new(AtomicBool::new(false));
    // Weak: the index holds the probe, which holds this hook, so a strong reference would be a
    // cycle that keeps index.db open after the test.
    let (hook_index, root) = (Arc::downgrade(&index), fx.root.clone());
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) != "b.txt" || fired.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(hook_index) = hook_index.upgrade() else {
            return;
        };
        let new = native(&root, "notes/new.txt");
        write_file(&new, b"from the store");
        let manifest = native(&root, "projects/p/assets/m/m.manifest.json");
        let manifest_bytes = manifest_json("p", "m", json!({}));
        write_file(&manifest, &manifest_bytes);
        outside_remove(&native(&root, "notes/a.txt"));
        let events = [
            StoreEvent {
                path: p("notes/new.txt"),
                kind: ChangeKind::Created,
                sha256: Some(sha256_bytes(b"from the store")),
                identity: Some(SystemProbe.identity(&new).unwrap()),
            },
            StoreEvent {
                path: p("projects/p/assets/m/m.manifest.json"),
                kind: ChangeKind::Created,
                sha256: Some(sha256_bytes(&manifest_bytes)),
                identity: Some(SystemProbe.identity(&manifest).unwrap()),
            },
            StoreEvent {
                path: p("notes/a.txt"),
                kind: ChangeKind::Removed,
                sha256: None,
                identity: None,
            },
        ];
        handle.block_on(hook_index.applied(&events));
    }));
    assert!(installed.is_ok());
    index.rebuild().await.unwrap();

    let new = index
        .files_of_path(&p("notes/new.txt"))
        .await
        .unwrap()
        .expect("the store's new file is kept");
    assert_eq!(new.sha256, Some(sha256_bytes(b"from the store")));
    assert!(
        index.asset("p", "m").await.unwrap().is_some(),
        "the store's new manifest is kept"
    );
    assert!(
        index
            .files_of_path(&p("notes/a.txt"))
            .await
            .unwrap()
            .is_none(),
        "the store's removal is kept"
    );
}

#[tokio::test] // spec: ARCH-079, CORE-034
async fn outside_edit_while_the_core_was_closed_is_surfaced() {
    let fx = fx();
    let sealed = b"sealed bytes";
    let path = format!("{ASSET}/v1.0.0/s.png");
    fx.write(&path, sealed);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {"v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed))}}),
        ),
    );
    {
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();
        assert!(index.verify_pending(100).await.unwrap().is_empty());
    }

    // No core runs while the sealed file is edited outside.
    fx.write(&path, b"edited while closed");
    let index = fx.open(Arc::new(SystemProbe));
    assert!(!index.needs_rebuild());
    index.start_first();
    index.ready().await;
    let row = index.files_of_path(&p(&path)).await.unwrap().unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"edited while closed")));
    let mismatches = index.verify_pending(100).await.unwrap();
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert_eq!(mismatches[0].path, p(&path));
    assert_eq!(mismatches[0].sha256, sha256_bytes(b"edited while closed"));
    assert_eq!(mismatches[0].recorded, sha256_bytes(sealed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089
async fn read_tools_answer_store_io_until_a_whole_reconcile_succeeds() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("failed"));
    let probe = FakeProbe::with(|b| b.volume = Volume::Panics);
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let refused = tokio::time::timeout(DEADLINE, call(&c, "assets.query", json!({})))
        .await
        .expect("the query answered")
        .unwrap_err();
    assert_eq!(refused.code, "store.io", "{refused:?}");
    let refused = call(&c, "asset.get", json!({"asset_id": "chr_paper_crane"}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "store.io", "{refused:?}");

    probe.set(|b| b.volume = Volume::Real);
    open.index.rebuild().await.unwrap();
    let page = call_ok(&c, "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "{page}");
    drop(open);
    hub.close_all().await;
}

#[tokio::test] // spec: CORE-041
async fn scoped_reconciles_keep_the_scan_start() {
    let fx = fx();
    fx.write("notes/recent.txt", b"first");
    fx.write("notes/other.txt", b"other");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        b.last_write.insert("recent.txt".into(), filetime(NOW - 1));
        b.last_write
            .insert("other.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    // Rewritten in the same FAT tick; then, later, a scoped re-check of another file.
    fx.write("notes/recent.txt", b"again");
    fx.clock.advance(Duration::from_secs(60));
    index
        .reconcile(Scope::Paths(vec![p("notes/other.txt")]))
        .await
        .unwrap();
    // The scoped run didn't move the scan start: the whole scan still hashes the file.
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.changed, [p("notes/recent.txt")], "{report:?}");
}

/// `verify_pending` examines at most `max_files` rows per call, in key order from where the last
/// call stopped, and a row it skips (a mismatch already reported, unchanged since) counts too.
/// The files each call looks at are asserted, not only what it returns: before the bound counted
/// every examined row, the second call looked at `x` again (skipping it) and then read `y`, and
/// returned the same results.
#[tokio::test] // spec: CORE-041
async fn verify_pending_max_files_fails_on_the_old_code() {
    let fx = fx();
    let (x, y) = (b"x bytes".as_slice(), b"y bytes".as_slice());
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), y);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/y.png": format!("sha256:{}", sha256_bytes(y)),
            }}),
        ),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), b"edited x");
    probe.take_order();

    // Each read takes the identity before and after it.
    let read = |name: &str| vec![name.to_string(), name.to_string()];
    // 1. x: read, a mismatch, reported.
    let first = index.verify_pending(1).await.unwrap();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(probe.take_order(), read("x.png"), "only x is looked at");
    // 2. y, after x: read and verified; x isn't looked at again.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), read("y.png"), "only y is looked at");
    // 3. Nothing after y: an empty batch, and the next call starts from the first row.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), Vec::<String>::new());
    // 4. x again: its identity is taken, it hasn't changed since it was reported, so it isn't
    // read; that counts as the call's one row.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), ["x.png"]);
    assert_eq!(
        (probe.reads("x.png"), probe.reads("y.png")),
        (1, 1),
        "the reported file isn't read again, and y is verified"
    );
}
