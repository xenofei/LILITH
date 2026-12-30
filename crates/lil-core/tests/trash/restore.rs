//! Trash, restore and the 30-day purge (ARCH-058, CORE-026, CORE-035, CORE-037, CORE-110): the
//! restore record, what is refused (reserved, linked, locked and occupied paths), and the folder
//! move that retries error 5 (ARCH-074).

use super::*;

#[tokio::test(start_paused = true)] // spec: ARCH-058, CORE-037
async fn trash_moves_with_a_restore_record() {
    let ws = workspace();
    write_file(&ws.file("notes/Ünïcödé space.txt"), b"keep me");
    let store = ws.store();
    let now = ws.now();

    let record = store
        .trash(&p("notes/Ünïcödé space.txt"), "test")
        .await
        .expect("the trash");
    let hex = record
        .entry_id
        .strip_prefix("te_")
        .unwrap_or_else(|| panic!("{} is not te_<16 hex>", record.entry_id));
    assert!(
        hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "{record:?}"
    );
    assert_eq!(record.original_path, "notes/Ünïcödé space.txt");
    assert_eq!(utc::parse_rfc3339(&record.moved_utc), now);
    assert_eq!(
        utc::parse_rfc3339(&record.purge_after),
        now + TRASH_KEEP_DAYS * 86_400
    );
    assert_eq!(record.reason, "test");
    assert_eq!(
        record.sha256.as_deref(),
        Some(sha256_bytes(b"keep me").as_str())
    );
    assert!(!ws.exists("notes/Ünïcödé space.txt"));

    // <ws>\.trash\<YYYY-MM-DD>\<te_…>\payload\<name>, with restore.json beside payload.
    let dir = entry_dir(&ws, &record);
    assert_eq!(&record.moved_utc[..10], "2027-01-15");
    assert_eq!(
        std::fs::read(dir.join("payload").join("Ünïcödé space.txt")).unwrap(),
        b"keep me"
    );
    let on_disk: Value = serde_json::from_slice(&std::fs::read(dir.join("restore.json")).unwrap())
        .expect("restore.json is JSON");
    assert_eq!(
        on_disk,
        json!({
            "entry_id": record.entry_id,
            "original_path": "notes/Ünïcödé space.txt",
            "moved_utc": record.moved_utc,
            "purge_after": record.purge_after,
            "reason": "test",
            "sha256": sha256_bytes(b"keep me"),
        })
    );
    assert_eq!(
        store.trash_list().await.unwrap(),
        std::slice::from_ref(&record)
    );

    let restored = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await
        .expect("the restore");
    assert_eq!(restored.as_str(), "notes/Ünïcödé space.txt");
    assert_eq!(ws.read("notes/Ünïcödé space.txt"), b"keep me");
    assert!(store.trash_list().await.unwrap().is_empty());
    assert!(!dir.exists(), "the entry stays after its restore");

    // A folder goes to trash whole, with no sha256, and comes back whole.
    write_file(&ws.file("notes/dir/a.txt"), b"a");
    write_file(&ws.file("notes/dir/sub/b.txt"), b"b");
    let folder = store.trash(&p("notes/dir"), "test").await.unwrap();
    assert_eq!(folder.sha256, None);
    assert!(!ws.exists("notes/dir"));
    assert_eq!(
        std::fs::read(entry_dir(&ws, &folder).join("payload/dir/sub/b.txt")).unwrap(),
        b"b"
    );
    let back = store
        .trash_restore_to(&folder.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(back.as_str(), "notes/dir");
    assert_eq!(ws.read("notes/dir/sub/b.txt"), b"b");

    // Nothing there, the trash itself and the ledger are never trashed.
    for rel in ["notes/none.txt", ".trash", "registry/ledger.csv"] {
        if rel == "registry/ledger.csv" {
            write_file(&ws.file(rel), b"user's");
        }
        let refused = store.trash(&p(rel), "test").await;
        assert!(refused.is_err(), "{rel}: {refused:?}");
    }
    assert!(ws.exists("registry/ledger.csv"));
}

#[tokio::test(start_paused = true)] // spec: ARCH-058
async fn trash_refuses_both_workspace_folders() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
    let ws = workspace();
    let store = ws.store();
    for dir in [WORKSPACE_DIR, LEGACY_WORKSPACE_DIR] {
        write_file(&ws.file(&format!("{dir}/state.json")), b"{}");
        for rel in [
            dir.to_string(),
            dir.to_uppercase(),
            format!("{dir}/state.json"),
        ] {
            let refused = store.trash(&p(&rel), "test").await;
            assert!(
                matches!(refused, Err(StoreError::PathInvalid { .. })),
                "{rel}: {refused:?}"
            );
        }
        assert_eq!(ws.read(&format!("{dir}/state.json")), b"{}");
    }
    // A folder of that name deeper down is an ordinary folder.
    write_file(
        &ws.file(&format!("notes/{LEGACY_WORKSPACE_DIR}/a.txt")),
        b"a",
    );
    store
        .trash(&p(&format!("notes/{LEGACY_WORKSPACE_DIR}")), "test")
        .await
        .unwrap();
}

/// The rename's cleanup removed the legacy credential and copy-forward code, but the legacy
/// workspace data folder stays reserved for good (owner question 1). The folder's name is
/// written out here, not taken from a constant, so this holds even if the constant goes:
/// trashing it or anything in it, or writing under it, is `store.path_invalid`, and neither the
/// watcher nor the index ever looks inside it.
#[tokio::test(flavor = "multi_thread")] // spec: ARCH-058, ARCH-079
async fn legacy_folder_stays_reserved_after_pr_d() {
    const LEGACY: &str = ".worldwright";
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.make_workspace("reserved"));
    let inside = format!("{LEGACY}/x.txt");
    write_file(&ws.join(LEGACY).join("x.txt"), b"an old core's");
    let clock: Arc<dyn Clock> = FakeClock::new();
    let hub = WorkspaceHub::new(
        env.env.clone(),
        Arc::new(StateRegistry::open(&env.env, no_fatal()).unwrap()),
        Arc::new(EventBus::new(clock.clone())),
        clock,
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
    open.index.ready().await;

    // The store refuses it, in any case, and leaves the file as it was.
    for rel in [LEGACY.to_string(), LEGACY.to_uppercase(), inside.clone()] {
        let refused = open.store.trash(&p(&rel), "test").await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { .. })),
            "trash {rel}: {refused:?}"
        );
        assert_eq!(
            refused.unwrap_err().to_error("t").code,
            "store.path_invalid"
        );
    }
    for (rel, expect) in [
        (
            inside.clone(),
            lil_core::store::Expect::Hash(sha256_bytes(b"an old core's")),
        ),
        (format!("{LEGACY}/new.txt"), lil_core::store::Expect::New),
    ] {
        let refused = open
            .store
            .write(&p(&rel), b"new".to_vec(), expect, Writer::Other)
            .await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { .. })),
            "write {rel}: {refused:?}"
        );
        assert_eq!(
            refused.unwrap_err().to_error("t").code,
            "store.path_invalid"
        );
    }
    assert_eq!(
        std::fs::read(ws.join(LEGACY).join("x.txt")).unwrap(),
        b"an old core's"
    );
    assert!(!ws.join(LEGACY).join("new.txt").exists());

    // The index's first reconcile skipped it, and the watcher ignores it.
    let watcher = open
        .watch
        .as_ref()
        .expect("a read-write open has a watcher");
    write_file(&ws.join(LEGACY).join("later.txt"), b"later");
    let report = watcher
        .notify(vec![p(&inside), p(&format!("{LEGACY}/later.txt"))], None)
        .await;
    assert!(report.reconciled.is_empty(), "{report:?}");
    assert_eq!(report.ignored.len(), 2, "{report:?}");
    let fence = format!("reserved-{}", std::process::id());
    write_file(&ws.join(".lilith").join("fence").join(&fence), b"f");
    tokio::time::timeout(DEADLINE, watcher.fence(&fence))
        .await
        .expect("the fence returns");
    for rel in [inside.as_str(), &format!("{LEGACY}/later.txt")] {
        assert_eq!(
            open.index.files_of_path(&p(rel)).await.unwrap(),
            None,
            "{rel} is indexed"
        );
    }
    drop(open);
    hub.close_all().await;
}

#[tokio::test(start_paused = true)] // spec: ARCH-058, CORE-037
async fn restore_refuses_an_occupied_path() {
    let ws = workspace();
    write_file(&ws.file("notes/a.txt"), b"old");
    let store = ws.store();
    let record = store.trash(&p("notes/a.txt"), "test").await.unwrap();
    write_file(&ws.file("notes/a.txt"), b"new");

    let refused = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert_eq!(refused, Err(StoreError::RestoreConflict(p("notes/a.txt"))));
    let error = refused.unwrap_err().to_error("t");
    assert_eq!(error.code, "trash.restore_conflict");
    assert!(error.message.contains("notes/a.txt"), "{}", error.message);
    assert_eq!(ws.read("notes/a.txt"), b"new");
    assert_eq!(
        store.trash_list().await.unwrap(),
        std::slice::from_ref(&record)
    );
    assert_eq!(
        std::fs::read(entry_dir(&ws, &record).join("payload/a.txt")).unwrap(),
        b"old"
    );

    for unknown in ["te_00000000000000ff", "nonsense", "../x", ""] {
        let missing = store
            .trash_restore_to(unknown, None, None, Writer::Other)
            .await;
        assert_eq!(
            missing,
            Err(StoreError::TrashUnknown(unknown.to_string())),
            "{unknown}"
        );
        assert_eq!(missing.unwrap_err().to_error("t").code, "trash.unknown");
    }
}

#[tokio::test(start_paused = true)] // spec: ARCH-058, CORE-037
async fn trash_purges_after_30_days_only() {
    let ws = workspace();
    write_file(&ws.file("notes/a.txt"), b"a");
    let store = ws.store();
    let record = store.trash(&p("notes/a.txt"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);

    let kept = store.maintenance(ws.after_days(29)).await.unwrap();
    assert!(kept.purged.is_empty(), "{kept:?}");
    assert!(dir.exists());
    assert_eq!(
        store.trash_list().await.unwrap(),
        std::slice::from_ref(&record)
    );

    let purged = store.maintenance(ws.after_days(2)).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
    assert!(purged.purged_assets.is_empty(), "not an asset: {purged:?}");
    assert!(!dir.exists());
    assert!(
        !dir.parent().unwrap().exists(),
        "the empty day folder stays"
    );
    assert!(store.trash_list().await.unwrap().is_empty());
    assert!(!ws.exists("notes/a.txt"));
}

#[tokio::test(start_paused = true)] // spec: CORE-026, CORE-037, CORE-110
async fn purge_of_a_read_only_payload_succeeds() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    // A whole asset goes to the trash with its sealed (read-only) version inside it.
    let record = store.trash(&p(ASSET), "test").await.unwrap();
    let payload = entry_dir(&ws, &record)
        .join("payload")
        .join("crane")
        .join("v1.0.0")
        .join("a.png");
    assert!(
        read_only(&payload),
        "the sealed file lost its read-only bit"
    );

    let report = store.maintenance(ws.after_days(31)).await.unwrap();
    assert_eq!(report.purged, std::slice::from_ref(&record.entry_id));
    assert!(!payload.exists());
    assert!(!entry_dir(&ws, &record).exists());
}

/// The entry folders under `.trash` that have no `restore.json`: an entry left so is never
/// listed again, so never purged.
fn entries_without_record(ws: &Ws) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(days) = std::fs::read_dir(ws.file(".trash")) else {
        return out;
    };
    for day in days {
        for entry in std::fs::read_dir(day.unwrap().path()).unwrap() {
            let dir = entry.unwrap().path();
            if !dir.join("restore.json").exists() {
                out.push(dir);
            }
        }
    }
    out
}

/// CORE-110: a payload file held past the retries makes the purge fail before anything goes
/// (the payload can't be renamed for the purge); the entry's record survives (it is removed
/// last, as the commit marker), so the entry is still listed and the next pass purges it. No
/// entry is ever left without its record.
#[tokio::test(start_paused = true)] // spec: CORE-110, ARCH-058
async fn a_held_payload_file_keeps_the_record_until_a_later_purge() {
    let ws = workspace();
    write_file(&ws.file("notes/pile/a.txt"), b"a");
    write_file(&ws.file("notes/pile/z.txt"), b"z");
    let store = ws.store();
    let record = store.trash(&p("notes/pile"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);
    let held = HandleHolder::hold(&dir.join("payload/pile/z.txt"), Share::None);

    let failed = store.maintenance(ws.after_days(31)).await.unwrap();
    assert!(failed.purged.is_empty(), "{failed:?}");
    assert!(dir.join("restore.json").exists(), "the record went first");
    assert_eq!(entries_without_record(&ws), Vec::<PathBuf>::new());
    assert_eq!(
        store.trash_list().await.unwrap(),
        std::slice::from_ref(&record),
        "the part-purged entry is still listed"
    );

    held.release();
    let purged = store.maintenance(ws.now()).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
    assert!(!dir.exists());
    assert_eq!(entries_without_record(&ws), Vec::<PathBuf>::new());
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// A purge waiting out a held payload file gives up as soon as the pass is asked to stop (a
/// workspace closing), instead of using the whole retry budget; the entry stays whole for the
/// next pass. The clock is tokio's paused one, so the time measured is the retries' own pauses.
#[tokio::test(start_paused = true)] // spec: CORE-110, ARCH-058
async fn a_purge_retrying_a_held_file_stops_when_the_pass_is_stopped() {
    let ws = workspace();
    write_file(&ws.file("notes/pile/a.txt"), b"a");
    let store = ws.store();
    let record = store.trash(&p("notes/pile"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);
    let held = HandleHolder::hold(&dir.join("payload/pile/a.txt"), Share::None);
    // The pass checks `stop` once before the entry; the close comes right after that.
    let asked = AtomicU64::new(0);
    let stop = move || asked.fetch_add(1, Ordering::SeqCst) > 0;

    let start = tokio::time::Instant::now();
    let report = store
        .maintenance_until(ws.after_days(31), &stop)
        .await
        .unwrap();
    let took = start.elapsed();
    assert!(report.purged.is_empty(), "{report:?}");
    assert!(
        took < Duration::from_secs(1),
        "the purge kept retrying for {took:?}"
    );
    assert!(dir.join("payload/pile/a.txt").exists() && dir.join("restore.json").exists());

    held.release();
    let purged = store.maintenance(ws.now()).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
}

/// CORE-110: a stray file in an entry folder (a temp left by a crash) held while the purge
/// runs keeps the record: the stray goes before the record, so the entry is still listed and
/// the next pass purges it. The test guards that order: had the record gone first, the folder
/// would be left with neither record nor payload, reported as unusable on every pass.
#[tokio::test(start_paused = true)] // spec: CORE-110, ARCH-058
async fn a_held_stray_file_keeps_the_record_until_a_later_purge() {
    let ws = workspace();
    write_file(&ws.file("notes/a.txt"), b"a");
    let store = ws.store();
    let record = store.trash(&p("notes/a.txt"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);
    write_file(&dir.join(".restore.json.tmp"), b"left by a crash");
    let held = HandleHolder::hold(&dir.join(".restore.json.tmp"), Share::None);

    let failed = store.maintenance(ws.after_days(31)).await.unwrap();
    assert!(failed.purged.is_empty(), "{failed:?}");
    assert!(dir.join("restore.json").exists(), "the record went first");
    assert_eq!(entries_without_record(&ws), Vec::<PathBuf>::new());
    assert_eq!(
        store.trash_list().await.unwrap(),
        std::slice::from_ref(&record)
    );

    held.release();
    let purged = store.maintenance(ws.now()).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
    assert!(!dir.exists());
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// CORE-110: a junction left among an entry's strays is removed by the purge as a link, and the
/// folder it points to is left whole.
#[tokio::test(start_paused = true)] // spec: CORE-110, ARCH-058
async fn a_purge_removes_a_stray_junction_without_following_it() {
    let ws = workspace();
    write_file(&ws.file("notes/a.txt"), b"a");
    write_file(&ws.file("kept/k.txt"), b"k");
    let store = ws.store();
    let record = store.trash(&p("notes/a.txt"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);
    junction(&dir.join("stray-link"), &ws.file("kept"));

    let purged = store.maintenance(ws.after_days(31)).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
    assert!(!dir.exists());
    assert_eq!(std::fs::read(ws.file("kept/k.txt")).unwrap(), b"k");
}

/// CORE-110: an entry folder an earlier purge left with neither record nor payload (only a
/// stray file) is removed by the next pass once its day is 30 days past, and never listed; one
/// from today, which may be an entry still being made, is left alone.
#[tokio::test(start_paused = true)] // spec: CORE-110, ARCH-058
async fn maintenance_clears_entry_folders_left_without_record_or_payload() {
    let ws = workspace();
    let store = ws.store();
    let old = ws.file(".trash/2026-12-01/te_00000000000000b1");
    write_file(&old.join(".restore.json.tmp"), b"left by a purge");
    let today = lil_schema::time::rfc3339(ws.now());
    let new = ws.file(&format!(".trash/{}/te_00000000000000b2", &today[..10]));
    write_file(&new.join(".restore.json.tmp"), b"being made");
    assert!(store.trash_list().await.unwrap().is_empty());

    store.maintenance(ws.now()).await.unwrap();
    assert!(!old.exists(), "the husk stays");
    assert!(
        !old.parent().unwrap().exists(),
        "its empty day folder stays"
    );
    assert!(new.exists(), "today's folder went");
}

/// Leaves the entry folder `dir` as a purge that stopped part-way would: its payload renamed to
/// `payload.purging`, and `gone` (a file in it) already deleted.
#[allow(clippy::disallowed_methods)]
fn stopped_purge(dir: &Path, gone: &str) {
    let purging = dir.join("payload.purging");
    std::fs::rename(dir.join("payload"), &purging).unwrap();
    std::fs::remove_file(gone.split('/').fold(purging, |p, c| p.join(c))).unwrap();
}

/// CORE-110, CORE-037: an entry whose payload a purge renamed to `payload.purging` before it
/// stopped is being purged: it isn't listed, a restore is refused (`trash.unknown`) and
/// brings back none of its files, and the next pass finishes it.
#[tokio::test(start_paused = true)] // spec: CORE-110, CORE-037, ARCH-058
async fn an_entry_being_purged_is_not_restored_and_the_next_pass_finishes_it() {
    let ws = workspace();
    write_file(&ws.file("notes/pile/a.txt"), b"a");
    write_file(&ws.file("notes/pile/z.txt"), b"z");
    let store = ws.store();
    let record = store.trash(&p("notes/pile"), "test").await.unwrap();
    let dir = entry_dir(&ws, &record);
    stopped_purge(&dir, "pile/a.txt");

    assert!(store.trash_list().await.unwrap().is_empty());
    let refused = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert_eq!(
        refused,
        Err(StoreError::TrashUnknown(record.entry_id.clone()))
    );
    assert!(!ws.exists("notes/pile"), "a part of the folder came back");

    let purged = store.maintenance(ws.now()).await.unwrap();
    assert_eq!(purged.purged, std::slice::from_ref(&record.entry_id));
    assert!(!dir.exists());
    assert_eq!(entries_without_record(&ws), Vec::<PathBuf>::new());
}

/// A trash entry made by hand for `original`, as one made before sealed paths were refused
/// would be: its record, and `payload/<name>` holding `files` (`""` names the file itself,
/// anything else a file in the folder `<name>`).
fn entry_by_hand(ws: &Ws, entry_id: &str, original: &str, files: &[(&str, &[u8])]) {
    let moved = lil_schema::time::rfc3339(ws.now());
    let dir = ws.file(&format!(".trash/{}/{entry_id}", &moved[..10]));
    let name = original.rsplit('/').next().unwrap();
    for (inside, bytes) in files {
        let mut at = dir.join("payload").join(name);
        if !inside.is_empty() {
            at = at.join(inside);
        }
        write_file(&at, bytes);
    }
    let record = json!({
        "entry_id": entry_id,
        "original_path": original,
        "moved_utc": moved,
        "purge_after": lil_schema::time::rfc3339(ws.now() + TRASH_KEEP_DAYS * 86_400),
        "reason": "test",
    });
    write_file(
        &dir.join("restore.json"),
        format!("{}\n", serde_json::to_string_pretty(&record).unwrap()).as_bytes(),
    );
}

/// A `restore.json` edited by hand can name a path the trash never takes: the restore refuses
/// it like a write, before anything moves, and the entry stays exactly as it was.
#[tokio::test(start_paused = true)] // spec: ARCH-058
async fn restore_refuses_reserved_targets() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
    let ws = workspace();
    let store = ws.store();
    write_file(&ws.file("registry/ledger.csv"), b"user's");
    for (n, target) in [
        format!("{LEGACY_WORKSPACE_DIR}/x.txt"),
        format!("{}/x.txt", LEGACY_WORKSPACE_DIR.to_uppercase()),
        format!("{WORKSPACE_DIR}/x.txt"),
        ".git/hooks/x".to_string(),
        ".trash/x.txt".to_string(),
        "registry/ledger.csv".to_string(),
    ]
    .iter()
    .enumerate()
    {
        let id = format!("te_00000000000000c{n}");
        entry_by_hand(&ws, &id, target, &[("", b"payload")]);
        let dir = ws.file(&format!(
            ".trash/{}/{id}",
            &lil_schema::time::rfc3339(ws.now())[..10]
        ));
        let name = target.rsplit('/').next().unwrap();
        let record = std::fs::read(dir.join("restore.json")).unwrap();

        let refused = store.trash_restore_to(&id, None, None, Writer::Other).await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { .. })),
            "{target}: {refused:?}"
        );
        assert_eq!(
            refused.unwrap_err().to_error("t").code,
            "store.path_invalid"
        );
        assert_eq!(
            std::fs::read(dir.join("payload").join(name)).unwrap(),
            b"payload",
            "{target}"
        );
        assert_eq!(std::fs::read(dir.join("restore.json")).unwrap(), record);
    }
    assert!(!ws.exists(&format!("{LEGACY_WORKSPACE_DIR}/x.txt")));
    assert!(!ws.exists(&format!("{WORKSPACE_DIR}/x.txt")));
    assert!(!ws.exists(".git/hooks/x"));
    assert_eq!(ws.read("registry/ledger.csv"), b"user's");
    assert_eq!(store.trash_list().await.unwrap().len(), 6);
}

#[tokio::test(start_paused = true)] // spec: CORE-026
async fn restore_under_a_version_folder_reapplies_read_only() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    let sealed = format!("{ASSET}/v1.0.0/a.png");
    let snapshot_rel = format!("{ASSET}/v1.0.0/manifest.snapshot.json");
    let (a, snapshot) = (ws.read(&sealed), ws.read(&snapshot_rel));

    // A sealed file or version folder is never moved to the trash; nothing moves.
    for path in [sealed.clone(), format!("{ASSET}/v1.0.0")] {
        let refused = store.trash(&p(&path), "test").await;
        assert!(
            matches!(refused, Err(StoreError::PathInvalid { .. })),
            "{path}: {refused:?}"
        );
    }
    assert!(read_only(&ws.file(&sealed)));
    assert_eq!(ws.read(&sealed), a);

    // A folder above it: only the files in the version folder are made read-only.
    let whole = store.trash(&p(ASSET), "test").await.unwrap();
    let payload = entry_dir(&ws, &whole).join("payload").join("crane");
    for name in ["a.png", "manifest.snapshot.json"] {
        clear_read_only(&payload.join("v1.0.0").join(name));
    }
    store
        .trash_restore_to(&whole.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    for name in ["a.png", "manifest.snapshot.json"] {
        assert!(
            read_only(&ws.file(&format!("{ASSET}/v1.0.0/{name}"))),
            "{name}"
        );
    }
    assert!(!read_only(&ws.file(MANIFEST)));

    // An entry for a sealed file, made before that rule (here by hand), restores read-only.
    let away = store.trash(&p(ASSET), "test").await.unwrap();
    entry_by_hand(&ws, "te_00000000000000a1", &sealed, &[("", &a)]);
    let restored = store
        .trash_restore_to("te_00000000000000a1", None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(restored.as_str(), sealed);
    assert!(
        read_only(&ws.file(&sealed)),
        "the restored file is writable"
    );

    // The whole version folder too: every file comes back read-only.
    let version = format!("{ASSET}/v2.0.0");
    entry_by_hand(
        &ws,
        "te_00000000000000a2",
        &version,
        &[("a.png", &a), ("manifest.snapshot.json", &snapshot)],
    );
    store
        .trash_restore_to("te_00000000000000a2", None, None, Writer::Other)
        .await
        .unwrap();
    for name in ["a.png", "manifest.snapshot.json"] {
        assert!(read_only(&ws.file(&format!("{version}/{name}"))), "{name}");
    }
    assert!(away.entry_id.starts_with("te_"));

    // Elsewhere a restored file keeps the attributes it had.
    write_file(&ws.file("notes/a.txt"), b"a");
    let plain = store.trash(&p("notes/a.txt"), "test").await.unwrap();
    store
        .trash_restore_to(&plain.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert!(!read_only(&ws.file("notes/a.txt")));
}

#[tokio::test(start_paused = true)] // spec: ARCH-083, ARCH-058
async fn trash_waits_at_the_git_gate() {
    let ws = workspace();
    write_file(&ws.file("notes/a.txt"), b"a");
    write_file(&ws.file(".git/index.lock"), b"");
    let store = ws.store();
    let trashing = {
        let store = store.clone();
        tokio::spawn(async move { store.trash(&p("notes/a.txt"), "test").await })
    };
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(!trashing.is_finished(), "the trash waits while git works");
    assert!(ws.exists("notes/a.txt"));
    let result = trashing.await.unwrap();
    assert!(matches!(result, Err(StoreError::GitBusy)), "{result:?}");
    assert_eq!(ws.read("notes/a.txt"), b"a");
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// A folder that became a link while the trash waited for git is found before the move:
/// nothing outside the workspace moves.
#[tokio::test(start_paused = true)] // spec: ARCH-058, ARCH-083, CORE-038
#[allow(clippy::disallowed_methods)] // the test swaps the folder as an outside program would
async fn trash_looks_for_links_again_after_the_wait_for_git() {
    let ws = workspace();
    let store = ws.store();
    write_file(&ws.file("notes/a.txt"), b"a");
    let lock = ws.file(".git/index.lock");
    write_file(&lock, b"");
    let trashing = {
        let store = store.clone();
        tokio::spawn(async move { store.trash(&p("notes/a.txt"), "test").await })
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!trashing.is_finished(), "the trash waits while git works");

    let outside = tempfile::tempdir().unwrap();
    write_file(&outside.path().join("a.txt"), b"outside");
    std::fs::rename(ws.file("notes"), ws.file("notes-before")).unwrap();
    junction(&ws.file("notes"), outside.path());
    std::fs::remove_file(&lock).unwrap();

    let refused = trashing.await.unwrap();
    assert!(
        matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("link")),
        "{refused:?}"
    );
    assert_eq!(
        std::fs::read(outside.path().join("a.txt")).unwrap(),
        b"outside"
    );
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// Plan-2b Minor 4: `Store::trash` refuses a sealed version folder and anything in it at once,
/// also by an 8.3 short name, even while git works; an ordinary path waits at the git gate.
/// Nothing moves either way.
#[tokio::test(start_paused = true)] // spec: CORE-026, ARCH-083, ARCH-058
async fn store_trash_refuses_sealed_paths_and_waits_at_the_git_gate() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    write_file(&ws.file("notes/a.txt"), b"a");
    write_file(&ws.file(".git/index.lock"), b"");
    let sealed = format!("{ASSET}/v1.0.0/a.png");
    let version = ws.file(&format!("{ASSET}/v1.0.0"));
    let short = lil_platform::fs::short_name(&version).unwrap();
    let mut paths = vec![sealed.clone(), format!("{ASSET}/v1.0.0")];
    if short != version {
        let name = short.file_name().unwrap().to_string_lossy().into_owned();
        paths.push(format!("{ASSET}/{name}"));
        paths.push(format!("{ASSET}/{name}/a.png"));
    } else {
        println!("8.3 names are off on this volume: the short-name case is skipped");
    }
    for path in &paths {
        let refused = tokio::time::timeout(Duration::from_secs(1), store.trash(&p(path), "test"))
            .await
            .unwrap_or_else(|_| panic!("{path}: the refusal waited at the git gate"));
        assert!(
            matches!(refused, Err(StoreError::PathInvalid { .. })),
            "{path}: {refused:?}"
        );
    }
    assert!(read_only(&ws.file(&sealed)));
    assert_eq!(ws.read(&sealed), b"a");

    let trashing = {
        let store = store.clone();
        tokio::spawn(async move { store.trash(&p("notes/a.txt"), "test").await })
    };
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(!trashing.is_finished(), "the trash waits while git works");
    let result = trashing.await.unwrap();
    assert!(matches!(result, Err(StoreError::GitBusy)), "{result:?}");
    assert_eq!(ws.read("notes/a.txt"), b"a");
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// The trash's reserved folders named by their 8.3 short names (from `GetShortPathNameW`) are
/// refused like their long names, and nothing under them moves. On a volume with 8.3 names off
/// the real-volume half is skipped (the long names are still checked); the unit test
/// `reserved_check_runs_on_the_long_name` covers the short-name rule everywhere.
#[tokio::test(start_paused = true)] // spec: ARCH-058, CORE-040
async fn trash_of_a_reserved_folder_by_short_name_is_refused() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
    let ws = workspace();
    let store = ws.store();
    let reserved = [WORKSPACE_DIR, LEGACY_WORKSPACE_DIR, ".git", ".trash"];
    for dir in reserved {
        write_file(&ws.file(&format!("{dir}/keep.txt")), dir.as_bytes());
    }
    let before: Vec<_> = reserved.iter().map(|d| files_of(&ws.file(d))).collect();
    let mut shorts = Vec::new();
    for dir in reserved {
        let long = ws.file(dir);
        let short = lil_platform::fs::short_name(&long).unwrap();
        let mut names = vec![dir.to_string()];
        if short != long {
            let name = short.file_name().unwrap().to_string_lossy().into_owned();
            shorts.push((dir, name.clone()));
            names.push(name);
        }
        for name in names {
            for rel in [name.clone(), format!("{name}/keep.txt")] {
                let refused = store.trash(&p(&rel), "test").await;
                assert!(
                    matches!(&refused, Err(StoreError::PathInvalid { .. })),
                    "{dir} as {rel}: {refused:?}"
                );
            }
        }
    }
    if shorts.len() < reserved.len() {
        println!("8.3 names are off on this volume: the real-volume short-name half is skipped");
    }
    let after: Vec<_> = reserved.iter().map(|d| files_of(&ws.file(d))).collect();
    assert_eq!(before, after, "a refused trash moved something");
    assert!(store.trash_list().await.unwrap().is_empty());

    // A restore to a short name of one of them (a hand-edited `restore.json`) is refused too,
    // and the entry stays as it was.
    for (n, (dir, short)) in shorts.iter().enumerate() {
        let id = format!("te_00000000000000d{n}");
        entry_by_hand(
            &ws,
            &id,
            &format!("{short}/restored.txt"),
            &[("", b"payload")],
        );
        let refused = store.trash_restore_to(&id, None, None, Writer::Other).await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { .. })),
            "restore to {short}: {refused:?}"
        );
        let entry = ws.file(&format!(
            ".trash/{}/{id}",
            &lil_schema::time::rfc3339(ws.now())[..10]
        ));
        assert_eq!(
            std::fs::read(entry.join("payload").join("restored.txt")).unwrap(),
            b"payload"
        );
        assert!(entry.join("restore.json").is_file());
        assert!(!ws.exists(&format!("{dir}/restored.txt")), "{dir}");
    }
    assert_eq!(store.trash_list().await.unwrap().len(), shorts.len());
}

/// The long form doesn't see through a junction, so the trash checks every folder on the way
/// for links, as a write does: a junction to a sealed version folder, to `.lilith\` or to
/// `.git\` never lets a file there be moved, and nothing moves.
#[tokio::test(start_paused = true)] // spec: ARCH-002, ARCH-058, CORE-026
async fn trash_refuses_a_path_through_a_linked_folder() {
    let ws = workspace();
    let store = ws.store();
    sealed_version(&ws, &store).await;
    write_file(&ws.file("notes/other.txt"), b"o");
    write_file(&ws.file(".lilith/keep.txt"), b"keep");
    write_file(&ws.file(".git/config"), b"[core]\n");
    let sealed = format!("{ASSET}/v1.0.0/a.png");
    junction(&ws.file("notes/j"), &ws.file(&format!("{ASSET}/v1.0.0")));
    junction(&ws.file("notes/k"), &ws.file(".lilith"));
    junction(&ws.file("notes/g"), &ws.file(".git"));
    for (rel, target) in [
        ("notes/j/a.png", sealed.as_str()),
        ("notes/k/keep.txt", ".lilith/keep.txt"),
        ("notes/g/config", ".git/config"),
    ] {
        let bytes = ws.read(target);
        let refused = store.trash(&p(rel), "test").await;
        assert!(
            matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("link")),
            "{rel}: {refused:?}"
        );
        assert_eq!(ws.read(target), bytes, "{rel} moved {target}");
    }
    assert!(read_only(&ws.file(&sealed)));
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// Manifest `locks` are matched against the long form too: a locked file named by an 8.3
/// short name (its own, or one of a folder on the way) is `store.locked` for a write, a trash
/// and a restore, and nothing changes on disk.
#[tokio::test(start_paused = true)] // spec: CORE-035, ARCH-058
async fn locked_files_by_short_name_are_refused() {
    use lil_core::store::Expect;
    let ws = workspace();
    let store = ws.store();
    let locked = format!("{ASSET}/prompts/crane_prompt.txt");
    let mut m = Manifest::new(
        "sketchbook",
        "crane",
        "image",
        "00000000-0000-4000-8000-0000000000aa",
    );
    m.set("locks", json!(["prompts/crane_prompt.txt", "held_folder/"]));
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    write_file(&ws.file(&locked), b"a crane");

    let short_file = lil_platform::fs::short_name(&ws.file(&locked)).unwrap();
    let short_projects = lil_platform::fs::short_name(&ws.file("projects")).unwrap();
    if short_file == ws.file(&locked) || short_projects == ws.file("projects") {
        println!("8.3 names are off on this volume: the short-name cases are skipped");
        return;
    }
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    let aliases = [
        format!("{ASSET}/prompts/{}", name(&short_file)),
        format!(
            "{}/sketchbook/assets/crane/prompts/crane_prompt.txt",
            name(&short_projects)
        ),
    ];
    for rel in &aliases {
        let written = store
            .write(
                &p(rel),
                b"over".to_vec(),
                Expect::Hash(sha256_bytes(b"a crane")),
                Writer::Other,
            )
            .await;
        assert!(
            matches!(&written, Err(StoreError::Locked(_))),
            "write {rel}: {written:?}"
        );
        let trashed = store.trash(&p(rel), "test").await;
        assert!(
            matches!(&trashed, Err(StoreError::Locked(_))),
            "trash {rel}: {trashed:?}"
        );
        assert_eq!(ws.read(&locked), b"a crane", "{rel}");
    }
    // A restore into a locked folder through a short name on the way: the entry stays as it
    // was, and nothing lands there.
    let target = format!(
        "{}/sketchbook/assets/crane/held_folder/x.txt",
        name(&short_projects)
    );
    entry_by_hand(&ws, "te_00000000000000e1", &target, &[("", b"payload")]);
    let restored = store
        .trash_restore_to("te_00000000000000e1", None, None, Writer::Other)
        .await;
    assert!(
        matches!(&restored, Err(StoreError::Locked(_))),
        "restore {target}: {restored:?}"
    );
    let dir = ws.file(&format!(
        ".trash/{}/te_00000000000000e1",
        &lil_schema::time::rfc3339(ws.now())[..10]
    ));
    assert_eq!(
        std::fs::read(dir.join("payload/x.txt")).unwrap(),
        b"payload"
    );
    assert!(dir.join("restore.json").is_file());
    assert!(!ws.exists(&format!("{ASSET}/held_folder/x.txt")));
    assert_eq!(ws.read(&locked), b"a crane");
}

/// Ruling P3-R7: a trash of a folder is refused when a manifest `locks` entry lies at it or
/// anywhere under it (a whole asset or project too), naming the locked path, and nothing
/// moves. Containment is decided on long forms on both sides, so an entry written as an 8.3
/// alias (`PROMPT~1/`) protects the folder named by its long name. A folder without locks
/// still goes to the trash.
#[tokio::test(start_paused = true)] // spec: CORE-035, ARCH-058
async fn trash_of_a_folder_holding_a_locked_path_is_refused() {
    let ws = workspace();
    let store = ws.store();
    let locked = format!("{ASSET}/prompts/crane_prompt.txt");
    let manifest = |locks: Value| {
        let mut m = Manifest::new(
            "sketchbook",
            "crane",
            "image",
            "00000000-0000-4000-8000-0000000000aa",
        );
        m.set("locks", locks);
        write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    };
    manifest(json!(["prompts/crane_prompt.txt"]));
    write_file(&ws.file(&locked), b"a crane");
    write_file(&ws.file(&format!("{ASSET}/prompts/other.txt")), b"other");
    write_file(&ws.file(&format!("{ASSET}/free/a.txt")), b"free");

    for rel in [
        format!("{ASSET}/prompts"),
        ASSET.to_string(),
        "projects/sketchbook".to_string(),
        "projects".to_string(),
    ] {
        let refused = store.trash(&p(&rel), "test").await;
        assert!(
            matches!(&refused, Err(StoreError::Locked(at)) if at.as_str().eq_ignore_ascii_case(&locked)),
            "{rel}: {refused:?}"
        );
        assert_eq!(ws.read(&locked), b"a crane", "{rel}");
        assert_eq!(ws.read(&format!("{ASSET}/prompts/other.txt")), b"other");
    }
    assert!(store.trash_list().await.unwrap().is_empty());

    // A folder without locks, in the same asset, goes as before.
    store
        .trash(&p(&format!("{ASSET}/free")), "test")
        .await
        .unwrap();
    assert!(!ws.exists(&format!("{ASSET}/free/a.txt")));

    // A lock entry written as the 8.3 alias of a folder protects it by its long name.
    let folder = ws.file(&format!("{ASSET}/promptsfolder"));
    write_file(&folder.join("x.txt"), b"x");
    let short = lil_platform::fs::short_name(&folder).unwrap();
    if short == folder {
        println!("8.3 names are off on this volume: the short-alias lock entry is skipped");
        return;
    }
    let alias = short.file_name().unwrap().to_string_lossy().into_owned();
    manifest(json!([format!("{alias}/")]));
    for rel in [
        format!("{ASSET}/promptsfolder/x.txt"),
        format!("{ASSET}/promptsfolder"),
        ASSET.to_string(),
    ] {
        let refused = store.trash(&p(&rel), "test").await;
        assert!(
            matches!(&refused, Err(StoreError::Locked(_))),
            "{rel} (locked as {alias}/): {refused:?}"
        );
        assert_eq!(ws.read(&format!("{ASSET}/promptsfolder/x.txt")), b"x");
    }
}

/// A `locks` entry written as the 8.3 alias of a folder that is now in the trash names nothing on
/// disk while the folder is away, and the folder takes that alias again when it comes back. A
/// restore onto it is `store.locked`, and the entry stays in the trash as it was. On a volume
/// with 8.3 names off the test has nothing to check.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037, ARCH-058
async fn a_lock_written_as_an_8_3_alias_refuses_a_restore_onto_it() {
    let ws = workspace();
    let store = ws.store();
    let manifest = |locks: Value| {
        let mut m = Manifest::new(
            "sketchbook",
            "crane",
            "image",
            "00000000-0000-4000-8000-0000000000aa",
        );
        m.set("locks", locks);
        write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    };
    manifest(json!([]));
    let rel = format!("{ASSET}/promptsfolder");
    let folder = ws.file(&rel);
    write_file(&folder.join("x.txt"), b"x");
    let short = lil_platform::fs::short_name(&folder).unwrap();
    if short == folder {
        println!("8.3 names are off on this volume: the short-alias lock entry is skipped");
        return;
    }
    let alias = short.file_name().unwrap().to_string_lossy().into_owned();
    let record = store.trash(&p(&rel), "test").await.unwrap();
    assert!(!ws.exists(&rel));
    // The lock is written while the folder is in the trash, by the alias it had.
    manifest(json!([format!("{alias}/")]));

    let restored = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert!(
        matches!(&restored, Err(StoreError::Locked(_))),
        "restore of {rel} (locked as {alias}/): {restored:?}"
    );
    assert!(!ws.exists(&rel), "a refused restore left {rel}");
    let entry = entry_dir(&ws, &record);
    assert_eq!(
        std::fs::read(entry.join("payload/promptsfolder/x.txt")).unwrap(),
        b"x"
    );
    assert!(entry.join("restore.json").is_file());
    assert_eq!(store.trash_list().await.unwrap().len(), 1);
}

/// The crane asset's manifest with `locks`.
fn crane_locks(ws: &Ws, locks: Value) {
    let mut m = Manifest::new(
        "sketchbook",
        "crane",
        "image",
        "00000000-0000-4000-8000-0000000000aa",
    );
    m.set("locks", locks);
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
}

/// Restores `record` and asserts it is `store.locked`, with nothing at `rel` and the entry
/// kept in the trash.
async fn assert_restore_locked(ws: &Ws, store: &Store, record: &TrashRecord, rel: &str) {
    let restored = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert!(
        matches!(&restored, Err(StoreError::Locked(_))),
        "restore of {rel}: {restored:?}"
    );
    assert!(!ws.exists(rel), "a refused restore left {rel}");
    assert!(entry_dir(ws, record).join("restore.json").is_file());
    assert_eq!(store.trash_list().await.unwrap().len(), 1);
}

/// An alias-shaped `locks` entry that leaves the restore's path in a folder that is already on
/// disk (the restore creates no name there) leaves the restore alone, whether its folder exists
/// or not. No real short name is needed: the rule goes by shape.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn an_alias_shaped_lock_in_a_folder_the_restore_does_not_touch_does_not_block_it() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    write_file(&ws.file(&format!("{ASSET}/prompts/keep.txt")), b"keep");
    let rel = format!("{ASSET}/prompts/promptsfolder");
    write_file(&ws.file(&format!("{rel}/x.txt")), b"x");
    let record = store.trash(&p(&rel), "test").await.unwrap();
    // Each leaves the path at `prompts`, which is on disk.
    crane_locks(
        &ws,
        json!(["PROMPT~1/", "gone/PROMPT~1/", "ZQUILL~1/x.txt"]),
    );

    let restored = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert_eq!(restored.map(|r| r.as_str().to_string()), Ok(rel.clone()));
    assert_eq!(ws.read(&format!("{rel}/x.txt")), b"x");
    assert!(store.trash_list().await.unwrap().is_empty());
}

/// A restore that recreates a missing parent creates names at the parent's depth too, so a
/// `locks` entry that follows the target into the parent and then has an alias-shaped name
/// refuses the restore. No real short name is needed.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn a_lock_with_an_alias_under_a_parent_the_restore_recreates_refuses_it() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    let rel = format!("{ASSET}/sub/promptsfolder");
    write_file(&ws.file(&format!("{rel}/x.txt")), b"x");
    let record = store.trash(&p(&rel), "test").await.unwrap();
    remove_empty_outside(&ws.file(&format!("{ASSET}/sub")));
    crane_locks(&ws, json!(["sub/PROMPT~1/"]));

    assert_restore_locked(&ws, &store, &record, &rel).await;
    assert!(!ws.exists(&format!("{ASSET}/sub")));
}

/// NTFS drops non-ASCII characters from a short name, so no prefix of the long name predicts it;
/// the lock written as the folder's alias still refuses the restore. On a volume with 8.3 names
/// off the test has nothing to check.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn a_non_ascii_name_restore_is_refused_by_an_alias_shaped_lock() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    let rel = format!("{ASSET}/\u{e9}clairfolder");
    let folder = ws.file(&rel);
    write_file(&folder.join("x.txt"), b"x");
    let short = lil_platform::fs::short_name(&folder).unwrap();
    if short == folder {
        println!("8.3 names are off on this volume: the short-alias lock entry is skipped");
        return;
    }
    let alias = short.file_name().unwrap().to_string_lossy().into_owned();
    let record = store.trash(&p(&rel), "test").await.unwrap();
    crane_locks(&ws, json!([format!("{alias}/")]));

    assert_restore_locked(&ws, &store, &record, &rel).await;
}

/// The inside of the restored folder isn't on disk while it is in the trash, so a `locks` entry
/// that walks through the target and then has an alias-shaped name refuses the restore. No real
/// short name is needed.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn a_lock_with_an_alias_inside_the_restored_folder_refuses_it() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    let rel = format!("{ASSET}/promptsfolder");
    write_file(&ws.file(&format!("{rel}/innerfolder/x.txt")), b"x");
    let record = store.trash(&p(&rel), "test").await.unwrap();
    crane_locks(&ws, json!(["promptsfolder/INNERF~1/"]));

    assert_restore_locked(&ws, &store, &record, &rel).await;
}

/// At restore, an alias-shaped `locks` entry with a trailing dot is read as Win32 opens it
/// (without the dot) and refuses the restore like the alias itself.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn a_lock_alias_with_a_trailing_dot_refuses_a_restore() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    let rel = format!("{ASSET}/promptsfolder");
    write_file(&ws.file(&format!("{rel}/x.txt")), b"x");
    let record = store.trash(&p(&rel), "test").await.unwrap();
    crane_locks(&ws, json!(["PROMPT~1./"]));

    assert_restore_locked(&ws, &store, &record, &rel).await;
}

/// An 8.3 alias whose extension holds a `~` (`promptsfolder.~old` is `PROMPT~1.~OL`) is
/// alias-shaped, so the lock written as it while the folder is in the trash refuses the restore.
/// On a volume with 8.3 names off the test has nothing to check.
#[tokio::test(start_paused = true)] // spec: CORE-035, CORE-037
async fn a_lock_with_a_tilde_in_the_alias_extension_refuses_a_restore() {
    let ws = workspace();
    let store = ws.store();
    crane_locks(&ws, json!([]));
    let rel = format!("{ASSET}/promptsfolder.~old");
    let folder = ws.file(&rel);
    write_file(&folder.join("x.txt"), b"x");
    let short = lil_platform::fs::short_name(&folder).unwrap();
    if short == folder {
        println!("8.3 names are off on this volume: the short-alias lock entry is skipped");
        return;
    }
    let alias = short.file_name().unwrap().to_string_lossy().into_owned();
    assert!(alias.contains('.'), "short name {alias} has no extension");
    let record = store.trash(&p(&rel), "test").await.unwrap();
    crane_locks(&ws, json!([format!("{alias}/")]));

    assert_restore_locked(&ws, &store, &record, &rel).await;
    assert_eq!(
        std::fs::read(entry_dir(&ws, &record).join("payload/promptsfolder.~old/x.txt")).unwrap(),
        b"x"
    );
}

#[tokio::test(start_paused = true)] // spec: ARCH-002, ARCH-058
async fn restore_refuses_a_linked_folder_on_the_way() {
    let ws = workspace();
    write_file(&ws.file("notes/sub/a.txt"), b"a");
    let store = ws.store();
    let record = store.trash(&p("notes/sub/a.txt"), "test").await.unwrap();
    // The emptied folder is replaced by a junction to a folder outside the workspace.
    let outside = ws._env.root().join("outside");
    write_file(&outside.join("keep.txt"), b"keep");
    remove_empty_outside(&ws.file("notes/sub"));
    junction(&ws.file("notes/sub"), &outside);
    let refused = store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await;
    assert!(
        matches!(&refused, Err(StoreError::PathInvalid { why, .. }) if why.contains("link")),
        "{refused:?}"
    );
    // Nothing landed outside, and the payload stays in the trash.
    assert!(!outside.join("a.txt").exists());
    let listed = store.trash_list().await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(
        entry_dir(&ws, &record)
            .join("payload")
            .join("a.txt")
            .is_file()
    );
}

#[tokio::test(start_paused = true)] // spec: ARCH-074, ARCH-058
async fn folder_moves_retry_access_denied_and_file_moves_do_not() {
    let ws = workspace();
    let fp = FailPoints::none();
    let store = Store::new(
        ws.root.clone(),
        ws.state.clone(),
        fp.clone(),
        ws.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    )
    .with_machine("testmachine");
    write_file(&ws.file("notes/dir/a.txt"), b"a");
    write_file(&ws.file("notes/b.txt"), b"b");
    // A handle open inside a folder makes its rename fail with 5, whatever the share mode
    // (MS-FSA 2.1.5.15.12): the first three moves are refused that way.
    let denied = Arc::new(AtomicU64::new(3));
    let left = denied.clone();
    fp.on(
        "store.replace",
        Box::new(move || {
            if left.load(Ordering::SeqCst) > 0 {
                left.fetch_sub(1, Ordering::SeqCst);
                return Err(std::io::Error::from_raw_os_error(5));
            }
            Ok(())
        }),
    );
    store
        .trash(&p("notes/dir"), "test")
        .await
        .expect("a folder move retries error 5");
    assert_eq!(
        denied.load(Ordering::SeqCst),
        0,
        "all three refusals were retried"
    );
    assert!(!ws.exists("notes/dir"));

    // A file move never retries 5: it is a real denial.
    denied.store(1, Ordering::SeqCst);
    let refused = store.trash(&p("notes/b.txt"), "test").await.unwrap_err();
    assert!(matches!(refused, StoreError::Io { .. }), "{refused:?}");
    assert!(ws.exists("notes/b.txt"));
}

/// Ruling P3-R7 for restores: a folder whose manifest now has a `locks` entry beneath it (set
/// after the folder went to the trash) is not restored, as it could not be trashed, with
/// `store.locked`; the entry stays in the trash untouched. Once the lock goes, the restore
/// works.
#[tokio::test(start_paused = true)] // spec: CORE-035, ARCH-058
async fn folder_restore_with_a_locked_entry_beneath_is_refused() {
    let ws = workspace();
    let store = ws.store();
    let manifest = |locks: Value| {
        let mut m = Manifest::new(
            "sketchbook",
            "crane",
            "image",
            "00000000-0000-4000-8000-0000000000aa",
        );
        m.set("locks", locks);
        write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    };
    manifest(json!([]));
    let inside = format!("{ASSET}/prompts/crane_prompt.txt");
    write_file(&ws.file(&inside), b"a crane");
    let record = store
        .trash(&p(&format!("{ASSET}/prompts")), "test")
        .await
        .unwrap();
    assert!(!ws.exists(&inside));

    for lock in [json!(["prompts/crane_prompt.txt"]), json!(["PROMPTS/"])] {
        manifest(lock.clone());
        let refused = store
            .trash_restore_to(&record.entry_id, None, None, Writer::Other)
            .await;
        assert!(
            matches!(&refused, Err(StoreError::Locked(_))),
            "{lock}: {refused:?}"
        );
        assert!(!ws.exists(&inside), "{lock}");
        assert_eq!(
            std::fs::read(entry_dir(&ws, &record).join("payload/prompts/crane_prompt.txt"))
                .unwrap(),
            b"a crane",
            "{lock}"
        );
        assert!(entry_dir(&ws, &record).join("restore.json").is_file());
    }

    manifest(json!([]));
    store
        .trash_restore_to(&record.entry_id, None, None, Writer::Other)
        .await
        .unwrap();
    assert_eq!(ws.read(&inside), b"a crane");
}
