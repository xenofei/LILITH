//! The trash tools and maintenance at open (ARCH-058, CORE-032, CORE-037, CORE-176).

use super::*;

#[test] // spec: ARCH-058, CORE-037
fn trash_tools_list_and_restore() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("tools");
    env.register_workspace(&ws, true);
    let _core = start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    });
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(&ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    write_file(&ws.join("notes").join("a.txt"), b"keep me");

    let trashed = pipe.tool_ok("test.trash", json!({"path": "notes/a.txt"}), Some(&key()));
    let entry_id = trashed["entry_id"]
        .as_str()
        .expect("an entry_id")
        .to_string();
    assert!(!ws.join("notes").join("a.txt").exists());

    let list = pipe.tool_ok("trash.list", json!({}), None);
    let entries = list["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1, "{list}");
    assert_eq!(entries[0]["entry_id"], entry_id.as_str());
    assert_eq!(entries[0]["original_path"], "notes/a.txt");
    assert_eq!(entries[0]["sha256"], sha256_bytes(b"keep me").as_str());
    let refused = pipe.tool("trash.list", json!({"extra": 1}), None);
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");

    // An occupied original path, then a free one.
    write_file(&ws.join("notes").join("a.txt"), b"new");
    let conflict = pipe.tool("trash.restore", json!({"entry_id": entry_id}), Some(&key()));
    assert_eq!(conflict["status"], "error", "{conflict}");
    assert_eq!(
        conflict["error"]["code"], "trash.restore_conflict",
        "{conflict}"
    );
    outside_move(
        &ws.join("notes").join("a.txt"),
        &ws.join("notes").join("b.txt"),
    );
    let restored = pipe.tool_ok("trash.restore", json!({"entry_id": entry_id}), Some(&key()));
    assert_eq!(restored["path"], "notes/a.txt", "{restored}");
    assert_eq!(
        std::fs::read(ws.join("notes").join("a.txt")).unwrap(),
        b"keep me"
    );

    let gone = pipe.tool("trash.restore", json!({"entry_id": entry_id}), Some(&key()));
    assert_eq!(gone["error"]["code"], "trash.unknown", "{gone}");
    let list = pipe.tool_ok("trash.list", json!({}), None);
    assert_eq!(list["entries"], json!([]), "{list}");
}

/// A trash entry written by hand, purged after `purge_after` (RFC 3339).
fn hand_entry(ws: &Path, id: &str, purge_after: &str) -> PathBuf {
    let dir = ws.join(".trash").join("2027-01-01").join(id);
    write_file(&dir.join("payload").join("old.txt"), b"old");
    let record = json!({
        "entry_id": id,
        "original_path": "notes/old.txt",
        "moved_utc": "2027-01-01T00:00:00Z",
        "purge_after": purge_after,
        "reason": "test",
    });
    write_file(&dir.join("restore.json"), record.to_string().as_bytes());
    dir
}

#[tokio::test(start_paused = true)] // spec: ARCH-058, CORE-032, CORE-037
async fn maintenance_runs_at_open_and_every_24_hours() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.make_workspace("maint"));
    let clock = FakeClock::new();
    let now = secs(clock.utc_now());
    assert_eq!(utc::parse_rfc3339("2027-01-15T08:00:00Z"), now);
    let due = hand_entry(&ws, "te_00000000000000a1", "2027-01-15T07:59:59Z");
    let later = hand_entry(&ws, "te_00000000000000a2", "2027-01-16T08:00:00Z");

    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap());
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let hub = WorkspaceHub::new(
        env.env.clone(),
        states,
        Arc::new(EventBus::new(dyn_clock.clone())),
        dyn_clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let reference = WorkspaceRef {
        id: Env::workspace_hash(&std::fs::canonicalize(&ws).unwrap()),
        path: ws.clone(),
    };
    let open = hub.open(&reference).await.expect("the open");
    // The first pass runs in the background right after the open.
    until_purged("the due entry's purge", || !due.exists()).await;
    assert!(!due.exists(), "the first pass didn't purge the due entry");
    assert!(later.exists());

    // A day and a bit later (both clocks), the daily run purges the other one.
    clock.advance(Duration::from_secs(DAY + 60));
    tokio::time::sleep(Duration::from_secs(DAY + 60)).await;
    until_purged("the daily purge", || !later.exists()).await;
    assert!(!later.exists(), "the daily maintenance didn't run");
    drop(open);
    hub.close_all().await;
}

/// What a purged-assets hook was given: the store's root, the local data folder, the assets.
type HookCall = (PathBuf, PathBuf, Vec<PurgedAsset>);

/// Polls `done` until it holds, failing after [`DEADLINE`] of real time. Each poll sleeps a
/// minute of the paused clock, so when a pass couldn't purge an entry (a file held for a
/// moment, as a virus scanner may) the next daily pass comes, as it would in use; the bound is
/// real time, which a paused clock can't run out.
async fn until_purged(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + DEADLINE;
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} didn't happen within {DEADLINE:?} of real time"
        );
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Waits until `notify` is notified, failing after [`DEADLINE`] of real time: the bound is a
/// thread's real sleep, so a paused clock can't time it out, and while the test waits the
/// paused clock moves on to the next daily pass.
async fn notified_within(notify: &tokio::sync::Notify, what: &str) {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(DEADLINE);
        let _ = tx.send(());
    });
    tokio::select! {
        () = notify.notified() => {}
        _ = rx => panic!("{what} within {DEADLINE:?} of real time"),
    }
}

#[tokio::test(start_paused = true)] // spec: CORE-176
async fn maintenance_hands_purged_assets_to_the_hub_hook() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.make_workspace("purge-hook"));
    let clock = FakeClock::new();
    // A deleted asset's entry, due, and a plain file's entry, due too: only the asset is
    // handed on.
    let asset = ws
        .join(".trash")
        .join("2027-01-01")
        .join("te_00000000000000b1");
    write_file(&asset.join("payload").join("kite.manifest.json"), b"{}");
    let record = json!({
        "entry_id": "te_00000000000000b1",
        "original_path": "projects/sketchbook/assets/kite",
        "moved_utc": "2027-01-01T00:00:00Z",
        "purge_after": "2027-01-15T07:59:59Z",
        "reason": ASSET_TRASH_REASON,
    });
    write_file(&asset.join("restore.json"), record.to_string().as_bytes());
    let plain = hand_entry(&ws, "te_00000000000000b2", "2027-01-15T07:59:59Z");

    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap());
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let hub = WorkspaceHub::new(
        env.env.clone(),
        states,
        Arc::new(EventBus::new(dyn_clock.clone())),
        dyn_clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let calls: Arc<Mutex<Vec<HookCall>>> = Arc::default();
    let fired = Arc::new(tokio::sync::Notify::new());
    let (seen, signal) = (calls.clone(), fired.clone());
    hub.set_purged_assets_hook(Arc::new(move |store, local, purged| {
        let (seen, signal) = (seen.clone(), signal.clone());
        Box::pin(async move {
            seen.lock()
                .unwrap()
                .push((store.root().to_path_buf(), local, purged));
            signal.notify_one();
        })
    }));
    let reference = WorkspaceRef {
        id: Env::workspace_hash(&ws),
        path: ws.clone(),
    };
    // A scanner holds the asset entry's file for a moment, so the first pass can't purge it and
    // a later daily pass does: the test waits for the hook (and for the plain entry, which no
    // hook announces), not for a span of the paused clock, which runs out before that pass.
    let held = HandleHolder::hold(
        &asset.join("payload").join("kite.manifest.json"),
        Share::None,
    );
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        held.release();
    });
    let open = hub.open(&reference).await.expect("the open");
    notified_within(&fired, "the purged-assets hook wasn't called").await;
    until_purged("the plain entry's purge", || !plain.exists()).await;
    assert!(
        !asset.exists() && !plain.exists(),
        "the first pass didn't purge both entries"
    );
    let calls = calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![(
            ws.clone(),
            env.env.workspace_local_dir(&ws).unwrap(),
            vec![PurgedAsset {
                project: "sketchbook".to_string(),
                asset_id: "kite".to_string(),
                moved_utc: "2027-01-01T00:00:00Z".to_string(),
            }],
        )],
    );
    drop(open);
    hub.close_all().await;
}

/// The real probe, except that every `restore.json` it is asked about waits until the gate
/// opens, announcing each wait first: a maintenance pass stalls inside the trash.
#[derive(Debug, Default)]
struct GatedTrash {
    open: Mutex<bool>,
    opened: Condvar,
    waits: Mutex<u32>,
    waited: Condvar,
}

impl GatedTrash {
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }

    /// Blocks until `n` waits have begun, or the deadline passes (`false`).
    fn wait_for_waits(&self, n: u32) -> bool {
        let waits = self.waits.lock().unwrap();
        let (waits, _) = self
            .waited
            .wait_timeout_while(waits, DEADLINE, |w| *w < n)
            .unwrap();
        *waits >= n
    }
}

impl Probe for GatedTrash {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        if path.file_name().is_some_and(|n| n == "restore.json") {
            *self.waits.lock().unwrap() += 1;
            self.waited.notify_all();
            let open = self.open.lock().unwrap();
            let _open = self
                .opened
                .wait_timeout_while(open, DEADLINE, |o| !*o)
                .unwrap();
        }
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-028, ARCH-058
async fn open_and_close_never_wait_for_maintenance() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.make_workspace("gated"));
    let due = hand_entry(&ws, "te_00000000000000b1", "2027-01-15T07:59:59Z");
    let probe = Arc::new(GatedTrash::default());
    let clock: Arc<dyn Clock> = FakeClock::new();
    let hub = WorkspaceHub::new(
        env.env.clone(),
        Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap()),
        Arc::new(EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        probe.clone(),
        lil_core::watch::WatchConfig::default(),
    );
    let reference = WorkspaceRef {
        id: Env::workspace_hash(&std::fs::canonicalize(&ws).unwrap()),
        path: ws.clone(),
    };

    // The open returns while its first maintenance pass is stalled in the trash.
    let open = tokio::time::timeout(DEADLINE, hub.open(&reference))
        .await
        .expect("the open waited for maintenance")
        .expect("the open");
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_for_waits(1))
            .await
            .unwrap(),
        "the first pass never started"
    );
    assert!(due.exists(), "the stalled pass purged something");

    // The close isn't held up by the stalled pass either; the reopen waits for the close to
    // finish, so it returning proves the close did.
    drop(open);
    tokio::time::timeout(DEADLINE, hub.close(&reference.id))
        .await
        .expect("the close waited for maintenance");
    let again = tokio::time::timeout(DEADLINE, hub.open(&reference))
        .await
        .expect("the reopen waited for maintenance")
        .expect("the reopen");

    // Once the trash answers, a pass purges the due entry.
    probe.release();
    tokio::time::timeout(DEADLINE, async {
        while due.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the due entry was never purged");
    drop(again);
    hub.close_all().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-032
async fn a_run_already_in_the_trash_gets_its_trashed_utc() {
    let ws = workspace();
    let store = ws.store();
    let manifest = json!({
        "asset_id": "crane",
        "project": "sketchbook",
        "candidate_runs": [
            {"run_id": "r_1", "status": "selected", "target_version": "1.0.0",
             "signed_off": {"by": "user", "date": "2027-01-15", "version": "1.0.0"}},
            {"run_id": "r_2", "status": "rejected", "target_version": "1.0.0",
             "created": "2027-01-10T08:00:00Z"},
            {"run_id": "r_3", "status": "rejected", "target_version": "1.0.0",
             "created": "2027-01-10T09:00:00Z"},
        ],
    });
    write_file(
        &ws.file(MANIFEST),
        (serde_json::to_string_pretty(&manifest).unwrap() + "\n").as_bytes(),
    );
    for run in ["r_2", "r_3"] {
        write_file(&ws.file(&format!("{ASSET}/candidates/{run}/x.png")), b"x");
    }
    // Each folder was moved, then the manifest edit didn't happen (a crash, or a failed
    // edit): r_2 long ago (its entry is purged in the same pass that records it), r_3 lately.
    let moved = |run: &'static str| {
        let store = store.clone();
        async move {
            store
                .trash(&p(&format!("{ASSET}/candidates/{run}")), "rejected")
                .await
                .unwrap()
        }
    };
    let early = moved("r_2").await;
    ws.after_days(85);
    let late = moved("r_3").await;
    let before = ws.manifest();

    let report = store.maintenance(ws.after_days(6)).await.unwrap();
    assert!(report.runs_trashed.is_empty(), "{report:?}");
    assert_eq!(report.purged, std::slice::from_ref(&early.entry_id));
    let mut want = before.clone();
    want["candidate_runs"][1]["trashed_utc"] = json!(early.moved_utc);
    want["candidate_runs"][2]["trashed_utc"] = json!(late.moved_utc);
    assert_eq!(ws.manifest(), want);
    assert_eq!(store.trash_list().await.unwrap(), [late]);
    // Once recorded, nothing more happens.
    let again = store.maintenance(ws.after_days(1)).await.unwrap();
    assert!(
        again.runs_trashed.is_empty() && again.purged.is_empty(),
        "{again:?}"
    );
    assert_eq!(ws.manifest(), want);
}

/// The real probe, except that every `restore.json` is a cloud-only placeholder, which must
/// never be opened.
#[derive(Debug)]
struct CloudRecords;

impl Probe for CloudRecords {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        let mut id = SystemProbe.identity(path)?;
        if path.file_name().is_some_and(|n| n == "restore.json") {
            id.attributes |= lil_platform::fs::PLACEHOLDER_ATTRIBUTES;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        assert!(
            path.file_name().is_none_or(|n| n != "restore.json"),
            "a cloud-only restore.json was read: {}",
            path.display()
        );
        SystemProbe.open_read(path)
    }
}

#[tokio::test(start_paused = true)] // spec: ARCH-058, ARCH-079
async fn cloud_only_restore_records_are_skipped_never_read() {
    let ws = workspace();
    let dir = hand_entry(&ws.root, "te_00000000000000c1", "2027-01-15T07:59:59Z");
    let store = Arc::new(
        Store::new(
            ws.root.clone(),
            ws.state.clone(),
            FailPoints::none(),
            ws.clock.clone(),
            Arc::new(SeqIds::new()),
            Arc::new(CloudRecords),
        )
        .with_machine("testmachine"),
    );
    assert!(store.trash_list().await.unwrap().is_empty());
    let report = store.maintenance(ws.now()).await.unwrap();
    assert!(report.purged.is_empty(), "{report:?}");
    assert!(dir.join("payload").join("old.txt").exists());
    assert_eq!(
        store
            .trash_restore_to("te_00000000000000c1", None, None, Writer::Other)
            .await,
        Err(StoreError::TrashUnknown("te_00000000000000c1".to_string()))
    );
}
