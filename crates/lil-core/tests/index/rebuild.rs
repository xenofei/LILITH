//! Open, schema and rebuilds (ARCH-089): a fresh, an older and a damaged `index.db`, first builds
//! and cold rebuilds, and where the machine-local files lie.

use lil_core::workspace::Access;

use super::*;

#[tokio::test] // spec: ARCH-089, CORE-005
async fn fresh_index_is_wal_and_versioned() {
    let fx = fx();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(
        index.needs_rebuild(),
        "a new index.db starts with a cold rebuild"
    );
    index.rebuild().await.unwrap();
    let db = Connection::open(&fx.db).unwrap();
    let mode: String = db
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_ascii_lowercase(), "wal");
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lil_core::index::INDEX_SCHEMA_VERSION);
    assert_eq!(version, 6);
    drop(db);
    drop(index);

    // A healthy index.db is kept: the next open reconciles it instead.
    let again = fx.open(Arc::new(SystemProbe));
    assert!(!again.needs_rebuild());
}

/// `projects.list`'s counts come from one grouped count, which agrees with each project's assets;
/// a project without assets isn't in it.
#[tokio::test] // spec: APP-111, ARCH-089
async fn asset_counts_agree_with_each_projects_assets() {
    let fx = fx();
    for (project, asset) in [("p", "a"), ("p", "b"), ("p", "c"), ("q", "d")] {
        fx.write(
            &format!("projects/{project}/assets/{asset}/{asset}.manifest.json"),
            &manifest_json(project, asset, json!({})),
        );
    }
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let counts = index.asset_counts().await.unwrap();
    assert_eq!(counts.get("p"), Some(&3));
    assert_eq!(counts.get("q"), Some(&1));
    assert_eq!(counts.len(), 2, "{counts:?}");
    for (project, n) in &counts {
        let rows = index.assets_of(project).await.unwrap();
        assert_eq!(u64::try_from(rows.len()).unwrap(), *n, "{project}");
    }
}

#[tokio::test] // spec: ARCH-089
async fn version_mismatch_or_failed_quick_check_rebuilds() {
    let fx = fx();

    // Another user_version.
    indexed_once(&fx).await;
    Connection::open(&fx.db)
        .unwrap()
        .pragma_update(None, "user_version", 7)
        .unwrap();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a user_version mismatch rebuilds");
    assert_eq!(index.asset("p", "a").await.unwrap(), None, "created afresh");
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
    drop(index);
    let version: i64 = Connection::open(&fx.db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 6);

    // A damaged page: quick_check fails (or SQLite refuses the file).
    {
        let db = Connection::open(&fx.db).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let mut bytes = std::fs::read(&fx.db).unwrap();
    assert!(bytes.len() > 8192, "{} bytes", bytes.len());
    for b in &mut bytes[4096..8192] {
        *b = 0xAB;
    }
    write_file(&fx.db, &bytes);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a failed quick_check rebuilds");
    assert_eq!(index.asset("p", "a").await.unwrap(), None);
    drop(index);

    // A file that isn't a database at all.
    write_file(&fx.db, &[0xAB; 4096]);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild());
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
}

/// A cold rebuild that never commits (the core stopped, or the rebuild failed) is done again in
/// full at the next open, even after a whole reconcile ran in between: until one finishes, a
/// file that a manifest records and that vanished while no core watched is listed `missing`
/// only by a cold rebuild (CORE-038).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038, ARCH-089
async fn an_interrupted_first_rebuild_is_redone_at_the_next_open() {
    let fx = fx();
    let x = b"sealed x".as_slice();
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"approved_version": "1.0.0", "hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/gone.png": format!("sha256:{}", sha256_bytes(b"gone")),
            }}),
        ),
    );
    {
        // The first rebuild fails before it commits.
        let failing = FakeProbe::with(|b| b.volume = Volume::Panics);
        let index = fx.open(failing.clone());
        assert!(index.needs_rebuild());
        assert!(index.rebuild().await.is_err());
        // A whole reconcile commits meanwhile, but it isn't a rebuild.
        failing.set(|b| b.volume = Volume::Real);
        index.reconcile(Scope::All).await.unwrap();
    }

    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "no cold rebuild ever finished");
    let report = index.retry_first().await.unwrap();
    assert_eq!(
        report.missing,
        [p(&format!("{ASSET}/v1.0.0/gone.png"))],
        "{report:?}"
    );
    drop(index);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(
        !index.needs_rebuild(),
        "a finished rebuild is warm from then on"
    );
}

/// The first build of an index whose workspace folder is missing fails: it isn't taken for the
/// build of an empty workspace. The next try does it once the folder is back, and lists what
/// only a cold rebuild lists.
#[tokio::test] // spec: ARCH-079, ARCH-089, CORE-038
async fn a_first_build_without_the_folder_stays_failed_and_heals() {
    let fx = fx();
    put_asset_a(&fx);
    let away = fx.root.with_file_name("ws-away");
    outside_move(&fx.root, &away);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild());
    index.start_first();
    index.ready().await;
    assert!(index.failed());
    assert!(index.ready_result().await.is_err());
    assert!(index.retry_first().await.is_err());
    assert!(index.failed(), "it stays failed while the folder is away");

    outside_move(&away, &fx.root);
    let report = index.retry_first().await.unwrap();
    assert!(!index.failed());
    index.ready_result().await.unwrap();
    assert_eq!(
        report.missing,
        [p(&format!("{ASSET}/v1.0.0/gone.png"))],
        "{report:?}"
    );
    assert!(index.asset("p", "a").await.unwrap().is_some());
}

/// The list a conclusion may be drawn from is a finished index's only: there is none before the
/// first build, after one that failed, or while the next one runs. A ready index that is rebuilt
/// gives the whole list all through the rebuild.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089, OPS-109
async fn the_manifests_are_given_only_once_the_index_is_finished() {
    type Seen = Vec<Option<Vec<WsPath>>>;
    let fx = fx();
    put_asset_a(&fx);
    let probe = FakeProbe::with(|b| b.volume = Volume::Panics);
    let index = Arc::new(fx.open(probe.clone()));
    assert_eq!(index.finished_manifests().await.unwrap(), None);
    assert!(index.rebuild().await.is_err());
    assert_eq!(index.finished_manifests().await.unwrap(), None);
    probe.set(|b| b.volume = Volume::Real);

    // Asked in the middle of each run from here on.
    let seen = Arc::new(Mutex::new(Seen::new()));
    let (asked, answers) = (Arc::downgrade(&index), seen.clone());
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) == "a.txt"
            && let Some(index) = asked.upgrade()
        {
            let answer = handle.block_on(index.finished_manifests()).unwrap();
            answers.lock().unwrap().push(answer);
        }
    }));
    assert!(installed.is_ok());
    let all = Some(vec![p(MANIFEST_A)]);
    index.rebuild().await.unwrap();
    assert_eq!(index.finished_manifests().await.unwrap(), all);
    let first = std::mem::take(&mut *seen.lock().unwrap());
    assert!(
        !first.is_empty() && first.iter().all(Option::is_none),
        "{first:?}"
    );
    index.rebuild().await.unwrap();
    let again = std::mem::take(&mut *seen.lock().unwrap());
    assert!(
        !again.is_empty() && again.iter().all(|a| *a == all),
        "{again:?}"
    );
}

/// A cold rebuild lists a recorded file it doesn't find as `missing`, but not one that is being
/// replaced: that one is parked, and `missing` only once the replace has ended without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_cold_rebuild_during_a_replace_parks_the_recorded_file() {
    const RUN_FILE: &str = "projects/p/assets/a/candidates/r_20270104_0800/c.png";
    let fx = fx();
    fx.write(RUN_FILE, b"a run's file");
    fx.write(
        MANIFEST_A,
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", "r_20270104_0800")]}),
        ),
    );
    let index = fx.open(Arc::new(SystemProbe));
    let held = HeldReplace::start(&fx, RUN_FILE, b"other bytes".to_vec()).await;
    let report = index.rebuild().await.unwrap();
    assert!(report.missing.is_empty(), "{report:?}");
    assert_eq!(report.parked, [p(RUN_FILE)], "{report:?}");
    let row = index.files_of_path(&p(RUN_FILE)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Ok);
    held.let_go(LetGo::Stop).await;
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.missing, [p(RUN_FILE)], "{report:?}");
}

/// An `index.db` of schema 2 (a core from before orphans came from the index) is rebuilt, so
/// neither core writes rows the other doesn't fill.
#[tokio::test] // spec: ARCH-089
async fn a_schema_2_index_db_is_rebuilt() {
    let fx = fx();
    indexed_once(&fx).await;
    Connection::open(&fx.db)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a schema-2 index.db is rebuilt");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-097, CORE-005, ARCH-028
async fn read_only_workspace_uses_an_in_memory_index_and_leaves_index_db_alone() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("ro"));
    let index_db = env.workspace_local_dir(&ws.path).join("index.db");
    let wal = index_db.with_file_name("index.db-wal");

    let rw_hub = hub(&env, Arc::new(SystemProbe));
    let rw = rw_hub.open(&ws).await.unwrap();
    assert_eq!(rw.access, Access::ReadWrite);
    rw.index.ready().await;
    assert!(rw.index.verify_pending(10_000).await.unwrap().is_empty());
    {
        let db = Connection::open(&index_db).unwrap();
        db.pragma_update(None, "user_version", 99).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let snapshot = || {
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        (
            std::fs::read(&index_db).unwrap(),
            std::fs::read(&wal).ok(),
            mtime(&index_db),
            mtime(&wal),
        )
    };
    let before = snapshot();

    let ro_hub = hub(&env, Arc::new(SystemProbe));
    let ro = ro_hub.open(&ws).await.unwrap();
    assert_eq!(ro.access, Access::ReadOnly);
    let page = call_ok(&ctx(&ro, &ro_hub), "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "{page}");
    assert_eq!(
        ids(&page),
        ["sketchbook/chr_paper_crane", "sketchbook/prop_signal_lamp"]
    );
    ro.index.verify_pending(10_000).await.unwrap();
    assert!(
        before == snapshot(),
        "the read-only core changed index.db or its -wal"
    );

    drop(ro);
    ro_hub.close_all().await;
    drop(rw);
    rw_hub.close_all().await;
}

#[tokio::test] // spec: CORE-041, ARCH-079
async fn cold_rebuild_reads_hashes_with_or_without_prefix() {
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
                "v1.0.0/y.png": sha256_bytes(y),
            }}),
        ),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert!(index.verify_pending(100).await.unwrap().is_empty());
}

/// An `index.db` of schema 5 (before the derived `stale` flag) is rebuilt from the manifests,
/// not migrated, and then answers `stale`.
#[tokio::test] // spec: ARCH-089, CORE-048
async fn a_schema_5_index_db_is_rebuilt_with_the_stale_flag() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    drop(index);
    {
        let db = Connection::open(&fx.db).unwrap();
        db.execute_batch("ALTER TABLE assets DROP COLUMN stale;")
            .unwrap();
        db.pragma_update(None, "user_version", 5).unwrap();
    }
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a schema-5 index.db is rebuilt");
    assert_eq!(index.asset("p", "behind").await.unwrap(), None, "afresh");
    index.rebuild().await.unwrap();
    assert!(stale_of(&index, "behind").await);
    drop(index);
    let version: i64 = Connection::open(&fx.db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 6);
}

/// Every file under `dir` whose name contains `.db`.
fn db_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            db_files(&path, out);
        } else if path.to_string_lossy().contains(".db") {
            out.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-096, CORE-005, CORE-006
async fn machine_local_files_never_land_in_the_workspace() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("local"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    open.index.ready().await;
    open.store
        .write(&p("notes/a.txt"), b"a".to_vec(), Expect::New, Writer::Other)
        .await
        .unwrap();
    open.index.reconcile(Scope::All).await.unwrap();
    open.index.verify_pending(1000).await.unwrap();
    let mut found = Vec::new();
    db_files(&ws.path, &mut found);
    assert!(
        found.is_empty(),
        "machine-local files in the workspace: {found:?}"
    );
    let local = env.workspace_local_dir(&ws.path);
    assert!(local.join("index.db").is_file(), "{}", local.display());
    assert!(!local.starts_with(&ws.path));
    drop(open);
    hub.close_all().await;
}
